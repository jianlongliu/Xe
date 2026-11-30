#!/usr/bin/env bash
# install-rollback.sh — snapshot the user-level files `install.sh` writes, and
# restore them from a TTY when the desktop is wedged.
#
# Usage:
#   ./scripts/install-rollback.sh snapshot
#   ./install.sh --hyprctl=rust
#   # if the shell/desktop is broken, from a TTY:
#   bash ~/Projects/onarchi/scripts/install-rollback.sh restore
#
# Scope: ~/bin entries install.sh owns, shell.json, the jianlongliu.* plugins,
# the two hooks dirs, the two systemd units + their wants links, and the
# generated niri snippet. It does NOT revert the omarchy overlay patch: the
# repatch is idempotent and this machine already has it applied.
#
# No GUI, jq, hyprctl or quickshell is used, so it works on a bare TTY.
set -euo pipefail

REPO_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
HOME_DIR=${HOME:-$(getent passwd "$(id -u)" | cut -d: -f6)}
BACKUP_ROOT="$HOME_DIR/.local/state/backups"
LATEST="$BACKUP_ROOT/install-latest"

log() { printf '==> %s\n' "$*"; }
die() { printf 'install-rollback: %s\n' "$*" >&2; exit 1; }

build_universe() {
  UNIVERSE=()
  local f p
  for f in "$REPO_DIR"/port-bin/*; do
    [[ -f $f ]] && UNIVERSE+=("bin/$(basename "$f")")
  done
  # Rust-mode extras (absent before an install without --hyprctl=rust).
  UNIVERSE+=(bin/hyprctl.py bin/hyprctl-rs)
  for p in "$REPO_DIR"/home/.config/omarchy/plugins/jianlongliu.*; do
    [[ -d $p ]] && UNIVERSE+=(".config/omarchy/plugins/$(basename "$p")")
  done
  UNIVERSE+=(
    .config/omarchy/shell.json
    .config/omarchy/hooks/post-update.d
    .config/omarchy/hooks/theme-set.d
    .config/systemd/user/omarchy-picker-warmup.service
    .config/systemd/user/omarchy-clamshell-watch.service
    .config/systemd/user/graphical-session.target.wants/omarchy-picker-warmup.service
    .config/systemd/user/graphical-session.target.wants/omarchy-clamshell-watch.service
    .config/niri/omarchy.kdl
  )
}

snapshot() {
  build_universe
  local ts snap rel
  ts=$(date +%Y%m%d-%H%M%S)
  snap="$BACKUP_ROOT/install-$ts"
  mkdir -p "$snap/root"
  : >"$snap/manifest"
  for rel in "${UNIVERSE[@]}"; do
    if [[ -e "$HOME_DIR/$rel" || -L "$HOME_DIR/$rel" ]]; then
      mkdir -p "$snap/root/$(dirname "$rel")"
      cp -a "$HOME_DIR/$rel" "$snap/root/$rel"
      printf 'present %s\n' "$rel" >>"$snap/manifest"
    else
      printf 'absent %s\n' "$rel" >>"$snap/manifest"
    fi
  done
  ln -sfn "$snap" "$LATEST"
  log "snapshot: $snap"
  log "restore from a TTY: bash $REPO_DIR/scripts/install-rollback.sh restore"
}

# Last resort when no snapshot exists: put the Python shim back and remove the
# Rust artifacts. This is the path that matters if the install crashed early.
emergency_python() {
  [[ -f "$REPO_DIR/port-bin/hyprctl" ]] || die "no port-bin/hyprctl in $REPO_DIR"
  mkdir -p "$HOME_DIR/bin"
  install -m 0755 "$REPO_DIR/port-bin/hyprctl" "$HOME_DIR/bin/hyprctl"
  rm -f "$HOME_DIR/bin/hyprctl-rs" "$HOME_DIR/bin/hyprctl.py"
  log "no snapshot; restored the Python shim only"
}

restore() {
  local snap=${1:-}
  if [[ -z $snap ]]; then
    if [[ ! -e $LATEST ]]; then
      emergency_python
      return
    fi
    snap=$(readlink -f "$LATEST")
  fi
  [[ -f "$snap/manifest" ]] || die "no manifest in $snap"

  local state rel
  while read -r state rel; do
    case "$state" in
      present)
        mkdir -p "$HOME_DIR/$(dirname "$rel")"
        rm -rf "$HOME_DIR/$rel"
        cp -a "$snap/root/$rel" "$HOME_DIR/$rel"
        ;;
      absent)
        rm -rf "$HOME_DIR/$rel"
        ;;
      *)
        die "bad manifest line: $state $rel"
        ;;
    esac
  done <"$snap/manifest"

  if command -v systemctl >/dev/null 2>&1 && [[ -z ${INSTALL_ROLLBACK_NO_SYSTEMD:-} ]]; then
    systemctl --user daemon-reload >/dev/null 2>&1 || true
  fi

  log "restored from $snap"
  cat <<'MSG'
If the shell is still wedged, from this TTY:
  pkill -x quickshell        # the supervisor relaunches it with the restored shim
or log out and back in.
MSG
}

case "${1:-}" in
  snapshot) snapshot ;;
  restore)  shift; restore "${1:-}" ;;
  *) printf 'usage: %s snapshot | restore [snapshot-dir]\n' "$0" >&2; exit 2 ;;
esac
