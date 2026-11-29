//! `hyprctl binds` is answered from the niri config, not from the compositor:
//! niri has no binds IPC verb. The config is split into `include`d modules, so
//! the reader follows includes the same way niri does.

use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static RE_INCLUDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"include\s+"([^"]+)"$"#).unwrap());
static RE_BINDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^binds\s*\{").unwrap());
static RE_CHORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\S+)\s+").unwrap());
static RE_ACTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^}]*)\}").unwrap());
static RE_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"hotkey-overlay-title="([^"]*)""#).unwrap());
static RE_SPAWN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""([^"]*)"|'([^']*)'|(\S+)"#).unwrap());

/// niri bind-syntax modifier masks (Hyprland-compatible). Mod maps to Super
/// here (niri on a TTY); this account uses Super as Mod.
const MOD_MASK: &[(&str, i64)] = &[
    ("mod", 64),
    ("super", 64),
    ("meta", 64),
    ("logo", 64),
    ("cmd", 64),
    ("win", 64),
    ("ctrl", 4),
    ("control", 4),
    ("alt", 8),
    ("shift", 1),
];

fn unquote_kdl(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2 {
        let first = value.chars().next().unwrap();
        if (first == '"' || first == '\'') && value.ends_with(first) {
            return value[first.len_utf8()..value.len() - first.len_utf8()]
                .trim()
                .to_string();
        }
    }
    value.to_string()
}

fn action_to_command(action: &str) -> String {
    let action = action.trim().trim_end_matches(';').trim();
    if action.is_empty() {
        return String::new();
    }
    if let Some(rest) = action.strip_prefix("spawn-sh") {
        let command = unquote_kdl(rest);
        return if command.is_empty() {
            unquote_kdl(action)
        } else {
            command
        };
    }
    if let Some(rest) = action.strip_prefix("spawn") {
        let mut tokens = Vec::new();
        for capture in RE_SPAWN.captures_iter(rest) {
            let token = capture
                .get(1)
                .or_else(|| capture.get(2))
                .or_else(|| capture.get(3))
                .map(|m| m.as_str())
                .unwrap_or("");
            if !token.is_empty() {
                tokens.push(token.to_string());
            }
        }
        return tokens.join(" ");
    }
    format!("niri msg action {action}")
}

fn action_description(attrs: &str, action: &str) -> String {
    if let Some(capture) = RE_TITLE.captures(attrs) {
        let title = capture.get(1).map(|m| m.as_str()).unwrap_or("");
        if !title.is_empty() {
            return title.to_string();
        }
    }
    let action = action.trim().trim_end_matches(';').trim();
    if action.starts_with("spawn") {
        return action_to_command(action);
    }
    let name = action
        .replace('-', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() {
        action.to_string()
    } else {
        name
    }
}

fn config_lines(path: &Path, seen: &mut HashSet<PathBuf>, out: &mut Vec<String>) {
    let key = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !seen.insert(key) {
        return;
    }
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let base = path.parent().unwrap_or(Path::new(""));
    for line in raw.lines() {
        let stripped = line.split("//").next().unwrap_or("").trim();
        if let Some(capture) = RE_INCLUDE.captures(stripped) {
            let target = base.join(capture.get(1).unwrap().as_str());
            config_lines(&target, seen, out);
            continue;
        }
        out.push(line.to_string());
    }
}

fn config_bindings() -> Vec<(i64, String, String, String)> {
    let home = env::var("HOME").unwrap_or_default();
    let config = Path::new(&home).join(".config/niri/config.kdl");
    let mut lines = Vec::new();
    let mut seen = HashSet::new();
    config_lines(&config, &mut seen, &mut lines);
    if lines.is_empty() {
        return Vec::new();
    }

    let mut rows = Vec::new();
    let mut in_binds = false;
    let mut depth = 0i32;
    for raw in lines {
        let line = raw.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if !in_binds {
            if RE_BINDS.is_match(line) {
                in_binds = true;
                depth = 1;
            }
            continue;
        }
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        if depth <= 0 {
            in_binds = false;
            continue;
        }

        let Some(chord_match) = RE_CHORD.captures(line) else {
            continue;
        };
        let whole = chord_match.get(0).unwrap();
        let chord = chord_match.get(1).unwrap().as_str();
        let rest = &line[whole.end()..];
        let Some(action_match) = RE_ACTION.captures(rest) else {
            continue;
        };
        let attrs = &rest[..action_match.get(0).unwrap().start()];
        let action = action_match.get(1).unwrap().as_str().trim();
        if action.is_empty() {
            continue;
        }

        let mut modmask = 0i64;
        let mut key = chord.to_string();
        for part in chord.split('+') {
            let part = part.trim();
            if let Some((_, mask)) = MOD_MASK
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(part))
            {
                modmask |= mask;
            } else {
                key = part.to_string();
            }
        }
        rows.push((
            modmask,
            key,
            action_description(attrs, action),
            action_to_command(action),
        ));
    }
    rows
}

pub fn cmd_binds(json_out: bool) -> String {
    let binds = config_bindings();
    if json_out {
        let result: Vec<Value> = binds
            .iter()
            .map(|(modmask, key, description, arg)| {
                json!({
                    "modmask": modmask,
                    "key": key,
                    "keycode": 0,
                    "description": description,
                    "dispatcher": "exec",
                    "arg": arg,
                })
            })
            .collect();
        return Value::Array(result).to_string();
    }
    let mut lines = Vec::new();
    for (modmask, key, description, arg) in &binds {
        lines.push("bind".to_string());
        lines.push(format!("\tmodmask: {modmask}"));
        lines.push(format!("\tkey: {key}"));
        lines.push("\tkeycode: 0".to_string());
        lines.push(format!("\tdescription: {description}"));
        lines.push("\tdispatcher: exec".to_string());
        lines.push(format!("\targ: {arg}"));
    }
    lines.join("\n")
}
