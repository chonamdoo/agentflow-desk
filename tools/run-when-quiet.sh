#!/usr/bin/env bash
set -euo pipefail

quiet_secs=30
poll_secs=5
max_wait_secs=1800
check_only=0

usage() {
  printf 'usage: run-when-quiet.sh [--quiet-secs N] [--poll-secs N] [--max-wait-secs N] [--check-only] [-- <cmd> [args...]]\n' >&2
}

is_nonneg_int() {
  case "${1:-}" in
    ''|*[!0-9]*) return 1 ;;
    *) return 0 ;;
  esac
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --quiet-secs)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      quiet_secs="$2"
      shift 2
      ;;
    --poll-secs)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      poll_secs="$2"
      shift 2
      ;;
    --max-wait-secs)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      max_wait_secs="$2"
      shift 2
      ;;
    --check-only)
      check_only=1
      shift
      ;;
    --)
      shift
      break
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'error: unknown option: %s\n' "$1" >&2
      usage
      exit 2
      ;;
  esac
done

if ! is_nonneg_int "$quiet_secs" || ! is_nonneg_int "$poll_secs" || ! is_nonneg_int "$max_wait_secs"; then
  printf 'error: timing flags must be non-negative integers\n' >&2
  exit 2
fi

if [ "$check_only" -eq 0 ] && [ "$#" -eq 0 ]; then
  printf 'error: command required after --\n' >&2
  usage
  exit 2
fi

is_busy() {
  ps_out="$(ps -eo pid=,comm= 2>/dev/null)" || return 0
  printf '%s\n' "$ps_out" | awk -v self="$$" -v parent="$PPID" '
    {
      pid = $1
      if (pid == self || pid == parent) next
      $1 = ""
      sub(/^[ \t]+/, "", $0)
      sub(/.*\//, "", $0)
      if ($0 == "cargo" || $0 == "rustc" || $0 == "cargo-nextest") {
        found = 1
      }
    }
    END { exit found ? 0 : 1 }
  '
}

if [ "$check_only" -eq 1 ]; then
  if is_busy; then
    exit 1
  fi
  exit 0
fi

start_ts="$(date +%s)"
quiet_since=""

while :; do
  now="$(date +%s)"
  if is_busy; then
    quiet_since=""
  else
    if [ -z "$quiet_since" ]; then
      quiet_since="$now"
    fi
    quiet_for=$((now - quiet_since))
    if [ "$quiet_for" -ge "$quiet_secs" ]; then
      exec "$@"
    fi
  fi

  elapsed=$((now - start_ts))
  if [ "$elapsed" -ge "$max_wait_secs" ]; then
    printf 'error: timed out after %ss waiting for cargo/rustc/cargo-nextest to go quiet\n' "$max_wait_secs" >&2
    exit 1
  fi

  sleep_for="$poll_secs"
  remaining_wait=$((max_wait_secs - elapsed))
  if [ "$sleep_for" -gt "$remaining_wait" ]; then
    sleep_for="$remaining_wait"
  fi
  if [ -n "$quiet_since" ]; then
    remaining_quiet=$((quiet_secs - (now - quiet_since)))
    if [ "$remaining_quiet" -gt 0 ] && [ "$sleep_for" -gt "$remaining_quiet" ]; then
      sleep_for="$remaining_quiet"
    fi
  fi
  if [ "$sleep_for" -le 0 ]; then
    sleep_for=1
  fi
  sleep "$sleep_for"
done
