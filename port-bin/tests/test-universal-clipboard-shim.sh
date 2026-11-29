#!/bin/bash
# Contract test for the universal-clipboard shim. `niri`, `omarchy-sendkeys`
# and `omarchy-osd` are fakes, so nothing here reads the real focus or injects
# a key. What is under test: focus discovery, terminal detection, chord choice,
# the OSD being terminal-copy-only, and the non-terminal exec path.
#
#   ./tests/test-universal-clipboard-shim.sh
#
# checks=N failures=M, exit 1 on any failure.

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
SHIM=${SHIM:-$(dirname "$HERE")/universal-clipboard-rs/target/release/universal-clipboard-rs}
[[ -f $SHIM ]] || { echo "no shim at $SHIM"; exit 1; }

checks=0
failures=0
check() { # name got want
  checks=$((checks + 1))
  if [[ "$2" == "$3" ]]; then
    printf '  %-52s ok\n' "$1"
  else
    printf '  %-52s FAIL (got %s, want %s)\n' "$1" "$2" "$3"
    failures=$((failures + 1))
  fi
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
stub="$work/bin"
mkdir -p "$stub"

cat >"$stub/niri" <<'SH'
#!/bin/bash
printf '%s\n' "${FAKE_WINDOWS:-[]}"
SH
cat >"$stub/omarchy-sendkeys" <<'SH'
#!/bin/bash
printf '%s\n' "$*" >>"$SEND_LOG"
exit "${SEND_RC:-0}"
SH
cat >"$stub/omarchy-osd" <<'SH'
#!/bin/bash
printf '%s\n' "$*" >>"$OSD_LOG"
SH
chmod +x "$stub"/*

export SEND_LOG="$work/send" OSD_LOG="$work/osd"
run() { PATH="$stub:$PATH" NIRI_SOCKET=/nonexistent "$SHIM" "$@" 2>/dev/null; }

echo "== dry run: terminal vs non-terminal chords"
check "terminal copy uses Insert" \
  "$(run --app-id=com.mitchellh.ghostty copy --dry-run)" \
  "copy: app_id=com.mitchellh.ghostty terminal=True -> ctrl+Insert"
check "browser paste uses ctrl+v" \
  "$(run --app-id=firefox paste --dry-run)" \
  "paste: app_id=firefox terminal=False -> ctrl+v"
check "cut is ctrl+x everywhere" \
  "$(run --app-id=firefox cut --dry-run)" \
  "cut: app_id=firefox terminal=False -> ctrl+x"
check "org.omarchy.* counts as terminal" \
  "$(run --app-id=org.omarchy.float-tui copy --dry-run)" \
  "copy: app_id=org.omarchy.float-tui terminal=True -> ctrl+Insert"
check "TUI.* counts as terminal" \
  "$(run --app-id=TUI.yazi copy --dry-run)" \
  "copy: app_id=TUI.yazi terminal=True -> ctrl+Insert"

echo
echo "== focus discovery falls back to the newest focus timestamp"
export FAKE_WINDOWS='[{"app_id":"firefox","is_focused":false,"focus_timestamp":{"secs":1,"nanos":0}},{"app_id":"com.mitchellh.ghostty","is_focused":false,"focus_timestamp":{"secs":2,"nanos":0}}]'
check "newest focus wins when no toplevel is focused" \
  "$(run copy --dry-run)" "copy: app_id=com.mitchellh.ghostty terminal=True -> ctrl+Insert"
export FAKE_WINDOWS='[{"app_id":"firefox","is_focused":true},{"app_id":"com.mitchellh.ghostty","is_focused":false}]'
check "an explicitly focused window wins" \
  "$(run copy --dry-run)" "copy: app_id=firefox terminal=False -> ctrl+c"
unset FAKE_WINDOWS

echo
echo "== OSD only for a terminal copy"
: >"$SEND_LOG"; : >"$OSD_LOG"
run --app-id=com.mitchellh.ghostty copy >/dev/null
check "terminal copy injects ctrl+Insert" "$(cat "$SEND_LOG")" "ctrl+Insert"
check "and shows the OSD card" \
  "$(grep -c -- '-m Copied -d 1200' "$OSD_LOG")" 1

: >"$SEND_LOG"; : >"$OSD_LOG"
run --app-id=com.mitchellh.ghostty cut >/dev/null
check "terminal cut injects ctrl+x" "$(cat "$SEND_LOG")" "ctrl+x"
check "terminal cut shows no OSD" "$(cat "$OSD_LOG")" ""

: >"$SEND_LOG"; : >"$OSD_LOG"
run --app-id=firefox paste >/dev/null
check "browser paste injects ctrl+v" "$(cat "$SEND_LOG")" "ctrl+v"
check "browser paste shows no OSD" "$(cat "$OSD_LOG")" ""

echo
echo "== errors"
SEND_RC=7 run --app-id=com.mitchellh.ghostty copy >/dev/null
check "a failed injection is returned" "$?" 7
: >"$OSD_LOG"
SEND_RC=7 run --app-id=com.mitchellh.ghostty copy >/dev/null 2>&1
check "a failed injection shows no OSD" "$(cat "$OSD_LOG")" ""
run nope >/dev/null 2>&1
check "an unknown action exits 2" "$?" 2

echo
echo "checks=$checks failures=$failures"
[[ $failures -eq 0 ]] || exit 1
