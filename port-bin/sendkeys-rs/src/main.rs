//! `omarchy-sendkeys` in safe Rust.
//!
//! Creates a temporary uinput keyboard, emits the chords, destroys it. The
//! Python original documents why this is not `wtype`: wtype pushes its own
//! keymap (GTK4 clients cannot decode it) and cannot release a physically held
//! Super. The uinput ioctls live in the `evdev` crate; this crate is
//! `#![forbid(unsafe_code)]`.
//!
//! `UIKEY_DRY_RUN=1` prints the parsed chords instead of opening /dev/uinput,
//! which is what the contract test uses.

#![forbid(unsafe_code)]

use evdev::{uinput::VirtualDevice, AttributeSet, EventType, InputEvent, KeyCode};
use std::env;
use std::io;
use std::thread;
use std::time::Duration;

const HELP: &str = "\
usage:
  omarchy-sendkeys ctrl+Insert
  omarchy-sendkeys ctrl+c shift+Insert
  omarchy-sendkeys --hold 5 super
  omarchy-sendkeys -super+ctrl+Insert   # '-' prefix = release only
";

fn key_code(name: &str) -> Option<u16> {
    Some(match name {
        "ctrl" | "leftctrl" => 29,
        "shift" | "leftshift" => 42,
        "alt" | "leftalt" => 56,
        "super" | "leftmeta" => 125,
        "insert" => 110,
        "delete" => 111,
        "home" => 102,
        "end" => 107,
        "pageup" => 104,
        "pagedown" => 109,
        "enter" => 28,
        "escape" => 1,
        "backspace" => 14,
        "tab" => 15,
        "space" => 57,
        "comma" => 51,
        "period" => 52,
        "a" => 30,
        "c" => 46,
        "e" => 18,
        "h" => 35,
        "i" => 23,
        "j" => 36,
        "k" => 37,
        "l" => 38,
        "n" => 49,
        "o" => 24,
        "u" => 22,
        "v" => 47,
        "x" => 45,
        "z" => 44,
        _ => return None,
    })
}

fn parse_chord(chord: &str) -> Option<(Vec<u16>, Vec<u16>)> {
    let parts: Vec<String> = chord.split('+').map(|part| part.to_lowercase()).collect();
    let mut downs = Vec::new();
    let mut ups = Vec::new();
    let mut unknown = Vec::new();

    for part in &parts {
        let name = part.trim_start_matches('-');
        match key_code(name) {
            Some(code) if part.starts_with('-') => ups.push(code),
            Some(code) => downs.push(code),
            None => unknown.push(name.to_string()),
        }
    }
    if !unknown.is_empty() {
        eprintln!("未知键: {unknown:?}");
        return None;
    }
    Some((downs, ups))
}

fn env_seconds(name: &str, default: f64) -> f64 {
    env::var(name)
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(default)
        .max(0.0)
}

fn emit_codes(device: &mut VirtualDevice, codes: &[u16], value: i32) -> io::Result<()> {
    if codes.is_empty() {
        return Ok(());
    }
    let events: Vec<InputEvent> = codes
        .iter()
        .map(|&code| InputEvent::new(EventType::KEY.0, code, value))
        .collect();
    device.emit(&events)
}

fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let mut hold = 0.0f64;
    if args.first().map(String::as_str) == Some("--hold") {
        if args.len() < 2 {
            eprintln!("--hold needs a number");
            std::process::exit(2);
        }
        hold = args[1].parse::<f64>().unwrap_or(0.0).max(0.0);
        args.drain(0..2);
    }
    if args.is_empty() {
        print!("{HELP}");
        std::process::exit(2);
    }

    let mut parsed = Vec::new();
    for chord in &args {
        match parse_chord(chord) {
            Some(parsed_chord) => parsed.push(parsed_chord),
            None => std::process::exit(2),
        }
    }

    if env::var("UIKEY_DRY_RUN").ok().as_deref() == Some("1") {
        for (downs, ups) in &parsed {
            let join = |codes: &[u16]| {
                codes
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            };
            println!("down={} up={}", join(downs), join(ups));
        }
        return;
    }

    let wait = env_seconds("UIKEY_WAIT", 0.25);
    let tail = env_seconds("UIKEY_TAIL", 0.15);
    let device_test = env::var("UIKEY_DEVICE_TEST").ok().as_deref() == Some("1");

    let mut keys = AttributeSet::<KeyCode>::new();
    // udev only classifies the device as a keyboard (not just a key pad) when
    // the whole 1..248 range is declared; libinput then ignores it otherwise.
    for code in 1..=248u16 {
        keys.insert(KeyCode::new(code));
    }

    let built = VirtualDevice::builder().and_then(|builder| {
        builder
            .name("omarchy-sendkeys")
            .with_keys(&keys)
            .and_then(|builder| builder.build())
    });
    let mut device = match built {
        Ok(device) => device,
        Err(error) => {
            eprintln!("打不开 /dev/uinput: {error}（需要对该设备有写权限）");
            std::process::exit(1);
        }
    };

    thread::sleep(Duration::from_secs_f64(wait));
    if device_test {
        // Build/destroy only: proves /dev/uinput access and device setup
        // without injecting anything.
        return;
    }
    for (downs, ups) in &parsed {
        if let Err(error) = emit_codes(&mut device, ups, 0) {
            eprintln!("uinput: {error}");
            std::process::exit(1);
        }
        if let Err(error) = emit_codes(&mut device, downs, 1) {
            eprintln!("uinput: {error}");
            std::process::exit(1);
        }
        if hold > 0.0 {
            thread::sleep(Duration::from_secs_f64(hold));
        }
        let mut released = downs.clone();
        released.reverse();
        if let Err(error) = emit_codes(&mut device, &released, 0) {
            eprintln!("uinput: {error}");
            std::process::exit(1);
        }
    }
    thread::sleep(Duration::from_secs_f64(tail));
}
