#!/bin/sh
# materal-update dispatcher: prefer the safe-Rust implementation, fall back to
# Python only when the binary is missing or not executable.
#
# No crash fallback on purpose: a crash after `omarchy theme set` started could
# otherwise apply the theme twice.
set -u

bindir="$HOME/bin"
if [ ! -x "$bindir/materal-update-rs" ] && [ ! -f "$bindir/materal-update.py" ]; then
  self=$(readlink -f -- "$0" 2>/dev/null) || self=$0
  bindir=$(CDPATH= cd -- "$(dirname -- "$self")" && pwd)
fi
rs="$bindir/materal-update-rs"
py="$bindir/materal-update.py"

if [ "${MATERAL_IMPL:-}" = python ] || [ ! -x "$rs" ]; then
  exec "$py" "$@"
fi
exec "$rs" "$@"
