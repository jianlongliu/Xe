#!/bin/sh
# Two families of machine-authored files are collected in this repo, each authored on the machine
# and copied here verbatim:
#
#   home/.config/**                 <- ~/.config/**            (no substitution: these files carry no home literals)
#   split-lock/ir-light        <- /usr/local/bin/ir-light
#
# Unlike home/.config/niri/*.kdl (which is the placeholder version of ~/.config/niri/*.kdl, compared by
# scripts/kdl-sync.sh after a sed), every pair here has to be byte-identical. Anything in this repo
# that has no machine counterpart is skipped, which is what makes the script usable on a fresh
# checkout.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
CONF=${XDG_CONFIG_HOME:-$HOME/.config}
IR=${IR_LIGHT_PATH:-/usr/local/bin/ir-light}
fail=0

cmp_one() { # <repo file> <machine file> <label>
  if [ ! -f "$2" ]; then
    echo "skip    $3 (no machine copy on this machine)"
    return 0
  fi
  if cmp -s "$1" "$2"; then
    echo "ok      $3"
  else
    echo "DIFF    $3 -- repo copy != machine copy:"
    diff "$2" "$1" | head -8
    fail=1
  fi
}

echo "-- home/.config/ (-> ~/.config/)"
for dst in $(cd "$ROOT/home/.config" && find . -type f ! -name README.md ! -path './niri/*' | sed 's|^\./||' | sort); do
  cmp_one "$ROOT/home/.config/$dst" "$CONF/$dst" "home/.config/$dst"
done

echo "-- split-lock/ir-light (-> /usr/local/bin/ir-light)"
if [ -f "$ROOT/split-lock/ir-light" ]; then
  cmp_one "$ROOT/split-lock/ir-light" "$IR" "split-lock/ir-light"
fi

if [ "$fail" -ne 0 ]; then
  echo "collected files drifted -- copy the machine version over the repo one and commit" >&2
  exit 1
fi

echo "home/.config/ and split-lock/ir-light match this machine"
