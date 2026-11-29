#!/bin/sh
# omarchy-universal-clipboard dispatcher: prefer the safe-Rust shim, fall back
# to Python only when the binary is missing or not executable.
#
# No crash fallback on purpose: the shim execs omarchy-sendkeys, and retrying a
# paste could inject the chord twice.
set -u

bindir="$HOME/bin"
if [ ! -x "$bindir/omarchy-universal-clipboard-rs" ] \
   && [ ! -f "$bindir/omarchy-universal-clipboard.py" ]; then
  self=$(readlink -f -- "$0" 2>/dev/null) || self=$0
  bindir=$(CDPATH= cd -- "$(dirname -- "$self")" && pwd)
fi
rs="$bindir/omarchy-universal-clipboard-rs"
py="$bindir/omarchy-universal-clipboard.py"

if [ "${CLIPBOARD_SHIM_IMPL:-}" = python ] || [ ! -x "$rs" ]; then
  exec "$py" "$@"
fi
exec "$rs" "$@"
