#!/bin/bash
# Contract test for the hyprctl dispatcher installed by
# `install.sh --hyprctl=rust`. The Rust and Python shims are fakes, so this
# only exercises the fallback policy: read-only verbs may be retried, actions
# must never be (a crash mid-dispatch could otherwise apply it twice).
#
#   ./tests/test-hyprctl-wrapper.sh
#
# checks=N failures=M, exit 1 on any failure.

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
WRAPPER=$(dirname "$HERE")/hyprctl-rs/wrapper.sh
[[ -f $WRAPPER ]] || { echo "no wrapper at $WRAPPER"; exit 1; }

checks=0
failures=0
check() { # name got want
  checks=$((checks + 1))
  if [[ "$2" == "$3" ]]; then
    printf '  %-46s ok\n' "$1"
  else
    printf '  %-46s FAIL (got %s, want %s)\n' "$1" "$2" "$3"
    failures=$((failures + 1))
  fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin"
install -m 0755 "$WRAPPER" "$tmp/bin/hyprctl"
cat >"$tmp/bin/hyprctl.py" <<'SH'
#!/bin/sh
echo "python:$*"
exit "${PY_RC:-0}"
SH
cat >"$tmp/bin/hyprctl-rs" <<'SH'
#!/bin/sh
echo "rust:$*"
exit "${RS_RC:-0}"
SH
chmod +x "$tmp/bin/hyprctl.py" "$tmp/bin/hyprctl-rs"

run() { HOME=$tmp "$tmp/bin/hyprctl" "$@" 2>/dev/null; }

echo "== normal dispatch"
check "query reaches the rust shim" "$(run monitors -j)" "rust:monitors -j"
check "global flags are skipped when finding the verb" \
  "$(RS_RC=139 run -j monitors)" "python:-j monitors"

echo "== read-only verbs fall back on a crash"
check "query crash falls back to python" \
  "$(RS_RC=139 run clients -j)" "python:clients -j"
check "read-only batch falls back too" \
  "$(RS_RC=139 run --batch 'getoption general:gaps_out')" \
  "python:--batch getoption general:gaps_out"

echo "== actions are never retried"
out=$(RS_RC=139 run dispatch workspace 1)
check "action crash keeps the rust exit code" "$?" 139
check "action crash produces no python output" \
  "$(printf '%s' "$out" | grep -c '^python:')" 0
out=$(RS_RC=139 run --batch 'getoption x ; dispatch workspace 1')
check "a batch carrying an action is not retried" "$?" 139
check "that batch produces no python output" \
  "$(printf '%s' "$out" | grep -c '^python:')" 0

echo "== non-crash failures are not masked"
RS_RC=7 run monitors >/dev/null
check "ordinary niri failure passes through" "$?" 7

echo "== explicit switches"
check "HYPRCTL_IMPL=python skips the rust shim" \
  "$(HYPRCTL_IMPL=python run monitors)" "python:monitors"
rm -f "$tmp/bin/hyprctl-rs"
check "a missing rust binary uses python" "$(run monitors)" "python:monitors"

echo
echo "checks=$checks failures=$failures"
[[ $failures -eq 0 ]] || exit 1
