#!/bin/sh
# hyprpicker dispatcher: prefer the safe-Rust picker, fall back to Python only
# when the binary is missing or not executable.
#
# No crash fallback on purpose: a crash after niri's picker opened would start a
# second picker if this re-ran the Python shim.
set -u

bindir="$HOME/bin"
if [ ! -x "$bindir/hyprpicker-rs" ] && [ ! -f "$bindir/hyprpicker.py" ]; then
  self=$(readlink -f -- "$0" 2>/dev/null) || self=$0
  bindir=$(CDPATH= cd -- "$(dirname -- "$self")" && pwd)
fi
rs="$bindir/hyprpicker-rs"
py="$bindir/hyprpicker.py"

if [ "${HYPRPICKER_IMPL:-}" = python ] || [ ! -x "$rs" ]; then
  exec "$py" "$@"
fi
exec "$rs" "$@"
