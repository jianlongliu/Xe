//! Omarchy universal copy / paste / cut for niri, in safe Rust.
//!
//! Same contract as `port-bin/omarchy-universal-clipboard` (Python): inspect
//! the focused app, pick a terminal or non-terminal chord, inject it through
//! `omarchy-sendkeys`, and show the shell OSD only for a terminal copy.

#![forbid(unsafe_code)]

use serde_json::Value;
use std::env;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{exit, Command, Stdio};
use std::thread;
use std::time::Duration;

const HELP: &str = "\
用法:
    omarchy-universal-clipboard copy|paste|cut
    omarchy-universal-clipboard copy --dry-run [--app-id=<id>]
";

const TERMINALS: &[&str] = &["Alacritty", "kitty", "com.mitchellh.ghostty", "foot", "wezterm"];
const OSD_ICON: &str = "\u{f018f}";
const OSD_MESSAGE: &str = "Copied";
const OSD_DURATION_MS: &str = "1200";

fn chord(action: &str, terminal: bool) -> &'static str {
    match (action, terminal) {
        ("copy", true) => "ctrl+Insert",
        ("copy", false) => "ctrl+c",
        ("paste", true) => "shift+Insert",
        ("paste", false) => "ctrl+v",
        ("cut", _) => "ctrl+x",
        _ => "",
    }
}

fn is_terminal(app_id: &str) -> bool {
    TERMINALS.contains(&app_id) || app_id.starts_with("org.omarchy.") || app_id.starts_with("TUI.")
}

fn uid() -> u32 {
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

fn niri_socket() -> Option<PathBuf> {
    let runtime = env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("/run/user/{}", uid()));
    let mut best: Option<(i64, PathBuf)> = None;
    for entry in fs::read_dir(&runtime).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("niri.") && name.ends_with(".sock")) {
            continue;
        }
        let pid = name
            .split('.')
            .rev()
            .nth(1)
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(-1);
        if best.as_ref().is_none_or(|(best_pid, _)| pid > *best_pid) {
            best = Some((pid, PathBuf::from(&runtime).join(&name)));
        }
    }
    best.map(|(_, path)| path)
}

fn windows() -> Option<Vec<Value>> {
    let mut cmd = Command::new("niri");
    cmd.args(["msg", "--json", "windows"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(socket) = niri_socket() {
        cmd.env("NIRI_SOCKET", socket);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

fn focus_time(window: &Value) -> (i64, i64) {
    let Some(timestamp) = window.get("focus_timestamp").filter(|v| v.is_object()) else {
        return (0, 0);
    };
    (
        timestamp.get("secs").and_then(Value::as_i64).unwrap_or(0),
        timestamp.get("nanos").and_then(Value::as_i64).unwrap_or(0),
    )
}

fn app_id(window: &Value) -> String {
    window
        .get("app_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn focused_app_id() -> String {
    let Some(windows) = windows() else {
        return String::new();
    };
    if let Some(focused) = windows
        .iter()
        .find(|window| window.get("is_focused").and_then(Value::as_bool).unwrap_or(false))
    {
        return app_id(focused);
    }

    // A layer-shell surface (IME candidate list, launcher) can own focus with
    // no toplevel marked focused; fall back to the most recent focus timestamp.
    let mut recent: Option<&Value> = None;
    for window in &windows {
        let stamp = focus_time(window);
        if stamp != (0, 0) && recent.is_none_or(|best| stamp > focus_time(best)) {
            recent = Some(window);
        }
    }
    recent.map(app_id).unwrap_or_default()
}

fn settle_seconds() -> f64 {
    env::var("CLIPBOARD_SETTLE")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.2)
        .max(0.0)
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(action) = args.iter().find(|arg| !arg.starts_with('-')).cloned() else {
        print!("{HELP}");
        exit(2);
    };
    if !matches!(action.as_str(), "copy" | "paste" | "cut") {
        print!("{HELP}");
        exit(2);
    }

    let app_id = args
        .iter()
        .find_map(|arg| arg.strip_prefix("--app-id=").map(str::to_string))
        .unwrap_or_else(focused_app_id);
    let terminal = is_terminal(&app_id);
    let chord = chord(&action, terminal);

    if args.iter().any(|arg| arg == "--dry-run") {
        println!(
            "{action}: app_id={} terminal={} -> {chord}",
            if app_id.is_empty() { "(无焦点窗口)" } else { &app_id },
            if terminal { "True" } else { "False" }
        );
        return;
    }

    // Non-terminal paths have no Super fallback: let the physical Super come up
    // before injecting, or the client sees Super+Ctrl+C.
    if !terminal {
        thread::sleep(Duration::from_secs_f64(settle_seconds()));
    }

    if terminal && action == "copy" {
        let status = Command::new("omarchy-sendkeys").arg(chord).status();
        match status {
            Ok(status) if status.success() => {
                let _ = Command::new("omarchy-osd")
                    .args(["-i", OSD_ICON, "-m", OSD_MESSAGE, "-d", OSD_DURATION_MS])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                return;
            }
            Ok(status) => exit(status.code().unwrap_or(1)),
            Err(error) => {
                eprintln!("omarchy-sendkeys 起不来: {error}");
                exit(1);
            }
        }
    }

    let error = Command::new("omarchy-sendkeys").arg(chord).exec();
    eprintln!("omarchy-sendkeys 起不来: {error}");
    exit(1);
}
