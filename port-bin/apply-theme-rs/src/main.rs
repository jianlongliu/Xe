//! Re-apply the current Omarchy theme's border colours into niri's config.
//!
//! Port of `port-bin/omarchy-niri-apply-theme`. The Python original is the
//! behavioural oracle: the differential test runs both against the same temp
//! HOME and compares stdout, exit status, and the resulting config bytes.

#![forbid(unsafe_code)]

use regex::Regex;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

static RE_RGBA_HEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^rgba\(([0-9a-fA-F]{6,8})\)$").unwrap());
static RE_RGBA_DEC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^rgba?\((\d+)\s*,\s*(\d+)\s*,\s*(\d+)(?:\s*,\s*([\d.]+))?\)$").unwrap()
});
static RE_HEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#([0-9a-fA-F]{6,8})$").unwrap());
static RE_ANGLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(-?[\d.]+)deg$").unwrap());
static RE_ACTIVE_STR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*local\s+active_border_color\s*=\s*"([^"]+)""#).unwrap()
});
static RE_ACTIVE_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*local\s+active_border_color\s*=\s*\{[^}]*?"([^"]+)""#).unwrap()
});
static RE_INACTIVE_STR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*local\s+inactive_border_color\s*=\s*"([^"]+)""#).unwrap()
});
static RE_INACTIVE_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*local\s+inactive_border_color\s*=\s*\{[^}]*?"([^"]+)""#).unwrap()
});
static RE_LUA_GRADIENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*local\s+active_border_color\s*=\s*\{(.*)\}\s*$").unwrap()
});
static RE_QUOTED_COLOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""(rgba?\([^"]*\)|#[0-9a-fA-F]{3,8})""#).unwrap());
static RE_LUA_ANGLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"angle\s*=\s*(-?[\d.]+)").unwrap());
static RE_INCLUDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*include\s+"([^"]+)""#).unwrap());
static RE_FOREGROUND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"active-border-foreground\s*=").unwrap());
static RE_QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"]*)""#).unwrap());

const INVISIBLE: &str = "#00000000";

fn home() -> PathBuf {
    PathBuf::from(env::var("HOME").unwrap_or_default())
}

fn normalize(color: &str) -> Option<String> {
    let value = color.trim().trim_matches('"');
    if value.is_empty() {
        return None;
    }
    if let Some(captures) = RE_RGBA_HEX.captures(value) {
        return Some(format!("#{}", captures[1].to_lowercase()));
    }
    if let Some(captures) = RE_RGBA_DEC.captures(value) {
        let r: i64 = captures[1].parse().ok()?;
        let g: i64 = captures[2].parse().ok()?;
        let b: i64 = captures[3].parse().ok()?;
        if let Some(alpha) = captures.get(4) {
            let alpha: f64 = alpha.as_str().parse().ok()?;
            let alpha = py_round(alpha * 255.0);
            return Some(format!("#{r:02x}{g:02x}{b:02x}{alpha:02x}"));
        }
        return Some(format!("#{r:02x}{g:02x}{b:02x}"));
    }
    if let Some(captures) = RE_HEX.captures(value) {
        return Some(format!("#{}", captures[1].to_lowercase()));
    }
    None
}

fn parse_gradient_spec(spec: &str) -> (Vec<String>, Option<String>) {
    let mut colours = Vec::new();
    let mut angle = None;
    for token in spec.trim().trim_matches('"').split_whitespace() {
        if let Some(captures) = RE_ANGLE.captures(token) {
            angle = Some(captures[1].to_string());
            continue;
        }
        if let Some(colour) = normalize(token) {
            colours.push(colour);
        }
    }
    (colours, angle)
}

fn py_round(value: f64) -> i64 {
    let floor = value.floor();
    if (value - floor - 0.5).abs() < 1e-9 {
        let floor = floor as i64;
        if floor % 2 == 0 { floor } else { floor + 1 }
    } else {
        value.round() as i64
    }
}

fn niri_angle(theme_angle: Option<&str>) -> String {
    let degrees = theme_angle
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0);
    format!("{}", py_round(degrees + 90.0).rem_euclid(360))
}

fn extract_colors(lua: &Path) -> (Option<String>, Option<String>) {
    let Ok(text) = fs::read_to_string(lua) else {
        return (None, None);
    };
    let mut active = None;
    let mut inactive = None;
    for line in text.lines() {
        if let Some(captures) = RE_ACTIVE_STR.captures(line) {
            active = Some(captures[1].to_string());
        }
        if let Some(captures) = RE_ACTIVE_TABLE.captures(line) {
            active = Some(captures[1].to_string());
        }
        if let Some(captures) = RE_INACTIVE_STR.captures(line) {
            inactive = Some(captures[1].to_string());
        }
        if let Some(captures) = RE_INACTIVE_TABLE.captures(line) {
            inactive = Some(captures[1].to_string());
        }
    }
    (
        active.and_then(|value| normalize(&value)),
        inactive.and_then(|value| normalize(&value)),
    )
}

fn extract_lua_gradient(lua: &Path) -> (Vec<String>, Option<String>) {
    let Ok(text) = fs::read_to_string(lua) else {
        return (Vec::new(), None);
    };
    let Some(captures) = RE_LUA_GRADIENT.captures(&text) else {
        return (Vec::new(), None);
    };
    let body = captures.get(1).map(|m| m.as_str()).unwrap_or("");
    let angle = RE_LUA_ANGLE
        .captures(body)
        .and_then(|captures| captures.get(1))
        .map(|m| m.as_str().to_string());
    let colours = RE_QUOTED_COLOR
        .captures_iter(body)
        .filter_map(|captures| normalize(&captures[1]))
        .collect();
    (colours, angle)
}

fn extract_menu_gradient(shell: &Path, lua: &Path) -> (Vec<String>, Option<String>) {
    if let Ok(text) = fs::read_to_string(shell) {
        let mut in_hyprland = false;
        for line in text.lines() {
            let stripped = line.trim();
            if stripped.starts_with('[') {
                in_hyprland = stripped.starts_with("[hyprland]");
                continue;
            }
            if !in_hyprland || stripped.starts_with('#') {
                continue;
            }
            if RE_FOREGROUND.is_match(stripped) {
                if let Some(spec) = RE_QUOTED.captures(stripped) {
                    let (colours, angle) = parse_gradient_spec(&spec[1]);
                    if !colours.is_empty() {
                        return (colours, angle);
                    }
                }
            }
        }
    }
    extract_lua_gradient(lua)
}

fn split_stops(colours: &[String], single: bool) -> ((String, String), (String, String)) {
    if colours.is_empty() {
        return ((String::new(), String::new()), (String::new(), String::new()));
    }
    if single || colours.len() < 3 {
        let pair = (colours[0].clone(), colours[colours.len() - 1].clone());
        return (pair.clone(), pair);
    }
    let mid = colours.len() / 2;
    (
        (colours[0].clone(), colours[mid].clone()),
        (colours[mid].clone(), colours[colours.len() - 1].clone()),
    )
}

fn gradient_args(stops: &(String, String), angle: Option<&str>) -> String {
    format!(
        "from=\"{}\" to=\"{}\" angle={}",
        stops.0,
        stops.1,
        niri_angle(angle)
    )
}

fn find_block(lines: &[String], name: &str) -> (i32, i32) {
    let mut depth = 0i32;
    let mut open_at = -1i32;
    for (index, line) in lines.iter().enumerate() {
        let stripped = line.trim();
        if open_at < 0 {
            if let Some(rest) = stripped.strip_prefix(name) {
                if rest.trim_start().starts_with('{') {
                    open_at = index as i32;
                    depth = 1;
                }
            }
            continue;
        }
        depth += stripped.matches('{').count() as i32 - stripped.matches('}').count() as i32;
        if depth <= 0 {
            return (open_at, index as i32);
        }
    }
    (-1, -1)
}

fn key_match(stripped: &str, key: &str) -> bool {
    let Some(rest) = stripped.strip_prefix(key) else {
        return false;
    };
    !rest
        .chars()
        .next()
        .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
}

fn leading_whitespace(line: &str) -> &str {
    let end = line
        .char_indices()
        .find(|(_, ch)| !ch.is_whitespace())
        .map(|(index, _)| index)
        .unwrap_or(line.len());
    &line[..end]
}

fn starts_with_key_line(stripped: &str) -> bool {
    let mut chars = stripped.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphanumeric() || first == '_') {
        return false;
    }
    for ch in chars {
        if ch == ' ' || ch == '\t' {
            return true;
        }
        if !(ch.is_alphanumeric() || ch == '_' || ch == '-') {
            return false;
        }
    }
    false
}

fn set_key(
    lines: &mut Vec<String>,
    open_at: i32,
    close_at: i32,
    key: &str,
    args: &str,
    indent: &str,
) -> usize {
    for index in (open_at + 1) as usize..close_at as usize {
        if key_match(lines[index].trim(), key) {
            let own = leading_whitespace(&lines[index]);
            lines[index] = format!("{own}{key} {args}\n");
            return index;
        }
    }
    let mut anchor = (open_at + 1) as usize;
    for index in (open_at + 1) as usize..close_at as usize {
        if starts_with_key_line(lines[index].trim()) {
            anchor = index + 1;
            break;
        }
    }
    lines.insert(anchor, format!("{indent}{key} {args}\n"));
    anchor
}

fn drop_key(lines: &mut Vec<String>, open_at: i32, close_at: i32, key: &str) {
    for index in ((open_at + 1) as usize..close_at as usize).rev() {
        if key_match(lines[index].trim(), key) {
            lines.remove(index);
        }
    }
}

fn set_flag(lines: &mut Vec<String>, open_at: i32, close_at: i32, flag: &str, indent: &str) {
    for index in (open_at + 1) as usize..close_at as usize {
        let stripped = lines[index].trim();
        if stripped == "on" || stripped == "off" {
            lines[index] = format!("{indent}{flag}\n");
            return;
        }
    }
    let mut index = (open_at + 1) as usize;
    while index < close_at as usize && lines[index].trim_start().starts_with("//") {
        index += 1;
    }
    lines.insert(index, format!("{indent}{flag}\n"));
}

fn patch_ring(
    text: &str,
    active: Option<&str>,
    inactive: Option<&str>,
    gradient: &(Vec<String>, Option<String>),
    single: bool,
) -> (String, bool) {
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let stop_pairs = if gradient.0.len() >= 2 {
        Some(split_stops(&gradient.0, single))
    } else {
        None
    };
    let angle = gradient.1.as_deref();

    let (ring_open, ring_close) = find_block(&lines, "focus-ring");
    if ring_open < 0 {
        return (text.to_string(), false);
    }
    let indent = format!(
        "{}    ",
        leading_whitespace(&lines[ring_open as usize])
    );
    set_flag(&mut lines, ring_open, ring_close, "on", &indent);
    let (ring_open, ring_close) = find_block(&lines, "focus-ring");
    let active_fallback = active
        .map(str::to_string)
        .or_else(|| gradient.0.first().cloned())
        .unwrap_or_default();
    set_key(
        &mut lines,
        ring_open,
        ring_close,
        "active-color",
        &format!("\"{active_fallback}\""),
        &indent,
    );
    set_key(
        &mut lines,
        ring_open,
        ring_close,
        "inactive-color",
        &format!("\"{}\"", inactive.unwrap_or("#505050")),
        &indent,
    );

    let two_band = stop_pairs
        .as_ref()
        .is_some_and(|pairs| pairs.0 != pairs.1);
    if let Some(pairs) = &stop_pairs {
        set_key(
            &mut lines,
            ring_open,
            ring_close,
            "active-gradient",
            &gradient_args(&pairs.0, angle),
            &indent,
        );
    } else {
        drop_key(&mut lines, ring_open, ring_close, "active-gradient");
    }

    let (border_open, border_close) = find_block(&lines, "border");
    if border_open >= 0 {
        let b_indent = format!(
            "{}    ",
            leading_whitespace(&lines[border_open as usize])
        );
        if two_band {
            let mid = gradient.0[gradient.0.len() / 2].clone();
            set_flag(&mut lines, border_open, border_close, "on", &b_indent);
            let (border_open, border_close) = find_block(&lines, "border");
            set_key(
                &mut lines,
                border_open,
                border_close,
                "active-color",
                &format!("\"{mid}\""),
                &b_indent,
            );
            set_key(
                &mut lines,
                border_open,
                border_close,
                "inactive-color",
                &format!("\"{INVISIBLE}\""),
                &b_indent,
            );
            set_key(
                &mut lines,
                border_open,
                border_close,
                "active-gradient",
                &gradient_args(&stop_pairs.as_ref().unwrap().1, angle),
                &b_indent,
            );
            set_key(
                &mut lines,
                border_open,
                border_close,
                "inactive-gradient",
                &gradient_args(&(INVISIBLE.to_string(), INVISIBLE.to_string()), angle),
                &b_indent,
            );
        } else {
            set_flag(&mut lines, border_open, border_close, "off", &b_indent);
            let (border_open, border_close) = find_block(&lines, "border");
            drop_key(&mut lines, border_open, border_close, "active-gradient");
            drop_key(&mut lines, border_open, border_close, "inactive-gradient");
        }
    }

    (lines.concat(), true)
}

fn candidate_configs(config: &Path) -> Vec<PathBuf> {
    let mut paths = vec![config.to_path_buf()];
    let Ok(text) = fs::read_to_string(config) else {
        return paths;
    };
    for captures in RE_INCLUDE.captures_iter(&text) {
        let candidate = config
            .parent()
            .unwrap_or(Path::new(""))
            .join(&captures[1]);
        if candidate.is_file() {
            paths.push(fs::canonicalize(&candidate).unwrap_or(candidate));
        }
    }
    paths
}

fn backup_path(original: &Path) -> PathBuf {
    let home = home();
    let relative = original.strip_prefix(&home).unwrap_or(original);
    home.join(".local/state/backups").join(relative)
}

fn describe(
    active: Option<&str>,
    gradient: &(Vec<String>, Option<String>),
    single: bool,
) -> String {
    if gradient.0.len() >= 2 {
        let (outer, inner) = split_stops(&gradient.0, single);
        if outer != inner {
            return format!(
                "{}->{} + {}->{} ring bands at niri angle {}",
                outer.0,
                outer.1,
                inner.0,
                inner.1,
                niri_angle(gradient.1.as_deref())
            );
        }
        return format!(
            "single {}->{} ring at niri angle {}",
            outer.0,
            outer.1,
            niri_angle(gradient.1.as_deref())
        );
    }
    format!("flat {} ring", active.unwrap_or(""))
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let reload = args.iter().any(|arg| arg == "--reload");
    let single = args.iter().any(|arg| arg == "--single-band");

    let home = home();
    let lua = home.join(".local/state/omarchy/current/theme/hyprland.lua");
    let shell = home.join(".local/state/omarchy/current/theme/shell.toml");
    let config = home.join(".config/niri/config.kdl");

    let (active, inactive) = extract_colors(&lua);
    let gradient = extract_menu_gradient(&shell, &lua);
    if active.is_none() && inactive.is_none() {
        println!(
            "omarchy-niri-apply-theme: no theme border colours found; leaving niri config untouched"
        );
        std::process::exit(1);
    }

    let mut found = false;
    for path in candidate_configs(&config) {
        let Ok(original) = fs::read_to_string(&path) else {
            continue;
        };
        let (patched, ok) = patch_ring(
            &original,
            active.as_deref(),
            inactive.as_deref(),
            &gradient,
            single,
        );
        if !ok {
            continue;
        }
        found = true;
        if patched == original {
            println!(
                "omarchy-niri-apply-theme: colours already up to date ({})",
                describe(active.as_deref(), &gradient, single)
            );
        } else {
            let backup = backup_path(&PathBuf::from(format!("{}.bak-niri-theme", path.display())));
            if let Some(parent) = backup.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::copy(&path, &backup);
            let _ = fs::write(&path, &patched);
            println!(
                "omarchy-niri-apply-theme: wrote {} to {}",
                describe(active.as_deref(), &gradient, single),
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
        }
        break;
    }

    if !found {
        println!(
            "omarchy-niri-apply-theme: no focus-ring block found in {} or its includes",
            config
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        std::process::exit(1);
    }

    if reload {
        let _ = Command::new("niri")
            .args(["msg", "action", "load-config-file"])
            .status();
    }
}
