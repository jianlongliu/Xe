#!/bin/bash
# Contract test for the omarchy-sendkeys shim. Uses UIKEY_DRY_RUN=1 so nothing
# opens /dev/uinput or injects keys; what is under test is the chord parser and
# the down/up ordering the original Python shim documents.
#
#   ./tests/test-sendkeys-shim.sh
#
# checks=N failures=M, exit 1 on any failure.

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
SHIM=${SHIM:-$(dirname "$HERE")/sendkeys-rs/target/release/sendkeys-rs}
[[ -f $SHIM ]] || { echo "no shim at $SHIM (build port-bin/sendkeys-rs)"; exit 1; }
if head -1 "$SHIM" | grep -q python; then
  echo "refusing to run the Python shim: it has no UIKEY_DRY_RUN and would inject keys"
  exit 1
fi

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

run() { UIKEY_DRY_RUN=1 "$SHIM" "$@" 2>/dev/null; }

echo "== chords become ordered keycodes"
check "ctrl+Insert" "$(run ctrl+Insert)" "down=29,110 up="
check "case is ignored" "$(run CTRL+insert)" "down=29,110 up="
check "a bare key" "$(run a)" "down=30 up="
check "'-' prefix means release only" "$(run -super+ctrl+c)" "down=29,46 up=125"
check "multiple chords, each on its own line" \
  "$(run ctrl+c shift+Insert)" "down=29,46 up=
down=42,110 up="

echo
echo "== errors"
run nope >/dev/null 2>&1
check "an unknown key exits 2" "$?" 2
run >/dev/null 2>&1
check "no arguments exits 2" "$?" 2
run --hold 0.01 ctrl+Insert >/dev/null 2>&1
check "--hold is accepted" "$?" 0
run --hold >/dev/null 2>&1
check "--hold without a number exits 2" "$?" 2

echo
echo "checks=$checks failures=$failures"
[[ $failures -eq 0 ]] || exit 1
