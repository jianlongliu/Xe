//! `hyprpicker` -> niri picker shim, in safe Rust.
//!
//! Mirrors `port-bin/hyprpicker` (Python): `niri msg pick-color` prints
//! `Picked color: rgb(R, G, B)`, and this turns that into the formats
//! hyprpicker's callers expect. The CLI surface, the freeze-request behaviour
//! (`-r` without `-a` holds the PID), the socket discovery rule, and the
//! "cancelled is silent and exits 0" contract are all unchanged.

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const HELP: &str = "\
hyprpicker -> niri shim

  -a, --autocopy        copy the colour to the clipboard (needs wl-clipboard)
  -f, --format          hex, rgb, hsl, hsv, cmyk
  -l, --lowercase-hex   lowercase hex
  -n, --notify          desktop notification on pick
  -q, --quiet           drop the chatter
  -b, --no-fancy        plain output
  -r, --render-inactive freeze request with no -a: hold the PID
  -o, --output-format   template with {0}, {1}, ...
";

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

fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn which(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

/// The socket niri is actually listening on; a logged-in-before-restart shell
/// can carry a dead NIRI_SOCKET. Highest pid wins, same as Niri.qml.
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

fn parse_rgb(line: &str) -> Option<(u8, u8, u8)> {
    let start = line.find("rgb(")? + 4;
    let end = line[start..].find(')')? + start;
    let mut parts = line[start..end].split(',');
    let red = parts.next()?.trim().parse().ok()?;
    let green = parts.next()?.trim().parse().ok()?;
    let blue = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((red, green, blue))
}

fn pick() -> Option<(u8, u8, u8)> {
    let Some(niri) = which("niri") else {
        eprintln!("hyprpicker: niri not found");
        return None;
    };
    let mut cmd = Command::new(niri);
    cmd.args(["msg", "pick-color"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(socket) = niri_socket() {
        cmd.env("NIRI_SOCKET", socket);
    }
    let output = cmd.output().ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_rgb(&stdout)
}

fn hsl(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let high = r.max(g).max(b);
    let low = r.min(g).min(b);
    let light = (high + low) / 2.0;
    if high == low {
        return (0.0, 0.0, light * 100.0);
    }
    let delta = high - low;
    let sat = if light > 0.5 {
        delta / (2.0 - high - low)
    } else {
        delta / (high + low)
    };
    let hue = if high == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if high == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    (hue * 60.0, sat * 100.0, light * 100.0)
}

fn hsv(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let high = r.max(g).max(b);
    let low = r.min(g).min(b);
    let delta = high - low;
    let hue = if delta == 0.0 {
        0.0
    } else if high == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if high == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    let sat = if high == 0.0 { 0.0 } else { delta / high };
    (hue * 60.0, sat * 100.0, high * 100.0)
}

fn cmyk(r: u8, g: u8, b: u8) -> (f64, f64, f64, f64) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let key = 1.0 - r.max(g).max(b);
    if key >= 1.0 {
        return (0.0, 0.0, 0.0, 100.0);
    }
    (
        (1.0 - r - key) / (1.0 - key) * 100.0,
        (1.0 - g - key) / (1.0 - key) * 100.0,
        (1.0 - b - key) / (1.0 - key) * 100.0,
        key * 100.0,
    )
}

/// Python's `round` is half-to-even; keep the same display values.
fn py_round(value: f64) -> i64 {
    let floor = value.floor();
    if (value - floor - 0.5).abs() < 1e-9 {
        let floor = floor as i64;
        if floor % 2 == 0 { floor } else { floor + 1 }
    } else {
        value.round() as i64
    }
}

fn render(rgb: (u8, u8, u8), format: &str, lowercase_hex: bool, template: &str) -> String {
    let (r, g, b) = rgb;
    let (values, default) = match format {
        "rgb" => (
            vec![r as i64, g as i64, b as i64],
            format!("rgb({r}, {g}, {b})"),
        ),
        "hsl" => {
            let (h, s, l) = hsl(r, g, b);
            let values = vec![py_round(h), py_round(s), py_round(l)];
            (
                values.clone(),
                format!("hsl({}, {}%, {}%)", values[0], values[1], values[2]),
            )
        }
        "hsv" => {
            let (h, s, v) = hsv(r, g, b);
            let values = vec![py_round(h), py_round(s), py_round(v)];
            (
                values.clone(),
                format!("hsv({}, {}%, {}%)", values[0], values[1], values[2]),
            )
        }
        "cmyk" => {
            let (c, m, y, k) = cmyk(r, g, b);
            let values = vec![py_round(c), py_round(m), py_round(y), py_round(k)];
            (
                values.clone(),
                format!(
                    "cmyk({}%, {}%, {}%, {}%)",
                    values[0], values[1], values[2], values[3]
                ),
            )
        }
        _ => {
            let text = if lowercase_hex {
                format!("#{r:02x}{g:02x}{b:02x}")
            } else {
                format!("#{r:02X}{g:02X}{b:02X}")
            };
            (vec![r as i64, g as i64, b as i64], text)
        }
    };

    if template.is_empty() {
        return default;
    }
    let mut out = template.to_string();
    for (index, value) in values.iter().enumerate() {
        out = out.replace(&format!("{{{index}}}"), &value.to_string());
    }
    out
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut autocopy = false;
    let mut format = "hex".to_string();
    let mut lowercase_hex = false;
    let mut notify = false;
    let mut quiet = false;
    let mut render_inactive = false;
    let mut template = String::new();

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "-h" | "--help" => {
                print!("{HELP}");
                return;
            }
            "-a" | "--autocopy" => autocopy = true,
            "-l" | "--lowercase-hex" => lowercase_hex = true,
            "-n" | "--notify" => notify = true,
            "-q" | "--quiet" => quiet = true,
            "-b" | "--no-fancy" => {}
            "-r" | "--render-inactive" => render_inactive = true,
            "-z" | "--no-zoom" | "-d" | "--disable-preview" | "-c" | "--cursor" | "-t"
            | "--no-fractional" => {}
            "-v" | "--verbose" => quiet = false,
            _ if arg.starts_with("--format=") => {
                format = arg["--format=".len()..].to_string();
            }
            "-f" | "--format" => {
                if index + 1 < args.len() {
                    index += 1;
                    format = args[index].clone();
                }
            }
            _ if arg.starts_with("--format") => {
                if let Some((_, value)) = arg.split_once('=') {
                    format = value.to_string();
                }
            }
            _ if arg.starts_with("--output-format=") => {
                template = arg["--output-format=".len()..].to_string();
            }
            "-o" | "--output-format" => {
                if index + 1 < args.len() {
                    index += 1;
                    template = args[index].clone();
                }
            }
            _ if arg.starts_with("--scale=") || arg.starts_with("--radius=") => {}
            "-s" | "--scale" | "-u" | "--radius" | "-N" | "--name" => {
                if index + 1 < args.len() {
                    index += 1;
                }
            }
            _ if arg.starts_with('-') => {
                eprintln!("hyprpicker: unknown option {arg}");
                std::process::exit(1);
            }
            _ => {}
        }
        index += 1;
    }

    // The capture commands ask for a frozen screen with -r and never read a
    // colour. Opening niri's picker would steal slurp's first click; hold the
    // PID instead, because the caller kills it when done.
    if render_inactive && !autocopy {
        loop {
            thread::sleep(Duration::from_secs(3600));
        }
    }

    let Some(rgb) = pick() else {
        return; // cancelled is silent and successful, like hyprpicker
    };
    let text = render(rgb, &format, lowercase_hex, &template);
    println!("{text}");

    if autocopy {
        if let Some(clip) = which("wl-copy") {
            if let Ok(mut child) = Command::new(clip)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                let _ = child.wait();
            }
        } else if !quiet {
            eprintln!("hyprpicker: wl-copy absent, colour not copied");
        }
    }

    if notify && !quiet {
        if let Some(sender) = which("omarchy-notification-send") {
            let _ = Command::new(sender)
                .args(["--image", " ", &format!("Picked {text}")])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}
