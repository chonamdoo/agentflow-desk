#!/usr/bin/env bash
set -euo pipefail
umask 0022

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=versions.env
. "$SCRIPT_DIR/versions.env"

SSH_IDENTITY=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --ssh-identity)
      shift
      SSH_IDENTITY="${1:-}"
      [ -n "$SSH_IDENTITY" ] || { echo "check-state-root.sh: --ssh-identity requires a path" >&2; exit 2; }
      ;;
    *)
      echo "Usage: check-state-root.sh [--ssh-identity <key-path>]" >&2
      exit 2
      ;;
  esac
  shift
done

AF_BIN="/usr/local/bin/af"
AFDESK_HOME="/home/$AFDESK_USER"
AFDESK_UID=$(id -u "$AFDESK_USER")
RUNTIME_DIR="/run/user/$AFDESK_UID"
EXPECTED_ROOT="$AFDESK_HOME/.local/state/agent-flow"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

[ -x "$AF_BIN" ] || fail "$AF_BIN not found"

as_afdesk_user() {
  sudo -u "$AFDESK_USER" env HOME="$AFDESK_HOME" XDG_RUNTIME_DIR="$RUNTIME_DIR" "$@"
}

for unit in afdesk-server.service afdesk-reconcile-all.service; do
  if grep -Eq 'AGENT_FLOW_STATE_ROOT|XDG_STATE_HOME' "/etc/systemd/user/$unit"; then
    fail "$unit must not set AGENT_FLOW_STATE_ROOT or XDG_STATE_HOME (§4.1)"
  fi
done

mountpoint -q "$EXPECTED_ROOT" || fail "$EXPECTED_ROOT is not a bind mount (§7.1)"
MODE_OCT=$(stat -c '%a' "$EXPECTED_ROOT")
case "$MODE_OCT" in
  700|750|755) ;;
  *) fail "$EXPECTED_ROOT has unsafe mode $MODE_OCT (expected 700/750/755 with umask 0022)" ;;
esac

SSH_OPTS="-o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null"
if [ -n "$SSH_IDENTITY" ]; then
  SSH_OPTS="$SSH_OPTS -i $SSH_IDENTITY"
fi
normalize_state_root() {
  local raw="$1"
  local parsed=""
  if command -v jq >/dev/null 2>&1; then
    parsed=$(printf '%s\n' "$raw" | jq -er '.resolved' 2>/dev/null || true)
  fi
  if [ -n "$parsed" ]; then
    printf '%s' "$parsed" | tr -d '\r\n'
  else
    printf '%s' "$raw" | tr -d '\r\n'
  fi
}

# shellcheck disable=SC2086
RAW_SSH=$(ssh $SSH_OPTS "${AFDESK_USER}@127.0.0.1" "$AF_BIN state-root")
ROOT_SSH=$(normalize_state_root "$RAW_SSH")
RAW_TIMER=$(as_afdesk_user systemd-run --user --wait --pipe --collect --quiet "$AF_BIN" state-root)
ROOT_TIMER=$(normalize_state_root "$RAW_TIMER")

SERVER_PID=$(as_afdesk_user systemctl --user show -p MainPID --value afdesk-server.service)
[ -n "$SERVER_PID" ] && [ "$SERVER_PID" -gt 1 ] || fail "afdesk-server.service is not running (MainPID=$SERVER_PID)"

if tr '\0' '\n' < "/proc/$SERVER_PID/environ" | grep -Eq '^(AGENT_FLOW_STATE_ROOT|XDG_STATE_HOME)='; then
  fail "afdesk-server process environment contains AGENT_FLOW_STATE_ROOT or XDG_STATE_HOME"
fi
RAW_SERVER=$(sudo -u "$AFDESK_USER" env -i \
  HOME="$AFDESK_HOME" \
  PATH="/usr/local/bin:/usr/bin:/bin" \
  XDG_RUNTIME_DIR="$RUNTIME_DIR" \
  "$AF_BIN" state-root)
ROOT_SERVER=$(normalize_state_root "$RAW_SERVER")

[ "$ROOT_SSH" = "$EXPECTED_ROOT" ] || fail "SSH af state-root='$ROOT_SSH' != '$EXPECTED_ROOT'"
[ "$ROOT_TIMER" = "$EXPECTED_ROOT" ] || fail "timer af state-root='$ROOT_TIMER' != '$EXPECTED_ROOT'"
[ "$ROOT_SERVER" = "$EXPECTED_ROOT" ] || fail "server af state-root='$ROOT_SERVER' != '$EXPECTED_ROOT'"

echo "OK: SSH, timer, and server all resolve af state-root=$EXPECTED_ROOT (mode $MODE_OCT)"
echo "check-state-root.sh: PASS"
