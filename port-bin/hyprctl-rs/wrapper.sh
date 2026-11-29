#!/bin/sh
# hyprctl dispatcher installed by `install.sh --hyprctl=rust`.
#
# Prefers the experimental Rust shim and falls back to the Python one when the
# Rust binary cannot run. Read-only queries are buffered: a crash after writing
# half a JSON reply must not be concatenated with the Python reply. Actions are
# never retried (a crash mid-dispatch could apply it twice).
set -u

# Prefer the installed pair next to this file. Fall back to the script's own
# directory so a copy can be exercised from the repo.
bindir="$HOME/bin"
if [ ! -x "$bindir/hyprctl-rs" ] && [ ! -f "$bindir/hyprctl.py" ]; then
  self=$(readlink -f -- "$0" 2>/dev/null) || self=$0
  bindir=$(CDPATH= cd -- "$(dirname -- "$self")" && pwd)
fi
rs="$bindir/hyprctl-rs"
py="$bindir/hyprctl.py"

if [ "${HYPRCTL_IMPL:-}" = python ] || [ ! -x "$rs" ]; then
  exec "$py" "$@"
fi

# Find the verb, skipping global flags (and the --instance argument).
verb=""
skip=0
for arg in "$@"; do
  if [ "$skip" = 1 ]; then
    skip=0
    continue
  fi
  case "$arg" in
    --instance) skip=1; continue ;;
    --batch) verb=--batch; break ;;
    -*) continue ;;
  esac
  verb=$arg
  break
done

readonly=0
case "$verb" in
  monitors|clients|activewindow|activeworkspace|devices|binds|cursorpos|getoption|reload|hyprsunset|--batch)
    readonly=1
    ;;
esac
# A batch that carries an action is an action.
case " $* " in
  *dispatch*|*eval*|*switchxkblayout*) readonly=0 ;;
esac

# Actions: pass through untouched, never retried.
if [ "$readonly" = 0 ]; then
  exec "$rs" "$@"
fi

# Queries: keep the Rust output aside until we know it did not crash.
tmp=$(mktemp) || exec "$py" "$@"
"$rs" "$@" >"$tmp"
rc=$?
case "$rc" in
  126|127|134|137|139)
    rm -f "$tmp"
    printf 'hyprctl: rust shim failed (rc=%s); falling back to the Python shim\n' "$rc" >&2
    exec "$py" "$@"
    ;;
esac
cat "$tmp"
rm -f "$tmp"
exit "$rc"
