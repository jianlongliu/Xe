//! `dispatch` / `eval` translation. Everything unknown degrades to a safe
//! no-op, except where niri reports a real failure: upstream's `||` fallbacks
//! depend on the exit status, so it is propagated.

use crate::commands::set_dpms;
use crate::niri;
use regex::Regex;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::LazyLock;
use std::thread;
use std::time::Duration;

static RE_EXEC_CMD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"hl\.dsp\.exec_cmd\(\s*(.*?)\s*\)").unwrap());
static RE_DPMS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"hl\.dsp\.dpms\(\s*\{(.*?)\}\s*\)").unwrap());
static RE_DPMS_ACTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"action\s*=\s*"(\w+)""#).unwrap());
static RE_FOCUS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"hl\.dsp\.focus\(\s*\{(.*?)\}\s*\)").unwrap());
static RE_CLOSE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"hl\.dsp\.window\.close\(\s*\{(.*?)\}\s*\)").unwrap());
static RE_MONITOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"hl\.monitor\(\s*\{(.*?)\}\s*\)").unwrap());
static RE_DISPATCH_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"hl\.dispatch\((.*?)\)").unwrap());
static RE_WORKSPACE_MODE_WS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"workspace\s*=\s*"?([0-9]+)"?"#).unwrap());
static RE_WORKSPACE_MODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"mode\s*=\s*"([a-z]+)""#).unwrap());
static RE_BRACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^}]*)\}").unwrap());
static RE_ADDR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"0x?([0-9a-fA-F]+)").unwrap());
static RE_DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)").unwrap());
static RE_SIGNED_DIGITS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-?\d+").unwrap());
static RE_MODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+)x(\d+)(?:@([0-9.]+)(?:Hz)?)?$").unwrap());
static RE_OUTPUT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"output\s+"([^"]+)""#).unwrap());

// Reverse of commands::TRANSFORM_MAP; Hyprland's 0-7 and niri's transform enum
// line up (both use the Wayland output transform ordering).
const TRANSFORM_TO_NIRI: [&str; 8] = [
    "normal",
    "90",
    "180",
    "270",
    "flipped",
    "flipped-90",
    "flipped-180",
    "flipped-270",
];

// Written by `hl.monitor({ disabled = … })`; monitor.kdl includes it optionally,
// and that include line sits at the top of monitor.kdl on purpose: niri keeps
// the first definition of a key.
const OUTPUT_OFF_OVERLAY: &str = "output-toggle-off.kdl";

fn parse_bare_list(input: &str) -> Vec<(String, String)> {
    let Some(capture) = RE_BRACE.captures(input) else {
        return Vec::new();
    };
    let body = capture.get(1).map(|m| m.as_str()).unwrap_or("");
    let mut result = Vec::new();
    for part in body.split(',') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
        result.push((key.trim().to_string(), value.to_string()));
    }
    result
}

fn kv_value<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

fn parse_int(value: &str) -> i64 {
    RE_DIGITS
        .captures(value)
        .and_then(|capture| capture.get(1))
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0)
}

fn addr_to_id(value: &str) -> i64 {
    if let Some(capture) = RE_ADDR.captures(value) {
        if let Some(id) = capture
            .get(1)
            .and_then(|m| i64::from_str_radix(m.as_str(), 16).ok())
        {
            return id;
        }
    }
    parse_int(value)
}

fn focus_workspace(reference: &str) -> i32 {
    let reference = reference.trim_matches(|c| c == '"' || c == '\'');
    niri::action_vec(&[
        "focus-workspace".to_string(),
        parse_int(reference).to_string(),
    ])
}

fn move_window_to_workspace(reference: &str) -> i32 {
    let reference = reference.trim_matches(|c| c == '"' || c == '\'');
    let last = reference.split_whitespace().last().unwrap_or("0");
    niri::action_vec(&[
        "move-window-to-workspace".to_string(),
        parse_int(last).to_string(),
    ])
}

fn focus_window_addr(address: &str) -> i32 {
    niri::action_vec(&[
        "focus-window".to_string(),
        "--id".to_string(),
        addr_to_id(address).to_string(),
    ])
}

fn close_window_addr(address: &str) -> i32 {
    let id = addr_to_id(address);
    if id == 0 {
        return niri::action_strs(&["close-window"]);
    }
    niri::action_vec(&[
        "close-window".to_string(),
        "--id".to_string(),
        id.to_string(),
    ])
}

fn shq(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2 {
        let first = value.chars().next().unwrap();
        if value.ends_with(first) && (first == '"' || first == '\'') {
            return value[first.len_utf8()..value.len() - first.len_utf8()].to_string();
        }
    }
    if let Some(inner) = value.strip_prefix("[[").and_then(|v| v.strip_suffix("]]")) {
        return inner.to_string();
    }
    value.to_string()
}

pub fn do_exec(command: &str) -> i32 {
    let command = unquote(command);
    if command.is_empty() {
        return 0;
    }
    // niri spawn runs with the compositor's environment, whose PATH usually
    // lacks the user's ~/bin. Carry the caller's PATH through.
    let path = env::var("PATH").unwrap_or_default();
    let prefix = if path.is_empty() {
        String::new()
    } else {
        format!("env PATH={} ", shq(&path))
    };
    let line = format!(
        "niri msg action spawn -- {}sh -c {}",
        prefix,
        shq(&command)
    );
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(line);
    if let Some(socket) = niri::socket() {
        cmd.env("NIRI_SOCKET", socket);
    }
    let _ = niri::run_command(cmd);
    0
}

pub fn dispatch(payload: &str) -> i32 {
    let payload = payload.trim();
    let (dispatcher, arg) = match payload.find(char::is_whitespace) {
        Some(index) => (&payload[..index], payload[index..].trim()),
        None => (payload, ""),
    };

    if dispatcher == "exec" {
        return do_exec(arg);
    }
    if let Some(capture) = RE_EXEC_CMD.captures(payload) {
        let inner = capture.get(1).map(|m| m.as_str()).unwrap_or("");
        return do_exec(&unquote(inner));
    }

    if let Some(capture) = RE_DPMS.captures(payload) {
        let body = capture.get(1).map(|m| m.as_str()).unwrap_or("");
        let disable = RE_DPMS_ACTION
            .captures(body)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str() == "disable")
            .unwrap_or(false);
        let rc = if disable {
            niri::action_strs(&["power-off-monitors"])
        } else {
            niri::action_strs(&["power-on-monitors"])
        };
        if rc == 0 {
            set_dpms(!disable);
        }
        return rc;
    }

    if dispatcher == "dpms" {
        let off = arg.trim().eq_ignore_ascii_case("off");
        let rc = if off {
            niri::action_strs(&["power-off-monitors"])
        } else {
            niri::action_strs(&["power-on-monitors"])
        };
        if rc == 0 {
            set_dpms(!off);
        }
        return rc;
    }

    if let Some(capture) = RE_FOCUS.captures(payload) {
        let pairs = parse_bare_list(&format!(
            "{{{}}}",
            capture.get(1).map(|m| m.as_str()).unwrap_or("")
        ));
        if let Some(workspace) = kv_value(&pairs, "workspace") {
            return focus_workspace(workspace);
        }
        if let Some(window) = kv_value(&pairs, "window") {
            return focus_window_addr(window);
        }
        if kv_value(&pairs, "monitor").is_some() {
            return niri::action_strs(&["focus-monitor-left"]);
        }
        return 0;
    }

    if let Some(capture) = RE_CLOSE.captures(payload) {
        let pairs = parse_bare_list(&format!(
            "{{{}}}",
            capture.get(1).map(|m| m.as_str()).unwrap_or("")
        ));
        return close_window_addr(kv_value(&pairs, "window").unwrap_or(""));
    }

    if payload.contains("fullscreen_state") || dispatcher == "fullscreenstate" {
        return niri::action_strs(&["fullscreen-window"]);
    }

    if dispatcher == "switchxkblayout" {
        let Some(target) = arg.split_whitespace().last() else {
            return 0;
        };
        let mut target = target.to_lowercase();
        if target != "next" && target != "prev" {
            let layouts = niri::query_any("KeyboardLayouts", &["keyboard-layouts"])
                .unwrap_or_else(|| json!({}));
            let names: Vec<String> = layouts
                .get("names")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .map(|v| v.as_str().unwrap_or("").to_string())
                        .collect()
                })
                .unwrap_or_default();
            let index = target.parse::<usize>().ok();
            if let Some(index) = index {
                if let Some(name) = names.get(index) {
                    target = name.clone();
                }
            }
        }
        return niri::action_vec(&["switch-layout".to_string(), target]);
    }

    if dispatcher == "workspace" {
        return focus_workspace(arg);
    }
    if dispatcher == "focuswindow" {
        return focus_window_addr(arg);
    }
    if dispatcher == "focusmonitor" {
        return niri::action_strs(&["focus-monitor-left"]);
    }
    if dispatcher == "closewindow" {
        return niri::action_strs(&["close-window"]);
    }
    if dispatcher == "sendshortcut" {
        return 0;
    }
    if dispatcher.starts_with("movewin") || dispatcher == "movetoworkspace" {
        return move_window_to_workspace(arg);
    }
    if dispatcher == "o.universal_paste" || payload.contains("o.universal_paste") {
        return do_exec("omarchy-universal-clipboard paste");
    }
    0
}

fn config_home() -> PathBuf {
    env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var("HOME").unwrap_or_default()).join(".config")
        })
}

fn set_output_disabled(name: &str, off: bool) -> bool {
    let directory = config_home().join("niri");
    let overlay = directory.join(OUTPUT_OFF_OVERLAY);
    let existing = fs::read_to_string(&overlay).ok();

    if off {
        if let Some(text) = &existing {
            if RE_OUTPUT_NAME
                .captures(text)
                .and_then(|capture| capture.get(1))
                .map(|m| m.as_str() == name)
                .unwrap_or(false)
            {
                return true; // already off
            }
        }
        let _ = fs::create_dir_all(&directory);
        let _ = fs::write(&overlay, format!("output \"{name}\" {{\n    off\n}}\n"));
        let config = directory.join("config.kdl");
        let mut validation = Command::new("niri");
        validation.args(["validate", "-c"]).arg(&config);
        let (_, rc) = niri::run_command(validation);
        if rc != 0 {
            let _ = fs::remove_file(&overlay);
            eprintln!(
                "hyprctl: {} made the niri config invalid; removed it again",
                overlay.display()
            );
            return false;
        }
    } else {
        let Some(text) = existing else {
            return true; // already on
        };
        if let Some(current) = RE_OUTPUT_NAME
            .captures(&text)
            .and_then(|capture| capture.get(1))
            .map(|m| m.as_str())
        {
            if current != name {
                return true; // somebody else's overlay
            }
        }
        let _ = fs::remove_file(&overlay);
    }

    niri::action_strs(&["load-config-file"]);

    // The upstream scripts act on what they see afterwards, so read the effect
    // back instead of assuming it.
    for attempt in 0..2 {
        thread::sleep(Duration::from_millis(if attempt == 0 { 300 } else { 500 }));
        let outputs =
            niri::query_any("Outputs", &["outputs"]).unwrap_or_else(|| json!({}));
        match outputs.get(name) {
            None => return true, // output gone entirely
            Some(state) => {
                let logical_null = state.get("logical").is_none_or(Value::is_null);
                if logical_null == off {
                    return true;
                }
            }
        }
    }
    eprintln!(
        "hyprctl: {OUTPUT_OFF_OVERLAY} was written but niri still reports {} as {}; \
         is the `include optional=true \"{OUTPUT_OFF_OVERLAY}\"` line missing from monitor.kdl?",
        name,
        if off { "off" } else { "on" }
    );
    false
}

fn exact_niri_mode(output: &str, requested: &str) -> Option<String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return None;
    }
    if requested == "auto" || requested == "preferred" {
        return Some("auto".to_string());
    }

    let capture = RE_MODE.captures(requested)?;
    let width: i64 = capture.get(1)?.as_str().parse().ok()?;
    let height: i64 = capture.get(2)?.as_str().parse().ok()?;
    let rate: Option<f64> = capture.get(3).and_then(|m| m.as_str().parse().ok());

    let outputs = niri::query_any("Outputs", &["outputs"])?;
    let modes = outputs.get(output)?.get("modes")?.as_array()?;
    let mut candidates: Vec<&Value> = modes
        .iter()
        .filter(|mode| {
            mode.get("width").and_then(Value::as_i64) == Some(width)
                && mode.get("height").and_then(Value::as_i64) == Some(height)
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }

    let refresh = match rate {
        Some(rate) => {
            candidates.sort_by(|a, b| {
                let distance = |mode: &Value| {
                    (mode
                        .get("refresh_rate")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                        / 1000.0
                        - rate)
                        .abs()
                };
                distance(a)
                    .partial_cmp(&distance(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            candidates[0]
                .get("refresh_rate")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        }
        None => candidates
            .iter()
            .filter_map(|mode| mode.get("refresh_rate").and_then(Value::as_f64))
            .fold(0.0_f64, f64::max),
    };

    Some(format!("{}x{}@{:.3}", width, height, refresh / 1000.0))
}

fn niri_transform(value: &str) -> Option<&'static str> {
    value
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|index| TRANSFORM_TO_NIRI.get(index).copied())
}

fn apply_monitor(body: &str) -> i32 {
    let pairs = parse_bare_list(&format!("{{{body}}}"));
    let Some(output) = kv_value(&pairs, "output")
        .or_else(|| kv_value(&pairs, "name"))
        .filter(|value| !value.is_empty())
    else {
        return 0;
    };

    if let Some(mode) = kv_value(&pairs, "mode") {
        if let Some(exact) = exact_niri_mode(output, mode) {
            niri::output(&[output, "mode", exact.as_str()]);
        }
    }
    if let Some(scale) = kv_value(&pairs, "scale") {
        niri::output(&[output, "scale", scale]);
    }
    if let Some(transform) = kv_value(&pairs, "transform") {
        if let Some(name) = niri_transform(transform) {
            niri::output(&[output, "transform", name]);
        }
    }
    if let Some(position) = kv_value(&pairs, "position") {
        if position != "auto" {
            let coordinates: Vec<&str> = RE_SIGNED_DIGITS
                .find_iter(position)
                .map(|m| m.as_str())
                .take(2)
                .collect();
            if coordinates.len() >= 2 {
                niri::output(&[output, "position", "set", coordinates[0], coordinates[1]]);
            }
        }
    }
    if let Some(disabled) = kv_value(&pairs, "disabled") {
        let truthy = matches!(
            disabled.trim().trim_matches('"').to_lowercase().as_str(),
            "true" | "1" | "yes"
        );
        set_output_disabled(output, truthy);
    }
    0
}

fn eval_monitor(payload: &str) -> i32 {
    // The layout script puts several hl.monitor calls in one eval; apply all.
    for capture in RE_MONITOR.captures_iter(payload) {
        apply_monitor(capture.get(1).map(|m| m.as_str()).unwrap_or(""));
    }
    0
}

fn workspace_mode(payload: &str) -> i32 {
    // niri has no per-workspace layout. Returning 0 keeps the caller's mode
    // file honest; nothing here pretends to re-lay-out the windows.
    let has_workspace = RE_WORKSPACE_MODE_WS.is_match(payload);
    let has_mode = RE_WORKSPACE_MODE.is_match(payload);
    if has_workspace && has_mode { 0 } else { 1 }
}

pub fn eval(payload: &str) -> i32 {
    if let Some(capture) = RE_DISPATCH_CALL.captures(payload) {
        let inner = capture.get(1).map(|m| m.as_str()).unwrap_or("");
        return dispatch(inner);
    }
    if payload.contains("hl.monitor(") {
        return eval_monitor(payload);
    }
    if payload.contains("o.workspace_mode(") {
        return workspace_mode(payload);
    }
    0 // hl.config / hl.device / hl.workspace_rule -> no-op
}
