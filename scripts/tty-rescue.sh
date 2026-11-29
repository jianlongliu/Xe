#!/bin/sh
# tty-rescue.sh - ASCII-only recovery script for a broken desktop.
#
# Usage (from a TTY):
#   sh tty-rescue.sh status
#   sh tty-rescue.sh shims     # put the Python shims back in ~/bin
#   sh tty-rescue.sh qml       # revert the KeyboardPanel change + niri.patch
#   sh tty-rescue.sh restart   # kill quickshell; the supervisor relaunches it
#   sh tty-rescue.sh all       # shims + qml + restart
#
# ASCII only on purpose: a TTY may not render or accept Chinese.
set -u

HOME_DIR=${HOME:-$(getent passwd "$(id -u)" | cut -d: -f6)}
REPO=${REPO:-$HOME_DIR/Projects/onarchi}
BIN=$HOME_DIR/bin
OMARCHY=$HOME_DIR/.local/share/omarchy
OVERLAY=$HOME_DIR/.config/omarchy/niri-port
BACKUP=$HOME_DIR/.local/state/backups
QML_DIR=$BACKUP/.local/share/omarchy/shell/Ui
PATCH_DIR=$BACKUP/.config/omarchy/niri-port

say() { printf '%s\n' "$*"; }
die() { printf 'tty-rescue: %s\n' "$*" >&2; exit 1; }
latest() {
  _dir=$1
  _pattern=$2
  ls -1 "$_dir"/$_pattern 2>/dev/null | sort | tail -n 1
}

restore_shims() {
  [ -d "$REPO/port-bin" ] || die "repo not found: $REPO"
  mkdir -p "$BIN"
  for name in hyprctl hyprpicker omarchy-sendkeys omarchy-universal-clipboard \
              omarchy-niri-apply-theme materal-update; do
    if [ -f "$REPO/port-bin/$name" ]; then
      install -m 0755 "$REPO/port-bin/$name" "$BIN/$name"
      say "restored python shim: $name"
    else
      say "missing in repo: $name"
    fi
  done
}

restore_qml() {
  qml=$(latest "$QML_DIR" "KeyboardPanel.qml.bak-*")
  patch=$(latest "$PATCH_DIR" "niri.patch.bak-*")
  [ -n "$qml" ] || die "no KeyboardPanel backup under $QML_DIR"
  [ -n "$patch" ] || die "no niri.patch backup under $PATCH_DIR"
  [ -d "$OMARCHY/shell/Ui" ] || die "omarchy tree not found: $OMARCHY"
  install -m 0644 "$qml" "$OMARCHY/shell/Ui/KeyboardPanel.qml"
  say "restored: $OMARCHY/shell/Ui/KeyboardPanel.qml"
  say "  from $qml"
  mkdir -p "$OVERLAY"
  install -m 0644 "$patch" "$OVERLAY/niri.patch"
  say "restored: $OVERLAY/niri.patch"
  if [ -d "$REPO/niri-port" ]; then
    install -m 0644 "$patch" "$REPO/niri-port/niri.patch"
    say "restored: $REPO/niri-port/niri.patch"
  fi
  say "  from $patch"
  say "note: this reverts the KeyboardPanel fix in the worktree;"
  say "      the fixed version is still in git history."
}

restart_shell() {
  if pgrep -x quickshell >/dev/null 2>&1; then
    pkill -x quickshell
    say "killed quickshell; the supervisor should relaunch it"
  else
    say "quickshell is not running"
  fi
}

status() {
  say "== shims =="
  for name in hyprctl hyprpicker omarchy-sendkeys omarchy-universal-clipboard \
              omarchy-niri-apply-theme materal-update; do
    if [ -x "$BIN/$name" ]; then
      first=$(head -n 1 "$BIN/$name" 2>/dev/null | cut -c1-60)
      printf '%-32s %s\n' "$name" "$first"
    else
      printf '%-32s missing\n' "$name"
    fi
  done
  say "== KeyboardPanel focus line =="
  grep -n "WlrLayershell.keyboardFocus" "$OMARCHY/shell/Ui/KeyboardPanel.qml" 2>/dev/null | head -n 3
  say "== niri.patch =="
  md5sum "$OVERLAY/niri.patch" "$REPO/niri-port/niri.patch" 2>/dev/null
  say "== /dev/uinput =="
  ls -l /dev/uinput 2>/dev/null || say "missing"
}

case "${1:-}" in
  status)  status ;;
  shims)   restore_shims ;;
  qml)     restore_qml ;;
  restart) restart_shell ;;
  all)     restore_shims; restore_qml; restart_shell ;;
  *) say "usage: sh $0 [status|shims|qml|restart|all]"; exit 2 ;;
esac
