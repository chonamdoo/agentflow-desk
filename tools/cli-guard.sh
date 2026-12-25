#!/usr/bin/env bash

CLI_GUARD_HOME=""

cli_guard_names() {
  sed -nE 's/^[[:space:]]*binary_name: "([a-z0-9_-]+)",$/\1/p' \
    "$1"/server-rs/crates/af-desk-server/src/providers/*.rs | LC_ALL=C sort -u
}

cli_guard_write_stub() {
  cat > "$1" <<'STUB'
#!/bin/sh
who=${NEXTEST_TEST_NAME:-}
pid=$PPID
depth=0
while [ -z "$who" ] && [ "${pid:-0}" -gt 1 ] 2>/dev/null && [ "$depth" -lt 8 ]; do
  row=$(/bin/ps -ww -o ppid=,command= -p "$pid") || break
  case $row in
    *' --exact '*) who=${row##* --exact }; who=${who%% *} ;;
  esac
  pid=$(printf '%s' "$row" | /usr/bin/awk '{print $1}')
  depth=$((depth + 1))
done
printf '%s\t%s\t%s\n' "${0##*/}" "${who:-unknown test}" "$PWD" >> "$AFDESK_CLI_GUARD_LOG"
echo "cli-guard: ${0##*/} is blocked in tests: ${who:-unknown test}" >&2
exit 97
STUB
  chmod 755 "$1"
}

cli_guard_enter() {
  local root="$1" work="$2" names name folder mirror tool search index=0 variable present
  [ -z "${AFDESK_CLI_GUARD_LOG:-}" ] || return 0
  names="$(cli_guard_names "$root")"
  if [ -z "$names" ]; then
    echo "FAIL: cli-guard: no provider CLI names in $root" >&2
    return 1
  fi
  mkdir -p "$work/stubs" "$work/mirrors" || return 1
  for name in $names; do
    cli_guard_write_stub "$work/stubs/$name" || return 1
  done
  : > "$work/stubs/.cli-guard-stubs" || return 1
  search="$work/stubs"
  local IFS=:
  for folder in $PATH; do
    unset IFS
    present=""
    for name in $names; do
      if [ -e "$folder/$name" ] || [ -L "$folder/$name" ]; then
        present=1
      fi
    done
    if [ -n "$present" ]; then
      mirror="$work/mirrors/$index"
      index=$((index + 1))
      mkdir -p "$mirror" || return 1
      for tool in "$folder"/* "$folder"/.[!.]*; do
        [ -e "$tool" ] || [ -L "$tool" ] || continue
        case $'\n'"$names"$'\n' in
          *$'\n'"${tool##*/}"$'\n'*) continue ;;
        esac
        ln -s "$tool" "$mirror/${tool##*/}" || return 1
      done
      folder="$mirror"
    fi
    search="$search:$folder"
  done
  unset IFS
  CLI_GUARD_HOME="$(mktemp -d /tmp/afh-XXXXXX)" || return 1
  printf '[user]\n\tname = Test\n\temail = test@example.invalid\n' > "$CLI_GUARD_HOME/.gitconfig"
  export AFDESK_TEST_PINNED_AF_LOCK_ROOT="${AFDESK_TEST_PINNED_AF_LOCK_ROOT:-${AGENT_FLOW_STATE_ROOT:-${XDG_STATE_HOME:-$HOME/.local/state}/agent-flow}}"
  export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
  export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
  export HOME="$CLI_GUARD_HOME"
  export PATH="$search"
  for variable in $(compgen -e); do
    case "$variable" in
      CLAUDE* | ANTHROPIC* | OPENAI* | CODEX* | GEMINI* | GOOGLE* | AGY* | ANTIGRAVITY* | XDG_*) unset "$variable" ;;
      AGENT_FLOW_STATE_ROOT | AFDESK_TEST_PROVIDER_BIN | AFDESK_TEST_DISCOVERY_BIN_*) unset "$variable" ;;
    esac
  done
  for name in $names; do
    if [ "$(command -v "$name")" != "$work/stubs/$name" ]; then
      echo "FAIL: cli-guard: $name is not blocked" >&2
      return 1
    fi
  done
  export AFDESK_CLI_GUARD_LOG="$work/cli-calls.tsv"
  : > "$AFDESK_CLI_GUARD_LOG"
}

cli_guard_report() {
  [ -n "$CLI_GUARD_HOME" ] || return 0
  [ -s "$AFDESK_CLI_GUARD_LOG" ] || return 0
  echo "FAIL: cli-guard: tests called a provider CLI (name, test, folder):" >&2
  cat "$AFDESK_CLI_GUARD_LOG" >&2
  return 1
}

cli_guard_leave() {
  [ -z "$CLI_GUARD_HOME" ] || rm -rf "$CLI_GUARD_HOME"
  CLI_GUARD_HOME=""
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  set -euo pipefail
  [ "$#" -ge 1 ] || { echo "Usage: bash tools/cli-guard.sh COMMAND [ARGS...]" >&2; exit 2; }
  [ -z "${AFDESK_CLI_GUARD_LOG:-}" ] || exec "$@"
  CLI_GUARD_WORK="$(mktemp -d "${TMPDIR:-/tmp}/af-cli-guard.XXXXXX")"
  trap 'cli_guard_leave; rm -rf "$CLI_GUARD_WORK"' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  trap 'exit 129' HUP
  cli_guard_enter "$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)" "$CLI_GUARD_WORK"
  status=0
  "$@" || status=$?
  cli_guard_report || status=97
  exit "$status"
fi
