#!/bin/bash
# Differential test for materal-update. `matugen` and `omarchy` are fakes, so
# no wallpaper is recoloured and no theme is applied for real. The Python
# original is the oracle: stdout, exit status, the whole HOME tree (colors.toml,
# state.json, guard), and the omarchy call log must match byte-for-byte.
#
#   ./tests/test-materal-update-shim.sh
#
# checks=N failures=M, exit 1 on any failure.

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
PY=$(dirname "$HERE")/materal-update
RS=$(dirname "$HERE")/materal-update-rs/target/release/materal-update-rs
[[ -f $PY ]] || { echo "no python shim at $PY"; exit 1; }
[[ -x $RS ]] || { echo "no rust shim at $RS (build port-bin/materal-update-rs)"; exit 1; }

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
home="$work/home"

cat >"$stub/matugen" <<'SH'
#!/bin/bash
if [[ -n ${MATUGEN_FAIL:-} ]]; then
  echo "matugen boom" >&2
  exit 1
fi
cat "$PALETTE_JSON"
SH
cat >"$stub/omarchy" <<'SH'
#!/bin/bash
printf '%s\n' "$*" >>"$OMARCHY_LOG"
slug=$3
mkdir -p "$CURRENT_DIR/theme"
cp "$OMARCHY_THEMES/$slug/colors.toml" "$CURRENT_DIR/theme/colors.toml"
exit "${OMARCHY_RC:-0}"
SH
chmod +x "$stub"/*

cat >"$work/palette.json" <<'JSON'
{"colors":{
 "primary":{"dark":"#ff8800"},
 "primary_container":{"dark":"#cc5500"},
 "on_surface_variant":{"dark":"#aaaaaa"},
 "outline":{"dark":"#888888"},
 "tertiary":{"dark":"#00aaff"},
 "surface":{"dark":"#101010"},
 "surface_container_lowest":{"dark":"#0a0a0a"},
 "surface_container_high":{"dark":"#202020"},
 "on_surface":{"dark":"#eeeeee"}
}}
JSON

setup_demo() {
  rm -rf "$home"
  mkdir -p "$home/.config/omarchy/themes/demo"
  cat >"$home/.config/omarchy/themes/demo/matugen.toml" <<'EOF'
scheme = "vibrant"
mode = "dark"
EOF
  printf 'old\n' >"$home/.config/omarchy/themes/demo/colors.toml"
  mkdir -p "$home/.local/state/omarchy/current"
  printf 'demo\n' >"$home/.local/state/omarchy/current/theme.name"
  printf 'wallpaper\n' >"$home/wall.jpg"
  ln -sfn "$home/wall.jpg" "$home/.local/state/omarchy/current/background"
  mkdir -p "$home/omarchy/themes/catppuccin"
  cat >"$home/omarchy/themes/catppuccin/colors.toml" <<'EOF'
red = "#ff0000"
yellow = "#ffff00"
orange = "#ff8800"
green = "#00ff00"
cyan = "#00ffff"
blue = "#0000ff"
magenta = "#ff00ff"
brown = "#884400"
bright_red = "#ff8888"
bright_yellow = "#ffff88"
bright_green = "#88ff88"
bright_cyan = "#88ffff"
bright_blue = "#8888ff"
bright_magenta = "#ff88ff"
EOF
}

setup_active_no_matal() {
  setup_demo
  rm -f "$home/.config/omarchy/themes/demo/matugen.toml"
}

run_impl() { # impl args...
  local impl=$1; shift
  local bin=$PY
  [[ $impl == rust ]] && bin=$RS
  : >"$work/omarchy.log"
  ( HOME="$home" XDG_STATE_HOME="$home/.local/state" OMARCHY_PATH="$home/omarchy" \
    OMARCHY_THEMES="$home/.config/omarchy/themes" \
    CURRENT_DIR="$home/.local/state/omarchy/current" \
    PALETTE_JSON="$work/palette.json" OMARCHY_LOG="$work/omarchy.log" \
    MATUGEN_FAIL="${MATUGEN_FAIL:-}" PATH="$stub:$PATH" \
    "$bin" "$@" >"$work/$impl.out" 2>&1; echo $? >"$work/$impl.rc" )
  rm -rf "$work/$impl.home"
  cp -a "$home" "$work/$impl.home"
  cp "$work/omarchy.log" "$work/$impl.omarchy"
}

run_case() { # name setup [args...]
  local name=$1 setup=$2; shift 2
  local impl
  for impl in python rust; do
    "$setup"
    run_impl "$impl" "$@"
  done
  check "$name: stdout" "$(<"$work/python.out")" "$(<"$work/rust.out")"
  check "$name: exit status" "$(<"$work/python.rc")" "$(<"$work/rust.rc")"
  if diff -r "$work/python.home" "$work/rust.home" >"$work/home.diff" 2>&1; then
    check "$name: home tree" same same
  else
    check "$name: home tree" "$(head -6 "$work/home.diff")" same
  fi
  check "$name: omarchy calls" "$(<"$work/python.omarchy")" "$(<"$work/rust.omarchy")"
}

run_case "print only" setup_demo --print
run_case "no apply" setup_demo --no-apply
run_case "full apply" setup_demo
run_case "explicit unknown slug" setup_demo missing
run_case "active theme is not matugen" setup_active_no_matal
run_case "unknown option" setup_demo --bogus
run_case "two slugs" setup_demo a b
MATUGEN_FAIL=1 run_case "matugen failure" setup_demo --no-apply
unset MATUGEN_FAIL

# Cached state: the first --no-apply records it, the second run must report
# "already matches" and call neither matugen nor omarchy.
for impl in python rust; do
  setup_demo
  run_impl "$impl" --no-apply
  run_impl "$impl"
done
check "cache hit: stdout" "$(<"$work/python.out")" "$(<"$work/rust.out")"
check "cache hit: exit status" "$(<"$work/python.rc")" "$(<"$work/rust.rc")"
check "cache hit: no matugen or omarchy call" "$(<"$work/python.omarchy")" "$(<"$work/rust.omarchy")"

# --force must ignore the cached state and re-derive.
for impl in python rust; do
  setup_demo
  run_impl "$impl" --no-apply
  run_impl "$impl" --force --no-apply
done
check "--force: stdout" "$(<"$work/python.out")" "$(<"$work/rust.out")"
check "--force: exit status" "$(<"$work/python.rc")" "$(<"$work/rust.rc")"
check "--force: home tree" \
  "$(diff -rq "$work/python.home" "$work/rust.home" | head -3)" ""

echo
echo "checks=$checks failures=$failures"
[[ $failures -eq 0 ]] || exit 1
