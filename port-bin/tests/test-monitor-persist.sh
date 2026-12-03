#!/bin/bash
# Contract test for the niri persistence shim behind Omarchy's Display panel.
# A fake HOME and a fake niri keep the live config and the real outputs out of
# reach. The write path is exercised against a temp monitor.kdl; the rollback
# case feeds a mismatching `niri msg --json outputs` state.

set -u

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(dirname "$HERE")
REPO=$(dirname "$ROOT")

checks=0
failures=0
check() { # name got want
  checks=$((checks + 1))
  if [[ "$2" == "$3" ]]; then
    printf '  %-56s ok\n' "$1"
  else
    printf '  %-56s FAIL (got %s, want %s)\n' "$1" "$2" "$3"
    failures=$((failures + 1))
  fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
stub="$tmp/bin"
config="$tmp/config"
state="$tmp/state"
mirror="$tmp/repo"
mkdir -p "$stub" "$config/niri" "$state" "$mirror/home/.config/niri"
cp "$REPO/home/.config/niri/monitor.kdl" "$config/niri/monitor.kdl"
cp "$REPO/home/.config/niri/monitor.kdl" "$mirror/home/.config/niri/monitor.kdl"

cat >"$stub/niri" <<'SH'
#!/bin/bash
if [[ $1 == validate ]]; then
  exit 0
fi
if [[ $1 == msg && $2 == --json && $3 == outputs ]]; then
  printf '%s\n' "${FAKE_NIRI_OUTPUTS:-{}}"
  exit 0
fi
if [[ $1 == msg && $2 == action && $3 == load-config-file ]]; then
  exit 0
fi
exit 0
SH
chmod +x "$stub/niri"

export PATH="$stub:$ROOT:$PATH"
export XDG_CONFIG_HOME="$config"
export XDG_STATE_HOME="$state"
export OMARCHY_NIRI_REPO="$mirror"
export OMARCHY_NIRI_PERSIST_SKIP_VERIFY=1

kdl="$config/niri/monitor.kdl"
mirror_kdl="$mirror/home/.config/niri/monitor.kdl"
shim="$ROOT/omarchy-hyprland-monitor-persist"

block() { # output
  sed -n "/^output \"$1\" {/,/^}/p" "$kdl"
}

fake_output() { # name width height scale x y transform
  printf '{"%s":{"logical":{"x":%s,"y":%s,"width":0,"height":0,"scale":%s,"transform":"%s"},"current_mode":0,"modes":[{"width":%s,"height":%s,"refresh_rate":60000}]}}\n' \
    "$1" "$5" "$6" "$4" "$7" "$2" "$3"
}

echo "== 3200x2000 keeps the custom modeline and updates the rest"
FAKE_NIRI_OUTPUTS=$(fake_output eDP-1 3200 2000 2.0 960 -200 90) \
  "$shim" eDP-1 2.0 '3200x2000@59.97' '960x-200' 1 >/dev/null 2>&1
out=$(block eDP-1)
check "modeline stays" "$(grep -c '^    modeline ' <<<"$out")" 1
check "no mode line" "$(grep -c '^    mode ' <<<"$out")" 0
check "scale updated" "$(grep -c '^    scale 2.0$' <<<"$out")" 1
check "position keeps the sign" "$(grep -c '^    position x=960 y=-200$' <<<"$out")" 1
check "transform is quoted" "$(grep -c '^    transform "90"$' <<<"$out")" 1
check "mirror follows" "$(cmp -s "$kdl" "$mirror_kdl"; echo $?)" 0
check "backup exists" "$(find "$state/backups/.config/niri" -name 'monitor.kdl.bak-*' | wc -l)" 1

echo "== 3840x2400 is native: no modeline, no mode line"
FAKE_NIRI_OUTPUTS=$(fake_output eDP-1 3840 2400 2.0 0 0 normal) \
  "$shim" eDP-1 2.0 '3840x2400@60.00' '0x0' 0 >/dev/null 2>&1
out=$(block eDP-1)
check "modeline removed" "$(grep -c '^    modeline ' <<<"$out")" 0
check "mode line removed" "$(grep -c '^    mode ' <<<"$out")" 0
check "scale updated" "$(grep -c '^    scale 2.0$' <<<"$out")" 1
check "transform normal" "$(grep -c '^    transform "normal"$' <<<"$out")" 1

echo "== external/unknown output gets a mode line and a new block"
FAKE_NIRI_OUTPUTS=$(fake_output DP-1 1920 1080 1.0 0 0 normal) \
  "$shim" DP-1 1.0 '1920x1080@60.00' '0x0' 0 >/dev/null 2>&1
out=$(block DP-1)
check "new block exists" "$([[ -n $out ]] && echo yes || echo no)" yes
check "mode line written" "$(grep -c '^    mode "1920x1080@60.00"$' <<<"$out")" 1
check "no modeline" "$(grep -c '^    modeline ' <<<"$out")" 0
check "scale written" "$(grep -c '^    scale 1.0$' <<<"$out")" 1

echo "== scale-only keeps the resolution block and updates scale"
FAKE_NIRI_OUTPUTS=$(fake_output eDP-1 3200 2000 2.0 960 -200 90) \
  "$shim" eDP-1 2.0 '3200x2000@59.97' '960x-200' 1 >/dev/null 2>&1
FAKE_NIRI_OUTPUTS=$(fake_output eDP-1 3200 2000 2.1 960 -200 90) \
  "$shim" eDP-1 2.1 '' '' '' >/dev/null 2>&1
out=$(block eDP-1)
check "modeline preserved" "$(grep -c '^    modeline ' <<<"$out")" 1
check "scale updated" "$(grep -c '^    scale 2.1$' <<<"$out")" 1
check "position preserved" "$(grep -c '^    position x=960 y=-200$' <<<"$out")" 1
check "transform preserved" "$(grep -c '^    transform "90"$' <<<"$out")" 1

echo "== invalid input is refused without a write"
before=$(md5sum "$kdl" | cut -d' ' -f1)
"$shim" eDP-1 2.0 '' '' 9 >/dev/null 2>&1
check "bad transform exits non-zero" "$?" 1
check "file unchanged" "$(md5sum "$kdl" | cut -d' ' -f1)" "$before"

echo "== a mismatching live state rolls back the write"
before=$(md5sum "$kdl" | cut -d' ' -f1)
mirror_before=$(md5sum "$mirror_kdl" | cut -d' ' -f1)
unset OMARCHY_NIRI_PERSIST_SKIP_VERIFY
FAKE_NIRI_OUTPUTS=$(fake_output eDP-1 3200 2000 2.0 960 -200 normal) \
  "$shim" eDP-1 2.0 '' '' 1 >/dev/null 2>&1
check "rollback exits non-zero" "$?" 1
check "live config restored" "$(md5sum "$kdl" | cut -d' ' -f1)" "$before"
check "mirror restored" "$(md5sum "$mirror_kdl" | cut -d' ' -f1)" "$mirror_before"

echo
echo "checks=$checks failures=$failures"
((failures == 0))
