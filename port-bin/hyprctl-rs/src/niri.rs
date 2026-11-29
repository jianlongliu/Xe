//! niri IPC plumbing: socket discovery, `niri msg` invocation, JSON helpers.
//!
//! The shim keeps shelling out to `niri msg` instead of speaking the socket
//! protocol directly. That is deliberate: the CLI is the stable, versioned
//! surface, while the wire format is tied to the running niri build.

use serde_json::Value;
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Same ceiling as the Python shim: a wedged compositor must not hang the shell
/// script that called us.
const NIRI_TIMEOUT: Duration = Duration::from_secs(10);

pub fn uid() -> u32 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(1000)
}

/// The socket niri is actually listening on.
///
/// A shell that logged in before the compositor restarted carries a dead
/// NIRI_SOCKET. The live socket is the one with the highest pid in the runtime
/// dir, which is how Niri.qml and hyprpicker pick it too.
pub fn socket() -> Option<PathBuf> {
    let runtime = env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("/run/user/{}", uid()));
    let mut best: Option<(i64, PathBuf)> = None;
    for entry in fs::read_dir(&runtime).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("niri.") && name.ends_with(".sock")) {
            continue;
        }
        // niri.<wayland-display>.<pid>.sock
        let pid = name
            .split('.')
            .rev()
            .nth(1)
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(-1);
        if best.as_ref().is_none_or(|(best_pid, _)| pid > *best_pid) {
            best = Some((pid, PathBuf::from(&runtime).join(&name)));
        }
    }
    best.map(|(_, path)| path)
}

fn run(args: &[String]) -> (String, i32) {
    let mut cmd = Command::new("niri");
    cmd.arg("msg").args(args);
    if let Some(path) = socket() {
        cmd.env("NIRI_SOCKET", path);
    }
    run_command(cmd)
}

/// Run a child with the same 10s ceiling as the Python shim. Used for every
/// external call (niri queries, loginctl, validate, spawn) so a wedged service
/// cannot hang the shell script that called us.
pub fn run_command(mut cmd: Command) -> (String, i32) {
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(_) => return (String::new(), 1),
    };

    // Read the pipe on another thread: waiting first and reading afterwards
    // deadlocks as soon as the child writes more than the pipe buffer.
    let mut stdout = child.stdout.take();
    let reader = thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(pipe) = stdout.as_mut() {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    });

    let deadline = Instant::now() + NIRI_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(1));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let buffer = reader.join().unwrap_or_default();
    match status {
        Some(status) => (
            String::from_utf8_lossy(&buffer).into_owned(),
            status.code().unwrap_or(1),
        ),
        None => (String::new(), 1),
    }
}

pub fn query_text(args: &[&str]) -> (String, i32) {
    let args: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    run(&args)
}

pub fn query_json(args: &[&str]) -> Option<Value> {
    let mut argv = vec!["-j".to_string()];
    argv.extend(args.iter().map(|s| (*s).to_string()));
    let (out, rc) = run(&argv);
    if rc != 0 || out.trim().is_empty() {
        return None;
    }
    serde_json::from_str(&out).ok()
}

fn connect_socket() -> Option<(UnixStream, BufReader<UnixStream>)> {
    let path = socket()?;
    let stream = UnixStream::connect(path).ok()?;
    let _ = stream.set_read_timeout(Some(NIRI_TIMEOUT));
    let _ = stream.set_write_timeout(Some(NIRI_TIMEOUT));
    let reader = BufReader::new(stream.try_clone().ok()?);
    Some((stream, reader))
}

/// One request on the niri socket. The wire format is a JSON string naming the
/// request (`"Outputs"`), answered with `{"Ok":{"Outputs":…}}` or `{"Err":…}`.
///
/// This is the versioned IPC surface the CLI itself uses; speaking it directly
/// removes the `niri msg` process spawn, which was the whole cost of a query.
pub fn request(name: &str) -> Option<Value> {
    let (mut writer, mut reader) = connect_socket()?;
    writer
        .write_all(format!("\"{name}\"\n").as_bytes())
        .ok()?;
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let envelope: Value = serde_json::from_str(&line).ok()?;
    let mut ok = envelope.get("Ok")?.as_object()?.clone();
    ok.remove(name)
}

/// Direct IPC first, CLI only when the socket path is unusable (the test suite
/// fakes `niri` but intentionally has no socket). A JSON `null` means "none"
/// for optional replies like FocusedWindow, exactly like `niri msg --json`.
pub fn query_any(name: &str, cli: &[&str]) -> Option<Value> {
    request(name)
        .or_else(|| query_json(cli))
        .filter(|value| !value.is_null())
}

pub fn action_strs(args: &[&str]) -> i32 {
    let mut argv = vec!["action".to_string()];
    argv.extend(args.iter().map(|s| (*s).to_string()));
    run(&argv).1
}

pub fn action_vec(args: &[String]) -> i32 {
    let mut argv = vec!["action".to_string()];
    argv.extend_from_slice(args);
    run(&argv).1
}

/// `niri msg output <name> <key> <value>` (runtime-only output changes).
pub fn output(args: &[&str]) -> i32 {
    let mut argv = vec!["output".to_string()];
    argv.extend(args.iter().map(|s| (*s).to_string()));
    run(&argv).1
}

pub fn get_str(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

pub fn get_i64(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(0)
}

pub fn get_f64(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

pub fn get_bool(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}
