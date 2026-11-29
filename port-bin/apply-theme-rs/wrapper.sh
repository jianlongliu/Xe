#!/bin/sh
# omarchy-niri-apply-theme dispatcher: prefer the safe-Rust writer, fall back
# to Python only when the binary is missing or not executable.
set -u

bindir="$HOME/bin"
if [ ! -x "$bindir/omarchy-niri-apply-theme-rs" ] \
   && [ ! -f "$bindir/omarchy-niri-apply-theme.py" ]; then
  self=$(readlink -f -- "$0" 2>/dev/null) || self=$0
  bindir=$(CDPATH= cd -- "$(dirname -- "$self")" && pwd)
fi
rs="$bindir/omarchy-niri-apply-theme-rs"
py="$bindir/omarchy-niri-apply-theme.py"

if [ "${APPLY_THEME_IMPL:-}" = python ] || [ ! -x "$rs" ]; then
  exec "$py" "$@"
fi
exec "$rs" "$@"
