#!/bin/bash
# Differential test: run the Python original and the Rust port against the same
# temp HOME and compare stdout, exit status, the rewritten config, and the
# backup. The Python shim is the oracle; no real niri config is touched.
#
#   ./tests/test-apply-theme-shim.sh
#
# checks=N failures=M, exit 1 on any failure.

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
PY=$(dirname "$HERE")/omarchy-niri-apply-theme
RS=$(dirname "$HERE")/apply-theme-rs/target/release/apply-theme-rs
[[ -f $PY ]] || { echo "no python shim at $PY"; exit 1; }
[[ -x $RS ]] || { echo "no rust shim at $RS (build port-bin/apply-theme-rs)"; exit 1; }

checks=0
failures=0
check() { # name got want
  checks=$((checks + 1))
  if [[ "$2" == "$3" ]]; then
    printf '  %-52s ok\n' "$1"
  else
    printf '  %-52s FAIL (got %q, want %q)\n' "$1" "$2" "$3"
    failures=$((failures + 1))
  fi
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
stub="$work/bin"
mkdir -p "$stub"
cat >"$stub/niri" <<'SH'
#!/bin/bash
printf '%s\n' "$*" >>"$NIRI_LOG"
SH
chmod +x "$stub/niri"
export NIRI_LOG="$work/niri.log"
home="$work/home"

theme_lua3() {
  mkdir -p "$home/.local/state/omarchy/current/theme"
  cat >"$home/.local/state/omarchy/current/theme/hyprland.lua" <<'EOF'
local active_border_color = { colors = { "rgba(ffb878ff)", "rgba(c3cb98ff)", "rgba(6b3b03ff)" }, angle = 45 }
local inactive_border_color = "rgba(00000000)"
EOF
}
theme_shell3() {
  cat >"$home/.local/state/omarchy/current/theme/shell.toml" <<'EOF'
[hyprland]
active-border-foreground = "rgba(ffb878ff) rgba(c3cb98ff) rgba(6b3b03ff) 45deg"
EOF
}
theme_lua2() {
  mkdir -p "$home/.local/state/omarchy/current/theme"
  cat >"$home/.local/state/omarchy/current/theme/hyprland.lua" <<'EOF'
local active_border_color = { colors = { "rgba(ffb878ff)", "rgba(6b3b03ff)" }, angle = 30 }
local inactive_border_color = "rgba(00000000)"
EOF
}
theme_shell2() {
  cat >"$home/.local/state/omarchy/current/theme/shell.toml" <<'EOF'
[hyprland]
active-border-foreground = "rgba(ffb878ff) rgba(6b3b03ff) 30deg"
EOF
}
theme_flat() {
  mkdir -p "$home/.local/state/omarchy/current/theme"
  cat >"$home/.local/state/omarchy/current/theme/hyprland.lua" <<'EOF'
local active_border_color = "rgba(aabbccff)"
local inactive_border_color = "rgba(00000000)"
EOF
}
config_ring() {
  mkdir -p "$home/.config/niri"
  cat >"$home/.config/niri/config.kdl" <<'EOF'
layout {
    focus-ring {
        // comment
        width 2
        active-gradient from="#ffb878ff" to="#c3cb98ff" angle=135
    }

    border {
        width 2
        inactive-color "#00000000"
    }
}
EOF
}
config_include() {
  mkdir -p "$home/.config/niri"
  printf 'include "layout.kdl"\n' >"$home/.config/niri/config.kdl"
  cat >"$home/.config/niri/layout.kdl" <<'EOF'
layout {
    focus-ring {
        // comment
        width 2
    }
    border {
        width 2
    }
}
EOF
}
config_no_ring() {
  mkdir -p "$home/.config/niri"
  printf 'layout {\n    gaps 8\n}\n' >"$home/.config/niri/config.kdl"
}

setup_theme3() { theme_lua3; theme_shell3; config_ring; }
setup_theme2() { theme_lua2; theme_shell2; config_ring; }
setup_flat() { theme_flat; config_ring; }
setup_include() { theme_lua3; theme_shell3; config_include; }
setup_no_theme() { config_ring; }
setup_no_ring() { theme_lua3; theme_shell3; config_no_ring; }

reset() {
  rm -rf "$home"
  mkdir -p "$home"
  : >"$NIRI_LOG"
}

run_impl() { # impl args...
  local impl=$1; shift
  local bin=$PY
  [[ $impl == rust ]] && bin=$RS
  ( HOME="$home" PATH="$stub:$PATH" "$bin" "$@" >"$work/$impl.out" 2>&1; echo $? >"$work/$impl.rc" )
  rm -rf "$work/$impl.home"
  cp -a "$home" "$work/$impl.home"
  cp -a "$NIRI_LOG" "$work/$impl.niri"
}

run_case() { # name setup [args...]
  local name=$1 setup=$2; shift 2
  local impl
  for impl in python rust; do
    reset
    "$setup"
    : >"$NIRI_LOG"
    run_impl "$impl" "$@"
  done
  check "$name: stdout" "$(<"$work/python.out")" "$(<"$work/rust.out")"
  check "$name: exit status" "$(<"$work/python.rc")" "$(<"$work/rust.rc")"
  if diff -r "$work/python.home" "$work/rust.home" >"$work/home.diff" 2>&1; then
    check "$name: home tree" same same
  else
    check "$name: home tree" "$(head -5 "$work/home.diff")" same
  fi
  check "$name: niri calls" "$(<"$work/python.niri")" "$(<"$work/rust.niri")"
}

run_case "three-stop gradient" setup_theme3
run_case "two-stop gradient" setup_theme2
run_case "flat theme falls back to solid" setup_flat
run_case "include: ring lives in layout.kdl" setup_include
run_case "no theme colours" setup_no_theme
run_case "no focus-ring block" setup_no_ring
run_case "--single-band" setup_theme3 --single-band
run_case "--reload forwards to niri" setup_theme3 --reload

# Idempotence: the second run must report "already up to date" and leave the
# config untouched in both implementations.
for impl in python rust; do
  reset
  setup_theme3
  run_impl "$impl"
  run_impl "$impl"
done
check "second run reports up to date" "$(<"$work/python.out")" "$(<"$work/rust.out")"
check "second run leaves the same bytes" \
  "$(sha256sum "$work/python.home"/.config/niri/config.kdl | cut -d' ' -f1)" \
  "$(sha256sum "$work/rust.home"/.config/niri/config.kdl | cut -d' ' -f1)"

echo
echo "checks=$checks failures=$failures"
[[ $failures -eq 0 ]] || exit 1
