#!/bin/bash
#
# Read-only soak test for the hyprctl -> niri shims.
#
# Hammers only query verbs (monitors/clients/binds/activeworkspace/--batch),
# recording exit codes, stderr, latency, JSON validity, Rust->Python fallback
# lines, and the niri/Quickshell PIDs. A changed PID is the session-restart
# (CTD) signal this test reports. It never dispatches, never eval's an action,
# and never changes an output.
#
# Usage:
#   ./test-hyprctl-soak.sh [--duration 600] [--interval 1]
#       [--targets rust,python] [--timeout 5] [--outdir DIR]
#
# Targets:
#   rust    port-bin/hyprctl-rs/target/release/hyprctl-rs
#   python  port-bin/hyprctl
#   live    ~/bin/hyprctl (the installed dispatcher; may fall back to Python)
#   both    rust,python
#
# Exit: 0 no failures and no session restart; 1 shim failure; 2 session restart.

set -u

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(dirname "$HERE")

duration=600
interval=1
timeout_s=5
targets_csv=both
outdir=""

usage() {
  sed -n '2,23p' "$0" | sed 's/^# \{0,1\}//'
}

while (($# > 0)); do
  case "$1" in
  --duration)
    duration=${2:-}
    shift 2
    ;;
  --interval)
    interval=${2:-}
    shift 2
    ;;
  --targets)
    targets_csv=${2:-}
    shift 2
    ;;
  --timeout)
    timeout_s=${2:-}
    shift 2
    ;;
  --outdir)
    outdir=${2:-}
    shift 2
    ;;
  -h | --help)
    usage
    exit 0
    ;;
  *)
    echo "Unknown option: $1" >&2
    usage >&2
    exit 1
    ;;
  esac
done

[[ $duration =~ ^[0-9]+$ ]] && ((duration > 0)) || { echo "--duration must be positive" >&2; exit 1; }
[[ $interval =~ ^[0-9]+([.][0-9]+)?$ ]] || { echo "--interval must be numeric" >&2; exit 1; }
[[ $timeout_s =~ ^[0-9]+$ ]] && ((timeout_s > 0)) || { echo "--timeout must be positive" >&2; exit 1; }

targets=()
IFS=, read -r -a requested <<<"$targets_csv"
for target in "${requested[@]}"; do
  case "$target" in
  both)
    targets+=(rust python)
    ;;
  rust | python | live)
    targets+=("$target")
    ;;
  *)
    echo "Unknown target: $target" >&2
    exit 1
    ;;
  esac
done

path_for_target() {
  case "$1" in
  rust) printf '%s\n' "$ROOT/hyprctl-rs/target/release/hyprctl-rs" ;;
  python) printf '%s\n' "$ROOT/hyprctl" ;;
  live) printf '%s\n' "$HOME/bin/hyprctl" ;;
  esac
}

for target in "${targets[@]}"; do
  bin=$(path_for_target "$target")
  [[ -x $bin ]] || {
    echo "Target $target is not executable: $bin" >&2
    exit 1
  }
done

state_dir=${XDG_STATE_HOME:-$HOME/.local/state}
outdir=${outdir:-$state_dir/omarchy/hyprctl-soak/$(date +%Y%m%d-%H%M%S)}
mkdir -p "$outdir" || exit 1
events="$outdir/events.tsv"
samples="$outdir/samples.tsv"
summary="$outdir/summary.txt"

printf 'time\tkind\ttarget\tcommand\trc\tms\tdetail\n' >"$events"
printf 'target\titeration\tcommand\trc\tms\tjson_ok\tfallback\n' >"$samples"

niri_pid() {
  pgrep -f '^niri --session' | sort -n | paste -sd, -
}

shell_pid() {
  pgrep -f '^quickshell .*omarchy/shell' | sort -n | paste -sd, -
}

wait_shell_pid() {
  local pid attempt
  for attempt in 1 2 3 4 5 6 7 8 9 10; do
    pid=$(shell_pid)
    [[ -n $pid ]] && { printf '%s\n' "$pid"; return 0; }
    sleep 0.2
  done
  printf '%s\n' "$pid"
}

initial_niri=$(niri_pid)
initial_shell=$(shell_pid)
baseline_shell=$initial_shell
session_restart=0
shell_restarts=0
unexpected_shell_restarts=0
total_failures=0
total_fallbacks=0

record_event() { # kind target command rc ms detail
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' \
    "$(date --iso-8601=seconds)" "$1" "$2" "$3" "$4" "$5" "$6" >>"$events"
}

check_qt_abi() {
  local pid=${baseline_shell%%,*}
  [[ -n $pid ]] || return 0
  if journalctl --user -b _PID="$pid" --no-pager 2>/dev/null |
    grep -q 'built against Qt .* system has updated'; then
    record_event qt_abi_warning session shell 0 0 \
      "Quickshell Qt ABI mismatch; rebuild the package"
  fi
}

run_check() { # target_name target_bin label args...
  local target_name=$1 target_bin=$2 label=$3
  shift 3
  local out err start end rc ms fallback json_ok detail data_error=0
  out=$(mktemp) || return 1
  err=$(mktemp) || {
    rm -f "$out"
    return 1
  }

  start=$(date +%s%N)
  timeout "$timeout_s" "$target_bin" "$@" >"$out" 2>"$err"
  rc=$?
  end=$(date +%s%N)
  ms=$(((end - start) / 1000000))
  fallback=0
  json_ok=1

  grep -q 'falling back to the Python shim' "$err" && fallback=1

  case "$label" in
  monitors)
    if ! jq -e 'type == "array" and length > 0' "$out" >/dev/null 2>&1; then
      json_ok=0
    elif ! jq -e '.[0].physicalWidth != null and .[0].physicalHeight != null' "$out" >/dev/null 2>&1; then
      json_ok=0
      data_error=1
      detail="missing physicalWidth/physicalHeight"
      record_event missing_physical_size "$target_name" "$label" "$rc" "$ms" "$detail"
      total_failures=$((total_failures + 1))
    fi
    ;;
  batch)
    jq -s -e 'length > 0' "$out" >/dev/null 2>&1 || json_ok=0
    ;;
  *)
    jq -e . "$out" >/dev/null 2>&1 || json_ok=0
    ;;
  esac

  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' \
    "$target_name" "$iteration" "$label" "$rc" "$ms" "$json_ok" "$fallback" >>"$samples"

  if ((rc == 124)); then
    detail=$(head -n 1 "$err" | tr '\t' ' ')
    record_event timeout "$target_name" "$label" "$rc" "$ms" "$detail"
    failures[$target_name]=$((${failures[$target_name]:-0} + 1))
  elif ((rc != 0)); then
    detail=$(head -n 1 "$err" | tr '\t' ' ')
    record_event shim_error "$target_name" "$label" "$rc" "$ms" "$detail"
    failures[$target_name]=$((${failures[$target_name]:-0} + 1))
  elif ((fallback == 1)); then
    detail=$(grep 'falling back to the Python shim' "$err" | head -n 1 | tr '\t' ' ')
    record_event fallback "$target_name" "$label" "$rc" "$ms" "$detail"
    total_fallbacks=$((total_fallbacks + 1))
  elif ((json_ok == 0 && data_error == 0)); then
    detail=$(head -n 1 "$err" | tr '\t' ' ')
    record_event json_error "$target_name" "$label" "$rc" "$ms" "$detail"
    failures[$target_name]=$((${failures[$target_name]:-0} + 1))
  fi

  rm -f "$out" "$err"
}

check_session() {
  local niri shell old_shell=$baseline_shell old_niri=$initial_niri
  niri=$(niri_pid)
  shell=$(wait_shell_pid)

  if [[ $niri != "$old_niri" ]]; then
    record_event session_restart session niri 0 0 "niri=$old_niri->$niri"
    echo "[soak] SESSION RESTART: niri=$old_niri->$niri" >&2
    session_restart=1
    return 1
  fi

  [[ $shell == "$old_shell" ]] && return 0

  if [[ -z $shell ]]; then
    record_event session_restart session shell 0 0 "shell=$old_shell-> (gone)"
    echo "[soak] SESSION RESTART: quickshell=$old_shell-> (gone)" >&2
    session_restart=1
    return 1
  fi

  if journalctl --user -b _PID="${old_shell%%,*}" --no-pager 2>/dev/null |
    tail -n 20 | grep -q 'Exiting due to IPC request'; then
    shell_restarts=$((shell_restarts + 1))
    record_event shell_restart session shell 0 0 \
      "shell=$old_shell->$shell (IPC request)"
    baseline_shell=$shell
    check_qt_abi
    echo "[soak] shell restarted via IPC: $old_shell -> $shell; continuing" >&2
    return 0
  fi

  unexpected_shell_restarts=$((unexpected_shell_restarts + 1))
  record_event shell_restart_unexpected session shell 0 0 \
    "shell=$old_shell->$shell (no IPC exit)"
  echo "[soak] SESSION RESTART: quickshell=$old_shell->$shell without IPC exit" >&2
  session_restart=1
  return 1
}

echo "[soak] targets=${targets[*]} duration=${duration}s interval=${interval}s timeout=${timeout_s}s"
echo "[soak] niri=$initial_niri quickshell=$initial_shell"
echo "[soak] logs: $outdir"
check_qt_abi

start=$(date +%s)
iteration=0
while ((( $(date +%s) - start < duration ))); do
  iteration=$((iteration + 1))
  for target in "${targets[@]}"; do
    bin=$(path_for_target "$target")
    run_check "$target" "$bin" monitors monitors -j
    run_check "$target" "$bin" clients clients -j
    run_check "$target" "$bin" binds binds -j
    run_check "$target" "$bin" activeworkspace activeworkspace -j
    run_check "$target" "$bin" batch -j --batch \
      'getoption decoration:rounding ; getoption general:gaps_out ; getoption animations:enabled'
  done

  check_session || break

  if ((iteration % 60 == 0)); then
    echo "[soak] t=$(( $(date +%s) - start ))s iter=$iteration failures=$total_failures fallbacks=$total_fallbacks shell_restarts=$shell_restarts"
  fi
  sleep "$interval"
done

elapsed=$(( $(date +%s) - start ))

{
  echo "hyprctl soak summary"
  echo "started: $(date --iso-8601=seconds --date="@$start")"
  echo "elapsed: ${elapsed}s"
  echo "iterations: $iteration"
  echo "targets: ${targets[*]}"
  echo "niri: $initial_niri -> $(niri_pid)"
  echo "quickshell: $initial_shell -> $(wait_shell_pid)"
  echo "shell_restarts: $shell_restarts"
  echo "unexpected_shell_restarts: $unexpected_shell_restarts"
  echo "session_restart: $session_restart"
  echo
  python3 - "$samples" "$events" <<'PY'
import collections
import statistics
import sys

samples_path, events_path = sys.argv[1:3]
rows = []
with open(samples_path) as fh:
    next(fh, None)
    for line in fh:
        target, iteration, command, rc, ms, json_ok, fallback = line.rstrip("\n").split("\t")
        rows.append((target, command, int(rc), int(ms), int(json_ok), int(fallback)))

by_target = collections.defaultdict(list)
for target, command, rc, ms, json_ok, fallback in rows:
    by_target[target].append((command, rc, ms, json_ok, fallback))

for target in sorted(by_target):
    values = by_target[target]
    latencies = sorted(ms for _, _, ms, _, _ in values)
    def pct(p):
        return latencies[min(len(latencies) - 1, int(len(latencies) * p))]
    bad = sum(1 for _, rc, _, json_ok, fallback in values if rc or not json_ok or fallback)
    print(f"{target}: samples={len(values)} bad={bad} "
          f"p50={pct(0.50)}ms p95={pct(0.95)}ms p99={pct(0.99)}ms max={latencies[-1]}ms")

kinds = collections.Counter()
with open(events_path) as fh:
    next(fh, None)
    for line in fh:
        fields = line.split("\t")
        if len(fields) >= 2:
            kinds[fields[1]] += 1
print("events:", ", ".join(f"{k}={v}" for k, v in sorted(kinds.items())) or "none")
PY
} | tee "$summary"

if ((session_restart == 1)); then
  exit 2
fi
if ((total_failures > 0 || total_fallbacks > 0)); then
  exit 1
fi
exit 0
