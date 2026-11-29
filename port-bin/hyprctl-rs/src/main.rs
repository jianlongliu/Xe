//! Experimental safe-Rust rewrite of `port-bin/hyprctl`.
//!
//! Contract: byte-for-byte compatible with the Python shim's CLI surface and
//! exit codes, which `port-bin/tests/test-hyprctl-shim.sh` pins down. Built as
//! a separate binary (`hyprctl-rs`) so the Python shim keeps answering `hyprctl`
//! until this one passes the suite.

#![forbid(unsafe_code)]

mod binds;
mod commands;
mod dispatch;
mod niri;

use std::env;

/// POSIX-ish tokenizer for `--batch`: quotes and backslash escapes, no globbing.
fn shlex_split(input: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(c);
                }
            }
            None => {
                if c == '\'' || c == '"' {
                    quote = Some(c);
                    started = true;
                } else if c == '\\' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                        started = true;
                    }
                } else if c.is_whitespace() {
                    if started || !current.is_empty() {
                        result.push(std::mem::take(&mut current));
                        started = false;
                    }
                } else {
                    current.push(c);
                }
            }
        }
    }
    if started || !current.is_empty() {
        result.push(current);
    }
    result
}

/// Run one invocation. `Some(text)` means "query output, print it"; `None`
/// means "action, print nothing". The second value is the exit status.
fn execute(args: &[String]) -> (Option<String>, i32) {
    let mut argv = args.to_vec();

    // Multiple-instance hyprland form: `hyprctl --instance <sig> …`.
    if argv.len() >= 2 && argv[0] == "--instance" {
        argv.drain(0..2);
    }

    let mut json_out = false;
    argv.retain(|arg| {
        if arg == "-j" || arg == "--json" {
            json_out = true;
            false
        } else {
            true
        }
    });

    if argv.is_empty() {
        return (None, 0);
    }

    // `--batch` runs several `hyprctl` forms in one invocation, joining their
    // output with a blank line. Style.qml reads rounding/gaps/animations this way.
    if argv[0] == "--batch" {
        let payload = argv[1..].join(" ");
        let mut chunks = Vec::new();
        for part in payload.split(';') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let mut call = shlex_split(part);
            if json_out {
                call.push("-j".to_string());
            }
            if let (Some(text), _) = execute(&call) {
                let text = text.trim();
                if !text.is_empty() {
                    chunks.push(text.to_string());
                }
            }
        }
        if chunks.is_empty() {
            return (None, 0);
        }
        return (Some(chunks.join("\n\n")), 0);
    }

    let command = argv[0].as_str();
    let rest = &argv[1..];

    match command {
        "monitors" => (Some(commands::monitors(json_out)), 0),
        "clients" => (Some(commands::clients(json_out)), 0),
        "activewindow" => (Some(commands::active_window(json_out)), 0),
        "activeworkspace" => (Some(commands::active_workspace(json_out)), 0),
        "devices" => (Some(commands::devices(json_out)), 0),
        "binds" => (Some(commands::binds(json_out)), 0),
        "cursorpos" => (Some(commands::cursorpos()), 0),
        "getoption" => {
            let option = rest.last().cloned().unwrap_or_default();
            (Some(commands::getoption(&option, json_out)), 0)
        }
        "dispatch" => (None, dispatch::dispatch(&rest.join(" "))),
        "switchxkblayout" => (
            None,
            dispatch::dispatch(&format!("switchxkblayout {}", rest.join(" "))),
        ),
        "eval" => (None, dispatch::eval(&rest.join(" "))),
        "reload" | "hyprsunset" | "keyword" | "setprop" | "print" | "binary"
        | "hyprctl" | "instance" | "instances" => (None, 0),
        _ => (None, 0),
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let (output, code) = execute(&args);
    if let Some(text) = output {
        println!("{text}");
    }
    std::process::exit(code);
}
