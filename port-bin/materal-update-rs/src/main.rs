//! Re-derive a matugen (Material 3) theme from the current wallpaper.
//!
//! Port of `port-bin/materal-update`. The Python original is the behavioural
//! oracle: the differential test runs both against a fake matugen/omarchy and
//! compares stdout, exit status, the generated colors.toml, and state.json.

#![forbid(unsafe_code)]

use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};

const STATIC_KEYS: &[&str] = &[
    "red",
    "yellow",
    "orange",
    "green",
    "cyan",
    "blue",
    "magenta",
    "brown",
    "bright_red",
    "bright_yellow",
    "bright_green",
    "bright_cyan",
    "bright_blue",
    "bright_magenta",
];
const DARKEN: f64 = 0.82;

fn die(message: &str) -> ! {
    eprintln!("materal-update: {message}");
    exit(1);
}

fn home() -> PathBuf {
    PathBuf::from(env::var("HOME").unwrap_or_default())
}

fn themes_dir() -> PathBuf {
    home().join(".config/omarchy/themes")
}

fn omarchy_path() -> PathBuf {
    env::var("OMARCHY_PATH")
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share/omarchy"))
}

fn current_dir() -> PathBuf {
    env::var("XDG_STATE_HOME")
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"))
        .join("omarchy/current")
}

fn state_path() -> PathBuf {
    home().join(".cache/materal/state.json")
}

fn guard_path() -> PathBuf {
    home().join(".cache/materal/guarded-by-internal")
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn which(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

fn active_slug() -> Option<String> {
    fs::read_to_string(current_dir().join("theme.name"))
        .ok()
        .map(|value| value.trim().to_string())
}

fn omarchy_bin() -> PathBuf {
    if let Some(found) = which("omarchy") {
        return found;
    }
    for candidate in [
        omarchy_path().join("bin/omarchy"),
        home().join(".local/bin/omarchy"),
    ] {
        if candidate.is_file() {
            return candidate;
        }
    }
    die("cannot find the omarchy executable");
}

fn theme_set_env(binary: &Path) -> Vec<(String, std::ffi::OsString)> {
    let mut parts: Vec<PathBuf> = vec![
        binary.parent().unwrap_or(Path::new("")).to_path_buf(),
        home().join("bin"),
        home().join(".local/bin"),
    ];
    if let Some(path) = env::var_os("PATH") {
        parts.extend(env::split_paths(&path).filter(|part| !part.as_os_str().is_empty()));
    }
    let mut seen = HashSet::new();
    parts.retain(|part| seen.insert(part.clone()));
    let joined = env::join_paths(parts).unwrap_or_default();
    vec![
        ("PATH".to_string(), joined),
        (
            "OMARCHY_PATH".to_string(),
            omarchy_path().into_os_string(),
        ),
        (
            "OMARCHY_THEME_SKIP_BACKGROUND".to_string(),
            "1".into(),
        ),
        ("OMARCHY_THEME_WAIT".to_string(), "1".into()),
    ]
}

fn wallpaper_path() -> PathBuf {
    let link = current_dir().join("background");
    if !link.exists() {
        die(&format!("no wallpaper at {}", link.display()));
    }
    fs::canonicalize(&link).unwrap_or(link)
}

fn wallpaper_id(path: &Path) -> (String, String) {
    let mut file = fs::File::open(path)
        .unwrap_or_else(|error| die(&format!("cannot read {}: {error}", path.display())));
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)
        .unwrap_or_else(|error| die(&format!("cannot hash {}: {error}", path.display())));
    (path.display().to_string(), format!("{:x}", hasher.finalize()))
}

fn parse_toml(path: &Path) -> toml::Value {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|error| die(&format!("cannot read {}: {error}", path.display())));
    text.parse::<toml::Value>()
        .unwrap_or_else(|error| die(&format!("cannot parse {}: {error}", path.display())))
}

fn hex_to_rgb(value: &str) -> [f64; 3] {
    let raw = value.trim_start_matches('#');
    let channel = |index: usize| -> f64 {
        raw.get(index..index + 2)
            .and_then(|part| u8::from_str_radix(part, 16).ok())
            .map(f64::from)
            .unwrap_or(0.0)
    };
    [channel(0), channel(2), channel(4)]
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

fn rgb_to_hex(rgb: [f64; 3]) -> String {
    let channel = |value: f64| -> u8 { py_round(value).clamp(0, 255) as u8 };
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(rgb[0]),
        channel(rgb[1]),
        channel(rgb[2])
    )
}

fn matugen_palette(wallpaper: &Path, scheme: &str, mode: &str) -> Value {
    let output = Command::new("matugen")
        .args([
            "image",
            &wallpaper.display().to_string(),
            "-t",
            &format!("scheme-{scheme}"),
            "-m",
            mode,
            "-j",
            "hex",
            "--source-color-index",
            "0",
            "--dry-run",
        ])
        .output()
        .unwrap_or_else(|error| die(&format!("cannot run matugen: {error}")));
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        die(&format!(
            "matugen failed: {}",
            if stderr.is_empty() { stdout } else { stderr }
        ));
    }
    let value: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| die(&format!("unexpected matugen output: {error}")));
    value
        .get("colors")
        .cloned()
        .unwrap_or_else(|| die("unexpected matugen output: missing colors"))
}

fn pick(palette: &Value, name: &str, mode: &str) -> String {
    let entry = palette
        .get(name)
        .unwrap_or_else(|| die(&format!("matugen palette has no '{name}'")));
    for variant in [Some(mode), Some("default"), None] {
        let value = match variant {
            Some(key) => entry.get(key),
            None => Some(entry),
        };
        let Some(value) = value else {
            continue;
        };
        if let Some(color) = value.get("color").and_then(Value::as_str) {
            return color.to_string();
        }
        if let Some(color) = value.as_str() {
            return color.to_string();
        }
    }
    die(&format!("matugen palette entry '{name}' has no usable colour"));
}

fn static_block() -> HashMap<String, String> {
    let source = omarchy_path().join("themes/catppuccin/colors.toml");
    let text = fs::read_to_string(&source)
        .unwrap_or_else(|_| die(&format!("cannot read {} for the static ANSI colours", source.display())));
    let re = Regex::new(r#"(?m)^(\w+)\s*=\s*"([^"]+)""#).unwrap();
    let mut found = HashMap::new();
    for captures in re.captures_iter(&text) {
        found.insert(captures[1].to_string(), captures[2].to_string());
    }
    let missing: Vec<&str> = STATIC_KEYS
        .iter()
        .copied()
        .filter(|key| !found.contains_key(*key))
        .collect();
    if !missing.is_empty() {
        die(&format!("{} lacks {}", source.display(), missing.join(", ")));
    }
    STATIC_KEYS
        .iter()
        .map(|key| ((*key).to_string(), found[*key].clone()))
        .collect()
}

fn render_colors(palette: &Value, mode: &str) -> String {
    let g = |name: &str| pick(palette, name, mode);
    let surface_lowest = g("surface_container_lowest");
    let darker = rgb_to_hex(hex_to_rgb(&surface_lowest).map(|channel| channel * DARKEN));
    let ansi = static_block();
    let strip = |value: String| value.trim_start_matches('#').to_string();

    let mut out = String::new();
    out.push_str(&format!("mode = \"{mode}\"\n\n"));
    out.push_str(&format!("accent = \"{}\"\n", g("primary")));
    out.push_str(&format!("selection = \"{}\"\n", g("primary_container")));
    out.push_str(&format!("muted = \"{}\"\n\n", g("on_surface_variant")));
    out.push_str(&format!(
        "hyprland_inactive_border = \"rgba({}aa)\"\n",
        strip(g("outline"))
    ));
    out.push_str(&format!(
        "hyprland_active_border = \"rgba({}ff) rgba({}ff) rgba({}ff) 45deg\"\n\n",
        strip(g("primary")),
        strip(g("tertiary")),
        strip(g("primary_container"))
    ));
    out.push_str(&format!("background = \"{}\"\n", g("surface")));
    out.push_str(&format!("dark_background = \"{surface_lowest}\"\n"));
    out.push_str(&format!("darker_background = \"{darker}\"\n"));
    out.push_str(&format!(
        "lighter_background = \"{}\"\n\n",
        g("surface_container_high")
    ));
    out.push_str(&format!("foreground = \"{}\"\n", g("on_surface")));
    out.push_str(&format!(
        "dark_foreground = \"{}\"\n",
        g("on_surface_variant")
    ));
    out.push_str(&format!("light_foreground = \"{}\"\n", g("on_surface")));
    out.push_str(&format!("bright_foreground = \"{}\"\n\n", g("on_surface")));
    for key in ["red", "yellow", "orange", "green", "cyan", "blue", "magenta", "brown"] {
        out.push_str(&format!("{key} = \"{}\"\n", ansi[key]));
    }
    for key in STATIC_KEYS.iter().filter(|key| key.starts_with("bright_")) {
        out.push_str(&format!("{key} = \"{}\"\n", ansi[*key]));
    }
    out
}

fn pretty_state(value: &Value) -> String {
    format!("{}\n", serde_json::to_string_pretty(value).unwrap())
}

fn main() {
    let argv: Vec<String> = env::args().skip(1).collect();
    let flags: HashSet<&str> = argv
        .iter()
        .filter(|arg| arg.starts_with('-'))
        .map(String::as_str)
        .collect();
    let unknown: Vec<&&str> = flags
        .iter()
        .filter(|flag| !matches!(**flag, "--force" | "--no-apply" | "--print"))
        .collect();
    if !unknown.is_empty() {
        let mut names: Vec<&str> = unknown.iter().map(|flag| **flag).collect();
        names.sort_unstable();
        die(&format!("unknown option(s): {}", names.join(" ")));
    }
    let rest: Vec<&String> = argv.iter().filter(|arg| !arg.starts_with('-')).collect();
    if rest.len() > 1 {
        die("at most one slug argument");
    }
    let explicit = !rest.is_empty();
    let slug = rest
        .first()
        .map(|value| (*value).clone())
        .or_else(active_slug);
    let Some(slug) = slug else {
        die("no slug given and the active theme is unknown");
    };

    let theme_dir = themes_dir().join(&slug);
    let meta_path = theme_dir.join("matugen.toml");
    if !meta_path.is_file() {
        if explicit {
            die(&format!(
                "{} is not a matugen theme (no matugen.toml)",
                theme_dir.display()
            ));
        }
        return;
    }

    let meta = parse_toml(&meta_path);
    let Some(scheme) = meta.get("scheme").and_then(toml::Value::as_str) else {
        die(&format!("{} has no scheme", meta_path.display()));
    };
    let mode = meta
        .get("mode")
        .and_then(toml::Value::as_str)
        .unwrap_or("dark");
    let scheme = scheme.to_string();
    let mode = mode.to_string();
    let colors_file = theme_dir.join("colors.toml");

    for attempt in 0..3 {
        let wallpaper = wallpaper_path();
        let (wallpaper_name, wallpaper_hash) = wallpaper_id(&wallpaper);
        let wanted = json!({
            "slug": slug,
            "scheme": scheme,
            "mode": mode,
            "darken": DARKEN,
            "wallpaper": wallpaper_name,
            "sha256": wallpaper_hash,
        });

        if attempt == 0
            && !flags.contains("--force")
            && !flags.contains("--print")
            && colors_file.is_file()
        {
            if let Ok(text) = fs::read_to_string(state_path()) {
                if serde_json::from_str::<Value>(&text).ok() == Some(wanted.clone()) {
                    println!(
                        "materal-update: {slug} already matches {}; nothing to do",
                        wallpaper
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    );
                    return;
                }
            }
        }

        let text = render_colors(&matugen_palette(&wallpaper, &scheme, &mode), &mode);
        if flags.contains("--print") {
            print!("{text}");
            return;
        }

        if let Err(error) = fs::write(&colors_file, &text) {
            die(&format!("cannot write {}: {error}", colors_file.display()));
        }
        if let Some(parent) = state_path().parent() {
            let _ = fs::create_dir_all(parent);
        }

        if flags.contains("--no-apply") {
            let _ = fs::write(state_path(), pretty_state(&wanted));
            println!(
                "materal-update: rewrote {}/colors.toml from {}",
                theme_dir.display(),
                wallpaper
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
            return;
        }

        if let Some(parent) = guard_path().parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(guard_path(), b"");
        let binary = omarchy_bin();
        let output = Command::new(&binary)
            .args(["theme", "set", &slug])
            .envs(theme_set_env(&binary))
            .output()
            .unwrap_or_else(|error| die(&format!("cannot run {}: {error}", binary.display())));
        let _ = fs::remove_file(guard_path());
        if !output.status.success() {
            eprint!(
                "{}{}",
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout)
            );
            die(&format!("omarchy theme set {slug} failed"));
        }

        let staged = current_dir().join("theme/colors.toml");
        match fs::read_to_string(&staged) {
            Ok(staged_text) if staged_text != text => eprintln!(
                "materal-update: warning: {} does not match the palette just written",
                staged.display()
            ),
            Err(error) => eprintln!(
                "materal-update: warning: cannot read {} ({error})",
                staged.display()
            ),
            _ => {}
        }

        let fresh = wallpaper_path();
        if wallpaper_id(&fresh).1 == wallpaper_id(&wallpaper).1 {
            let _ = fs::write(state_path(), pretty_state(&wanted));
            println!(
                "materal-update: {slug} re-derived from {} and re-applied",
                wallpaper
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
            return;
        }
        println!(
            "materal-update: wallpaper moved to {} while applying; re-deriving",
            fresh
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        );

        let fresh = wallpaper_path();
        if wallpaper_id(&fresh).1 == wallpaper_id(&wallpaper).1 {
            let _ = fs::write(state_path(), pretty_state(&wanted));
            println!(
                "materal-update: {slug} re-derived from {} and re-applied",
                wallpaper
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
            return;
        }
        println!(
            "materal-update: wallpaper moved to {} while applying; re-deriving",
            fresh
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
    }
    die("the wallpaper kept changing; giving up");
}
