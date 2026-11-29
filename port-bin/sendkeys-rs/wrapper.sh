#!/bin/sh
# omarchy-sendkeys dispatcher: prefer the safe-Rust injector, fall back to
# Python only when the binary is missing or not executable.
#
# No crash fallback on purpose: a crash mid-chord would otherwise inject the
# same chord a second time.
set -u

bindir="$HOME/bin"
if [ ! -x "$bindir/omarchy-sendkeys-rs" ] && [ ! -f "$bindir/omarchy-sendkeys.py" ]; then
  self=$(readlink -f -- "$0" 2>/dev/null) || self=$0
  bindir=$(CDPATH= cd -- "$(dirname -- "$self")" && pwd)
fi
rs="$bindir/omarchy-sendkeys-rs"
py="$bindir/omarchy-sendkeys.py"

if [ "${SENDKEYS_IMPL:-}" = python ] || [ ! -x "$rs" ]; then
  exec "$py" "$@"
fi
exec "$rs" "$@"
