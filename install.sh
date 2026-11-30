#!/usr/bin/env bash
# omarchy-on-niri — bootstrap a fresh Arch + niri machine with the port glue.
#
# Non-destructive: only copies the port override scripts into ~/bin, writes the
# Omarchy config layer if absent, installs the update/theme hooks, and applies
# the idempotent overlay patch to the Omarchy install. It does NOT rewrite an
# existing niri config.kdl blindly — the compositor wiring is printed as a
# manual merge step (see niri-config/omarchy.kdl.template).
#
# Usage: ./install.sh [--hyprctl=python|rust] [--rust-shims]
#   Omarchy must already be installed (its installer places it at ~/.local/share/omarchy).
#   --hyprctl=rust (alias: --rust-shims) builds the experimental safe-Rust shims
#   (hyprctl, hyprpicker, sendkeys, universal-clipboard, apply-theme, materal-update) and installs them with
#   Python fallbacks (needs cargo). Re-run without the flag to restore Python.
#   Default: python.

set -euo pipefail

HOME_DIR="${HOME:-$(getent passwd "$(id -u)" | cut -d: -f6)}"
REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OMARCHY_PATH="${OMARCHY_PATH:-$HOME_DIR/.local/share/omarchy}"
BIN_DIR="$HOME_DIR/bin"
NIRI_CONF="$HOME_DIR/.config/niri/config.kdl"

log()  { printf '==> %s\n' "$*"; }
warn() { printf '!!  %s\n' "$*" >&2; }

HYPRCTL_IMPL=python
while [[ $# -gt 0 ]]; do
  case "$1" in
    --hyprctl=python) HYPRCTL_IMPL=python ;;
    --hyprctl=rust|--rust-shims) HYPRCTL_IMPL=rust ;;
    -h|--help)        sed -n '1,17p' "$0"; exit 0 ;;
    *) warn "unknown argument: $1"; warn "usage: $0 [--hyprctl=python|rust] [--rust-shims]"; exit 2 ;;
  esac
  shift
done

if [[ ! -d "$OMARCHY_PATH/shell" ]]; then
  warn "Omarchy install not found at $OMARCHY_PATH/shell."
  warn "Install Omarchy first (its installer creates ~/.local/share/omarchy), then re-run."
  exit 1
fi

if [[ $HYPRCTL_IMPL == rust ]]; then
  if ! command -v cargo >/dev/null 2>&1; then
    warn "--hyprctl=rust needs cargo. Install rust, or omit the flag to keep the Python shim."
    exit 1
  fi
  log "Building the experimental Rust shims (cargo build --release --locked)"
  cargo build --release --locked \
    --manifest-path "$REPO_DIR/port-bin/hyprctl-rs/Cargo.toml"
  cargo build --release --locked \
    --manifest-path "$REPO_DIR/port-bin/hyprpicker-rs/Cargo.toml"
  cargo build --release --locked \
    --manifest-path "$REPO_DIR/port-bin/sendkeys-rs/Cargo.toml"
  cargo build --release --locked \
    --manifest-path "$REPO_DIR/port-bin/universal-clipboard-rs/Cargo.toml"
  cargo build --release --locked \
    --manifest-path "$REPO_DIR/port-bin/apply-theme-rs/Cargo.toml"
  cargo build --release --locked \
    --manifest-path "$REPO_DIR/port-bin/materal-update-rs/Cargo.toml"

  # Gate the switch on the contract suites: a broken build must never replace a
  # working shim. The suites fake niri/loginctl and touch no real session.
  log "Verifying the Rust shims against their contract suites"
  if ! PATH="$OMARCHY_PATH/bin:$PATH" \
       SHIM="$REPO_DIR/port-bin/hyprctl-rs/target/release/hyprctl-rs" \
       bash "$REPO_DIR/port-bin/tests/test-hyprctl-shim.sh"; then
    warn "Contract suite failed; keeping the existing hyprctl and aborting."
    exit 1
  fi
  if ! bash "$REPO_DIR/port-bin/tests/test-hyprctl-wrapper.sh"; then
    warn "Dispatcher fallback test failed; keeping the existing hyprctl and aborting."
    exit 1
  fi
  if ! SHIM="$REPO_DIR/port-bin/hyprpicker-rs/target/release/hyprpicker-rs" \
       bash "$REPO_DIR/port-bin/tests/test-hyprpicker-shim.sh"; then
    warn "hyprpicker contract suite failed; keeping the existing picker and aborting."
    exit 1
  fi
  if ! SHIM="$REPO_DIR/port-bin/sendkeys-rs/target/release/sendkeys-rs" \
       bash "$REPO_DIR/port-bin/tests/test-sendkeys-shim.sh"; then
    warn "sendkeys contract suite failed; keeping the existing injector and aborting."
    exit 1
  fi
  if ! SHIM="$REPO_DIR/port-bin/universal-clipboard-rs/target/release/universal-clipboard-rs" \
       bash "$REPO_DIR/port-bin/tests/test-universal-clipboard-shim.sh"; then
    warn "universal-clipboard contract suite failed; keeping the existing shim and aborting."
    exit 1
  fi
  if ! bash "$REPO_DIR/port-bin/tests/test-apply-theme-shim.sh"; then
    warn "apply-theme differential suite failed; keeping the existing writer and aborting."
    exit 1
  fi
  if ! bash "$REPO_DIR/port-bin/tests/test-materal-update-shim.sh"; then
    warn "materal-update differential suite failed; keeping the existing writer and aborting."
    exit 1
  fi
fi

# ---- 1. port-bin overrides -> ~/bin (PATH-first, survives `omarchy update`) ----
log "Installing port override scripts to $BIN_DIR"
mkdir -p "$BIN_DIR"
for f in "$REPO_DIR"/port-bin/*; do
  [[ -f "$f" ]] || continue
  install -m 0755 "$f" "$BIN_DIR/$(basename "$f")"
done

if [[ $HYPRCTL_IMPL == rust ]]; then
  # Keep both implementations and put a dispatcher at `hyprctl`: if the Rust
  # binary cannot exec or crashes, the wrapper falls back to Python instead of
  # leaving the shell with a dead command.
  install -m 0755 "$BIN_DIR/hyprctl" "$BIN_DIR/hyprctl.py"
  install -m 0755 "$REPO_DIR/port-bin/hyprctl-rs/target/release/hyprctl-rs" \
    "$BIN_DIR/hyprctl-rs"
  install -m 0755 "$REPO_DIR/port-bin/hyprctl-rs/wrapper.sh" "$BIN_DIR/hyprctl"
  install -m 0755 "$BIN_DIR/hyprpicker" "$BIN_DIR/hyprpicker.py"
  install -m 0755 "$REPO_DIR/port-bin/hyprpicker-rs/target/release/hyprpicker-rs" \
    "$BIN_DIR/hyprpicker-rs"
  install -m 0755 "$REPO_DIR/port-bin/hyprpicker-rs/wrapper.sh" "$BIN_DIR/hyprpicker"
  install -m 0755 "$BIN_DIR/omarchy-sendkeys" "$BIN_DIR/omarchy-sendkeys.py"
  install -m 0755 "$REPO_DIR/port-bin/sendkeys-rs/target/release/sendkeys-rs" \
    "$BIN_DIR/omarchy-sendkeys-rs"
  install -m 0755 "$REPO_DIR/port-bin/sendkeys-rs/wrapper.sh" "$BIN_DIR/omarchy-sendkeys"
  install -m 0755 "$BIN_DIR/omarchy-universal-clipboard" \
    "$BIN_DIR/omarchy-universal-clipboard.py"
  install -m 0755 \
    "$REPO_DIR/port-bin/universal-clipboard-rs/target/release/universal-clipboard-rs" \
    "$BIN_DIR/omarchy-universal-clipboard-rs"
  install -m 0755 "$REPO_DIR/port-bin/universal-clipboard-rs/wrapper.sh" \
    "$BIN_DIR/omarchy-universal-clipboard"
  install -m 0755 "$BIN_DIR/omarchy-niri-apply-theme" \
    "$BIN_DIR/omarchy-niri-apply-theme.py"
  install -m 0755 "$REPO_DIR/port-bin/apply-theme-rs/target/release/apply-theme-rs" \
    "$BIN_DIR/omarchy-niri-apply-theme-rs"
  install -m 0755 "$REPO_DIR/port-bin/apply-theme-rs/wrapper.sh" \
    "$BIN_DIR/omarchy-niri-apply-theme"
  install -m 0755 "$BIN_DIR/materal-update" "$BIN_DIR/materal-update.py"
  install -m 0755 "$REPO_DIR/port-bin/materal-update-rs/target/release/materal-update-rs" \
    "$BIN_DIR/materal-update-rs"
  install -m 0755 "$REPO_DIR/port-bin/materal-update-rs/wrapper.sh" "$BIN_DIR/materal-update"
  log "hyprctl: Rust shim with Python fallback (restore Python: re-run without --hyprctl=rust)"
  log "hyprpicker: Rust shim with Python fallback"
  log "omarchy-sendkeys: Rust shim with Python fallback"
  log "omarchy-universal-clipboard: Rust shim with Python fallback"
  log "omarchy-niri-apply-theme: Rust shim with Python fallback"
  log "materal-update: Rust shim with Python fallback"
else
  log "hyprctl: Python shim (default)"
  log "hyprpicker: Python shim (default)"
  log "omarchy-sendkeys: Python shim (default)"
  log "omarchy-universal-clipboard: Python shim (default)"
  log "omarchy-niri-apply-theme: Python shim (default)"
  log "materal-update: Python shim (default)"
fi

# ---- 2. Omarchy config layer 1 (only if absent) ----
# niri-config/shell.json is this port's template: the floating, frosted bar with
# the capsule workspace dots, so a fresh install looks like the screenshots
# instead of upstream's opaque edge-to-edge strip.
log "Writing Omarchy config layer (~/.config/omarchy/shell.json) if absent"
mkdir -p "$HOME_DIR/.config/omarchy"
if [[ ! -f "$HOME_DIR/.config/omarchy/shell.json" ]]; then
  install -m 0600 "$REPO_DIR/niri-config/shell.json" "$HOME_DIR/.config/omarchy/shell.json"
else
  warn "~/.config/omarchy/shell.json exists; leaving it (it holds your theme/font config)."
  warn "  Its bar section came from an older template: to get the floating frosted bar,"
  warn "  set \"background\": \"glassy\", \"floatGap\": 8 and \"id\": \"omarchy.bar\" in .bar,"
  warn "  and move .bar.layout.centerAnchor into the centerBegin/center/centerEnd split."
fi

# ---- 2b. the bar widgets the template names ----
# The template's left side is this port's Arch logo menu plus its capsule
# workspace dots, and neither ships upstream. A bar that names a widget nobody
# installed renders without it, so install both before the shell first reads the
# config.
log "Installing port bar widgets (~/.config/omarchy/plugins)"
PLUGIN_DIR="$HOME_DIR/.config/omarchy/plugins"
for plugin in "$REPO_DIR"/home/.config/omarchy/plugins/jianlongliu.*; do
  [[ -d $plugin ]] || continue
  mkdir -p "$PLUGIN_DIR/$(basename "$plugin")"
  install -m 0644 "$plugin"/* "$PLUGIN_DIR/$(basename "$plugin")/"
done

# ---- 3. omarchy update/theme hooks ----
log "Installing omarchy hooks (~/.config/omarchy/hooks)"
mkdir -p "$HOME_DIR/.config/omarchy/hooks/post-update.d" "$HOME_DIR/.config/omarchy/hooks/theme-set.d"
install -m 0755 "$REPO_DIR"/hooks/post-update.d/* "$HOME_DIR/.config/omarchy/hooks/post-update.d/"
install -m 0755 "$REPO_DIR"/hooks/theme-set.d/*    "$HOME_DIR/.config/omarchy/hooks/theme-set.d/"

# ---- 3b. Hyprland toggle-state directory ----
# The shell runs on Hyprland-shaped state paths, and one of them is watched: Style.qml
# watches toggles/hypr/window-no-gaps.lua to collapse its own gaps/rounding with the
# windows, and a FileView watch only attaches if the path (or its directory) exists
# when the shell starts. Nothing else on niri creates this directory -- the Hyprland
# layer that would is no-op'd -- so without this line the window-gaps toggle moves the
# windows but not the bar/menu/panels until the shell is restarted once.
mkdir -p "$HOME_DIR/.local/state/omarchy/toggles/hypr"

# ---- 4. picker warm-up unit (session-scoped, off-switchable) ----
# The theme/background pickers pay a cold-cache cost on their first open after login
# unless something reads the thumbnail cache first. See port-bin/omarchy-picker-warmup.
log "Installing the picker warm-up unit (~/.config/systemd/user)"
UNIT_DIR="$HOME_DIR/.config/systemd/user"
mkdir -p "$UNIT_DIR/graphical-session.target.wants"
install -m 0644 "$REPO_DIR/default/systemd/user/omarchy-picker-warmup.service" \
  "$UNIT_DIR/omarchy-picker-warmup.service"
ln -sfn "$UNIT_DIR/omarchy-picker-warmup.service" \
  "$UNIT_DIR/graphical-session.target.wants/omarchy-picker-warmup.service"
if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload || warn "daemon-reload failed (no user manager running?)"
fi
warn "  warm-up is on from the next login; to disable: touch ~/.local/state/omarchy/toggles/picker-warmup-off"

# ---- 4b. clamshell watcher unit (session-scoped, off-switchable) ----
# niri has no monitor/lid events to subscribe to (see port-bin/omarchy-hyprland-monitor-watch),
# and the Hyprland autostart that used to launch the watcher is no-op'd here, so the
# lid + monitor reconcile needs this unit or it never runs at all.
log "Installing the clamshell watcher unit (~/.config/systemd/user)"
install -m 0644 "$REPO_DIR/default/systemd/user/omarchy-clamshell-watch.service" \
  "$UNIT_DIR/omarchy-clamshell-watch.service"
ln -sfn "$UNIT_DIR/omarchy-clamshell-watch.service" \
  "$UNIT_DIR/graphical-session.target.wants/omarchy-clamshell-watch.service"
if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload || warn "daemon-reload failed (no user manager running?)"
fi
warn "  watcher is on from the next login; to disable: touch ~/.local/state/omarchy/toggles/clamshell-watch-off"

# ---- 5. apply the idempotent overlay patch to the Omarchy install ----
if [[ -x "$BIN_DIR/omarchy-niri-repatch" ]]; then
  log "Applying niri-port overlay to $OMARCHY_PATH (idempotent)"
  "$BIN_DIR/omarchy-niri-repatch" || warn "repatch returned nonzero (see ~/bin/omarchy-niri-repatch)"
else
  warn "omarchy-niri-repatch not in ~/bin; skipping overlay apply (will be installed next run)."
fi

# ---- 6. lock screen PAM authentication (required; machine-wide) ----
# Without /etc/pam.d/omarchy-lock-password the shell REFUSES to lock: the lock
# IPC answers "missing-pam" and nothing happens (a session locked with no working
# PAM has no way back). That file comes from the Omarchy installer
# (install/config/lockscreen-pam.sh -> omarchy-apply-lock), which a hand-rolled
# niri port never runs. It is machine-wide, so one run covers every account.
if [[ -f /etc/pam.d/omarchy-lock-password ]]; then
  log "Lock screen PAM service present (/etc/pam.d/omarchy-lock-password)"
else
  warn "Lock screen PAM service is MISSING - locking the screen will not work"
  warn "  (check: omarchy-shell lock status -> \"passwordPam\": false). Run once, as root:"
  warn "    pkexec $OMARCHY_PATH/bin/omarchy-apply-lock"
  warn "    # or: sudo $OMARCHY_PATH/bin/omarchy-apply-lock"
  warn "  Aside: upstream's fingerprint check greps 'fprintd-list' for 'finger',"
  warn "  which also matches 'no fingers enrolled', so it may create a useless"
  warn "  /etc/pam.d/omarchy-lock-fingerprint. Check 'fprintd-list \$USER' and remove it."
fi

# ---- 7. niri compositor wiring: prepare snippet + print manual step ----
log "Preparing niri compositor snippet at ~/.config/niri/omarchy.kdl"
mkdir -p "$HOME_DIR/.config/niri"
sed "s|__HOME__|$HOME_DIR|g" "$REPO_DIR/niri-config/omarchy.kdl.template" > "$HOME_DIR/.config/niri/omarchy.kdl"

if [[ -f "$NIRI_CONF" ]]; then
  warn "Merge the generated ~/.config/niri/omarchy.kdl into your config.kdl:"
  warn "  1) paste its 'environment { }' and 'spawn-sh-at-startup' lines at TOP LEVEL, and"
  warn "  2) paste its 'binds { ... }' body inside the existing 'binds { }' block."
  warn "Then run: niri validate -c ~/.config/niri/config.kdl"
else
  warn "No existing niri config.kdl; install the generated ~/.config/niri/omarchy.kdl as a starting point."
fi

# ---- 8. /usr/bin helpers (machine-wide; sudoers names the path) ----
# A dev-link checkout keeps every command in $OMARCHY_PATH/bin, but parts of
# Omarchy are addressed by absolute path. `omarchy-sudo-passwordless` is the one
# that fails loudly: its sudoers grant names /usr/bin/omarchy-sudo-passwordless,
# and the bar indicator polls `--active` on every refresh, so a missing helper
# logs "a password is required" several times a minute forever. The grant itself
# is only created when a user opts in, so the binary has to exist regardless.
if [[ -x /usr/bin/omarchy-sudo-passwordless ]]; then
  log "/usr/bin/omarchy-sudo-passwordless present"
else
  if [[ -n ${OMARCHY_INSTALL_ROOT_HELPERS:-} ]]; then
    install -Dm0755 "$OMARCHY_PATH/bin/omarchy-sudo-passwordless" /usr/bin/omarchy-sudo-passwordless
    log "Installed /usr/bin/omarchy-sudo-passwordless"
  else
    warn "/usr/bin/omarchy-sudo-passwordless is MISSING - passwordless sudo cannot work,"
    warn "  and the bar indicator logs 'a password is required' on every refresh. Run once:"
    warn "    pkexec install -Dm0755 $OMARCHY_PATH/bin/omarchy-sudo-passwordless /usr/bin/omarchy-sudo-passwordless"
  fi
fi

# ---- 9. per-machine reminders ----
warn ""
warn "Per-machine checks (cannot be auto-detected reliably):"
warn "  - monitor output name: run 'niri msg outputs' and adjust any hardcoded eDP-1."
warn "  - backlight device:    check /sys/class/backlight/* (e.g. intel_backlight) + udev/video group rules."
warn "  - power backend:       power-profiles-daemon (powerprofilesctl) or TLP (tlp + tlp-pd)."
warn "  - lock screen auth:    'omarchy-shell lock status' must report \"passwordPam\": true (step 6)."
warn "  - system deps:         see README.md 'Requirements / dependencies' (jq, qt6-imageformats, inotify-tools, etc.)."
warn ""

log "Done. Log out and back in; spawn-sh-at-startup starts the Omarchy shell."
