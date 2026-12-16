//! Read-only `hyprctl` verbs, reshaped into the Hyprland JSON schema that the
//! Omarchy shell consumes.

use crate::binds;
use crate::niri::{self, get_bool, get_f64, get_i64, get_str};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::process::Command;

const TRANSFORM_MAP: &[(&str, i64)] = &[
    ("Normal", 0),
    ("90", 1),
    ("180", 2),
    ("270", 3),
    ("Flipped", 4),
    ("Flipped90", 5),
    ("Flipped180", 6),
    ("Flipped270", 7),
];

/// Python's `str(float)` prints a trailing `.0` for whole numbers; keep the
/// text form identical for anything that parses it.
fn fmt_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        format!("{value}")
    }
}

fn transform_of(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::String(s)) => TRANSFORM_MAP
            .iter()
            .find(|(name, _)| name == s)
            .map(|(_, id)| *id)
            .unwrap_or(0),
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        _ => 0,
    }
}

fn focused_output_name() -> String {
    if let Some(output) = niri::query_any("FocusedOutput", &["focused-output"]) {
        let name = get_str(&output, "name");
        if !name.is_empty() {
            return name;
        }
    }
    let (out, _) = niri::query_text(&["focused-output"]);
    let Some(line) = out.lines().next().filter(|l| !l.is_empty()) else {
        return "eDP-1".to_string();
    };
    // `niri msg focused-output` ends with "(OUTPUT)".
    if let Some(open) = line.rfind('(') {
        if line.trim_end().ends_with(')') {
            let inner = &line[open + 1..line.trim_end().len() - 1];
            let inner = inner.trim();
            if !inner.is_empty() {
                return inner.to_string();
            }
        }
    }
    line.split_whitespace()
        .last()
        .unwrap_or("eDP-1")
        .to_string()
}

fn active_workspace_by_output() -> Vec<(String, i64)> {
    let mut result = Vec::new();
    let Some(Value::Array(workspaces)) = niri::query_any("Workspaces", &["workspaces"]) else {
        return result;
    };
    for workspace in workspaces {
        let output = get_str(&workspace, "output");
        if output.is_empty() {
            continue;
        }
        if get_bool(&workspace, "is_active") || get_bool(&workspace, "is_focused") {
            let id = get_i64(&workspace, "id");
            if let Some(slot) = result.iter_mut().find(|(name, _)| *name == output) {
                slot.1 = id;
            } else {
                result.push((output, id));
            }
        }
    }
    result
}

fn session_id() -> String {
    if let Ok(sid) = env::var("XDG_SESSION_ID") {
        if !sid.is_empty() {
            return sid;
        }
    }
    let mut cmd = Command::new("loginctl");
    cmd.args(["list-sessions", "--no-legend"]);
    let (out, _) = niri::run_command(cmd);
    let uid = niri::uid().to_string();
    for line in out.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 4 && fields[1] == uid && fields[3] != "-" {
            return fields[0].to_string();
        }
    }
    String::new()
}

fn session_locked() -> Option<bool> {
    let sid = session_id();
    if sid.is_empty() {
        return None;
    }
    let mut cmd = Command::new("loginctl");
    cmd.args(["show-session", &sid, "-p", "LockedHint", "--value"]);
    let (out, rc) = niri::run_command(cmd);
    if rc != 0 {
        return None;
    }
    match out.trim().to_lowercase().as_str() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

fn shim_state_path(name: &str) -> std::path::PathBuf {
    let base = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    std::path::Path::new(&base).join(format!("hyprctl-shim-{name}"))
}

fn dpms_on() -> bool {
    fs::read_to_string(shim_state_path("dpms"))
        .map(|v| v.trim() != "off")
        .unwrap_or(true)
}

pub fn set_dpms(on: bool) {
    let path = shim_state_path("dpms");
    let _ = fs::write(path, if on { "on" } else { "off" });
}

pub fn monitors(json_out: bool) -> String {
    let Some(Value::Object(outputs)) = niri::query_any("Outputs", &["outputs"]) else {
        return if json_out { "[]".to_string() } else { String::new() };
    };
    let focused = focused_output_name();
    let workspaces = active_workspace_by_output();
    let blockers: Vec<&str> = match session_locked() {
        None => vec!["WORKSPACE"],
        Some(true) => vec!["LOCK"],
        Some(false) => vec![],
    };
    let dpms = dpms_on();

    // niri exposes outputs as a JSON map whose key order changes between calls
    // (HashMap iteration). The Python shim inherited that, which made the
    // derived monitor `id` flap. Sorting by name makes the id stable; every
    // consumer matches monitors by name, and ids only need to agree within a
    // single payload.
    let mut entries: Vec<(&String, &Value)> = outputs.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));

    let mut result = Vec::new();
    for (index, (name, output)) in entries.into_iter().enumerate() {
        let logical = output.get("logical").filter(|v| v.is_object());
        let disabled = output.get("logical").is_none_or(Value::is_null);
        let mode_index = output
            .get("current_mode")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let modes: Vec<&Value> = output
            .get("modes")
            .and_then(Value::as_array)
            .map(|v| v.iter().collect())
            .unwrap_or_default();
        let current = modes.get(mode_index).copied();
        let get = |key: &str| logical.and_then(|v| v.get(key));

        let width = current
            .and_then(|v| v.get("width"))
            .and_then(Value::as_i64)
            .or_else(|| get("width").and_then(Value::as_i64))
            .unwrap_or(0);
        let height = current
            .and_then(|v| v.get("height"))
            .and_then(Value::as_i64)
            .or_else(|| get("height").and_then(Value::as_i64))
            .unwrap_or(0);
        let refresh = current
            .and_then(|v| v.get("refresh_rate"))
            .and_then(Value::as_f64)
            .unwrap_or(60000.0);
        let transform = transform_of(get("transform"));
        let active_workspace = workspaces
            .iter()
            .find(|(output_name, _)| output_name == name)
            .map(|(_, id)| *id)
            .unwrap_or(0);
        let available_modes: Vec<String> = modes
            .iter()
            .map(|mode| {
                format!(
                    "{}x{}@{:.2}Hz",
                    mode.get("width").and_then(Value::as_i64).unwrap_or(0),
                    mode.get("height").and_then(Value::as_i64).unwrap_or(0),
                    mode.get("refresh_rate").and_then(Value::as_f64).unwrap_or(0.0) / 1000.0
                )
            })
            .collect();

        result.push(json!({
            "id": index,
            "name": name,
            "width": width,
            "height": height,
            "physicalWidth": output
                .get("physical_size")
                .and_then(Value::as_array)
                .and_then(|size| size.first())
                .and_then(Value::as_i64)
                .unwrap_or(0),
            "physicalHeight": output
                .get("physical_size")
                .and_then(Value::as_array)
                .and_then(|size| size.get(1))
                .and_then(Value::as_i64)
                .unwrap_or(0),
            "scale": get("scale").and_then(Value::as_f64).unwrap_or(1.0),
            "x": get("x").and_then(Value::as_i64).unwrap_or(0),
            "y": get("y").and_then(Value::as_i64).unwrap_or(0),
            "transform": transform,
            "active": !disabled,
            "disabled": disabled,
            "focused": name == &focused || get("is_focused").and_then(Value::as_bool).unwrap_or(false),
            "refreshRate": refresh / 1000.0,
            "make": get_str(output, "make"),
            "model": get_str(output, "model"),
            "serial": output.get("serial").cloned().unwrap_or(Value::Null),
            "availableModes": available_modes,
            "activeWorkspace": { "id": active_workspace },
            "specialWorkspace": { "id": 0 },
            "dpmsStatus": dpms,
            "solitaryBlockedBy": blockers,
            "vrr": get_bool(output, "vrr_enabled"),
        }));
    }

    if json_out {
        return Value::Array(result).to_string();
    }
    let mut lines = Vec::new();
    for monitor in &result {
        lines.push(format!(
            "Monitor {} (ID {}):",
            get_str(monitor, "name"),
            get_i64(monitor, "id")
        ));
        lines.push(format!(
            "\t{}x{}@{} at {},{}",
            get_i64(monitor, "width"),
            get_i64(monitor, "height"),
            fmt_number(get_f64(monitor, "refreshRate")),
            get_i64(monitor, "x"),
            get_i64(monitor, "y")
        ));
        lines.push(format!("\tscale: {}", fmt_number(get_f64(monitor, "scale"))));
    }
    lines.join("\n")
}

fn is_empty_position(value: &Value) -> bool {
    value.is_null() || value.as_array().is_some_and(Vec::is_empty)
}

fn window_to_client(window: &Value) -> Value {
    let layout = window.get("layout").filter(|v| v.is_object());
    let tile = layout
        .and_then(|v| v.get("tile_size"))
        .and_then(Value::as_array);
    // Python's `or` chain treats null/empty as absent; mirror that, or a null
    // `tile_pos_in_workspace_view` leaks through as JSON null.
    // niri reports positions as floats at fractional scales, while Hyprland
    // clients use integers and slurp's stdin box parser only accepts `%d`.
    // Truncate like `size` below.
    let at = layout
        .and_then(|v| {
            v.get("tile_pos_in_workspace_view")
                .filter(|value| !is_empty_position(value))
                .or_else(|| {
                    v.get("pos_in_scrolling_layout")
                        .filter(|value| !is_empty_position(value))
                })
        })
        .and_then(Value::as_array)
        .map(|values| {
            json!([
                values.first().and_then(Value::as_f64).unwrap_or(0.0) as i64,
                values.get(1).and_then(Value::as_f64).unwrap_or(0.0) as i64
            ])
        })
        .unwrap_or_else(|| json!([0, 0]));
    let size = tile
        .map(|values| {
            json!([
                values.first().and_then(Value::as_f64).unwrap_or(0.0) as i64,
                values.get(1).and_then(Value::as_f64).unwrap_or(0.0) as i64
            ])
        })
        .unwrap_or_else(|| json!([0, 0]));
    let app_id = get_str(window, "app_id");
    let id = get_i64(window, "id");

    json!({
        "address": format!("0x{id:x}"),
        "mapped": true,
        "hidden": false,
        "at": at,
        "size": size,
        "workspace": { "id": get_i64(window, "workspace_id") },
        "floating": get_bool(window, "is_floating"),
        "class": app_id,
        "initialClass": app_id,
        "title": get_str(window, "title"),
        "pid": get_i64(window, "pid"),
        "focusHistoryID": id,
        "pinned": false,
        "fullscreen": 0,
        "grouped": [],
        "tags": [],
    })
}

pub fn clients(json_out: bool) -> String {
    let Some(Value::Array(windows)) = niri::query_any("Windows", &["windows"]) else {
        return if json_out { "[]".to_string() } else { String::new() };
    };
    let result: Vec<Value> = windows.iter().map(window_to_client).collect();
    if json_out {
        return Value::Array(result).to_string();
    }
    let mut lines = Vec::new();
    for client in &result {
        lines.push(format!(
            "Client {} -> {}",
            get_str(client, "address"),
            get_str(client, "title")
        ));
        lines.push(format!("\tclass: {}", get_str(client, "class")));
        lines.push(format!("\tpid: {}", get_i64(client, "pid")));
    }
    lines.join("\n")
}

pub fn active_window(json_out: bool) -> String {
    let Some(window) = niri::query_any("FocusedWindow", &["focused-window"]) else {
        return if json_out { "{}".to_string() } else { String::new() };
    };
    let client = window_to_client(&window);
    if json_out {
        return client.to_string();
    }
    let address = get_str(&client, "address");
    [
        format!("Window {address} -> {}", get_str(&client, "title")),
        format!("\tclass: {}", get_str(&client, "class")),
        format!("\tpid: {}", get_i64(&client, "pid")),
        format!("\taddress: {address}"),
    ]
    .join("\n")
}

pub fn active_workspace(json_out: bool) -> String {
    let workspaces = match niri::query_any("Workspaces", &["workspaces"]) {
        Some(Value::Array(list)) => list,
        _ => Vec::new(),
    };
    let mut focused: Option<&Value> = None;
    for workspace in &workspaces {
        if get_bool(workspace, "is_focused") || get_bool(workspace, "is_active") {
            focused = Some(workspace);
        }
    }
    let focused = focused.or_else(|| workspaces.first());
    let Some(focused) = focused else {
        return if json_out {
            json!({
                "id": 1,
                "name": "",
                "monitor": "",
                "tiledLayout": "dwindle",
                "windows": 0
            })
            .to_string()
        } else {
            String::new()
        };
    };

    let id = if focused.get("idx").is_some() {
        get_i64(focused, "idx")
    } else {
        focused.get("id").and_then(Value::as_i64).unwrap_or(1)
    };
    let windows = niri::query_any("Windows", &["windows"])
        .and_then(|v| v.as_array().cloned())
        .map(|list| {
            list.iter()
                .filter(|window| get_i64(window, "workspace_id") == get_i64(focused, "id"))
                .count()
        })
        .unwrap_or(0);
    let result = json!({
        "id": id,
        "name": get_str(focused, "name"),
        "monitor": get_str(focused, "output"),
        "tiledLayout": "dwindle",
        "windows": windows,
    });
    if json_out {
        return result.to_string();
    }
    format!(
        "workspace ID {} ({}) on {}",
        get_i64(&result, "id"),
        get_str(&result, "name"),
        get_str(&result, "monitor")
    )
}

pub fn devices(json_out: bool) -> String {
    let mut keyboards = Vec::new();
    if let Some(layouts) = niri::query_any("KeyboardLayouts", &["keyboard-layouts"]) {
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
        let current = layouts
            .get("current_idx")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        if !names.is_empty() {
            keyboards.push(json!({
                "name": "keyboard-0",
                "layout": names.join(","),
                "active_layout_index": current,
                "active_keymap": names.get(current).cloned().unwrap_or_default(),
                "main": true,
            }));
        }
    }
    let result = json!({
        "mice": [],
        "keyboards": keyboards,
        "touch": [],
        "tablets": [],
    });
    if json_out {
        return result.to_string();
    }
    let mut lines = Vec::new();
    if let Some(list) = result.get("keyboards").and_then(Value::as_array) {
        for keyboard in list {
            lines.push(format!(
                "Keyboard {}:\n\tactive keymap: {}",
                get_str(keyboard, "name"),
                get_str(keyboard, "active_keymap")
            ));
        }
    }
    lines.join("\n")
}

fn no_gaps() -> bool {
    let home = env::var("HOME").unwrap_or_default();
    std::path::Path::new(&home)
        .join(".local/state/omarchy/toggles/hypr/window-no-gaps.lua")
        .exists()
}

pub fn getoption(option: &str, json_out: bool) -> String {
    let mut int_value = 0i64;
    let mut bool_value = false;
    let mut float_value = 0.0f64;

    if option.contains("rounding") {
        int_value = if no_gaps() { 0 } else { 12 };
        float_value = int_value as f64;
    }
    if option.contains("gaps") {
        int_value = if no_gaps() { 0 } else { 8 };
    }
    if option.contains("animations") {
        bool_value = true;
        int_value = 1;
    }

    if json_out {
        return json!({
            "int": int_value,
            "bool": bool_value,
            "float": float_value,
            "str": "",
            "option": option,
        })
        .to_string();
    }
    format!("int: {int_value}")
}

pub fn binds(json_out: bool) -> String {
    binds::cmd_binds(json_out)
}

pub fn cursorpos() -> String {
    "0, 0".to_string()
}
