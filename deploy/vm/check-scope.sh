#!/usr/bin/env bash
set -euo pipefail
umask 0022

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=versions.env
. "$SCRIPT_DIR/versions.env"

NO_DISRUPT=0
SSH_IDENTITY=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --no-disrupt) NO_DISRUPT=1 ;;
    --ssh-identity)
      shift
      SSH_IDENTITY="${1:-}"
      [ -n "$SSH_IDENTITY" ] || { echo "check-scope.sh: --ssh-identity requires a path" >&2; exit 2; }
      ;;
    *)
      echo "Usage: check-scope.sh [--no-disrupt] [--ssh-identity <key-path>]" >&2
      exit 2
      ;;
  esac
  shift
done

AF_BIN="/usr/local/bin/af"
AFDESK_HOME="/home/$AFDESK_USER"
AFDESK_UID=$(id -u "$AFDESK_USER")
RUNTIME_DIR="/run/user/$AFDESK_UID"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

[ -x "$AF_BIN" ] || fail "$AF_BIN not found"
[ "$(loginctl show-user "$AFDESK_USER" -p Linger --value)" = "yes" ] || fail "linger is not enabled for $AFDESK_USER"

as_afdesk_user() {
  sudo -u "$AFDESK_USER" env HOME="$AFDESK_HOME" XDG_RUNTIME_DIR="$RUNTIME_DIR" "$@"
}

DOC_USER=$(as_afdesk_user systemd-run --user --wait --pipe --collect --quiet "$AF_BIN" doctor || true)
printf '%s\n' "$DOC_USER" | jq -e '
  .doctor.scope.grade == "A"
  and .doctor.recovery.timer == true
  and .doctor.scope.systemd_oomd.drift == false
  and .doctor.scope.systemd_oomd.oom_group_risk == false
' >/dev/null || fail "user-unit af doctor failed grade A / timer / oomd check: $DOC_USER"

ROOT_USER=$(printf '%s\n' "$DOC_USER" | jq -r '.doctor.scope.root')
case "$ROOT_USER" in
  *"/user@${AFDESK_UID}.service/"*"/afdesk-root.service/afdesk") ;;
  *) fail "unexpected user-unit scope root: $ROOT_USER" ;;
esac
echo "OK: user-unit af doctor grade A, root=$ROOT_USER"

SSH_OPTS="-o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null"
if [ -n "$SSH_IDENTITY" ]; then
  SSH_OPTS="$SSH_OPTS -i $SSH_IDENTITY"
fi
# shellcheck disable=SC2086
DOC_SSH=$(ssh $SSH_OPTS "${AFDESK_USER}@127.0.0.1" "$AF_BIN doctor" || true)
printf '%s\n' "$DOC_SSH" | jq -e '
  .doctor.scope.grade == "A"
  and .doctor.scope.systemd_oomd.drift == false
  and .doctor.scope.systemd_oomd.oom_group_risk == false
' >/dev/null || fail "SSH-session af doctor failed grade A / oomd check: $DOC_SSH"

ROOT_SSH=$(printf '%s\n' "$DOC_SSH" | jq -r '.doctor.scope.root')
[ "$ROOT_USER" = "$ROOT_SSH" ] || fail "scope root mismatch: user-unit=$ROOT_USER vs ssh=$ROOT_SSH"
echo "OK: SSH-session af doctor grade A, root matches user-unit"

check_unit_cgroup() {
  local unit="$1"
  local pid cg
  pid=$(as_afdesk_user systemctl --user show -p MainPID --value "$unit")
  [ -n "$pid" ] && [ "$pid" -gt 1 ] || fail "$unit is not running (MainPID=$pid)"
  cg=$(cat "/proc/$pid/cgroup")
  case "$cg" in
    *"/user@${AFDESK_UID}.service/app.slice/"*) ;;
    *) fail "$unit (pid $pid) is not under user@${AFDESK_UID}.service/app.slice/: $cg" ;;
  esac
  echo "OK: $unit (pid $pid) cgroup=$cg"
}

check_unit_cgroup afdesk-runner.service
check_unit_cgroup afdesk-server.service

TMP_REPO=$(mktemp -d "$AFDESK_HOME/.check-scope-XXXXXX")
WORKER_LOG="$TMP_REPO/worker.json"
SERVER_STOPPED=0
cleanup() {
  if [ "$SERVER_STOPPED" -eq 1 ]; then
    as_afdesk_user systemctl --user start afdesk-server.service >/dev/null 2>&1 || true
  fi
  rm -rf "$TMP_REPO"
}
trap cleanup EXIT

chown "$AFDESK_USER:$AFDESK_USER" "$TMP_REPO"
as_afdesk_user bash -c "
  set -euo pipefail
  umask 0022
  cd '$TMP_REPO'
  git init -q
  git config user.email 'afdesk-check@example.invalid'
  git config user.name 'afdesk-check'
  printf 'check\n' > README.md
  git add README.md
  git commit -qm 'init'
"

as_afdesk_user bash -c "
  set -euo pipefail
  umask 0022
  cd '$TMP_REPO'
  '$AF_BIN' scope exec -- bash -c 'printf \"%s|%s\n\" \"\$\$\" \"\$(cat /proc/\$\$/cgroup)\" > \"$WORKER_LOG\"; sleep 15' &
  wait
" &
SUP_PID=$!

for _ in $(seq 1 50); do
  [ -s "$WORKER_LOG" ] && break
  sleep 0.1
done
[ -s "$WORKER_LOG" ] || fail "fake worker did not write cgroup report"

WORKER_PID=$(cut -d'|' -f1 < "$WORKER_LOG")
WORKER_CG=$(cut -d'|' -f2- < "$WORKER_LOG")
case "$WORKER_CG" in
  *"/user@${AFDESK_UID}.service/app.slice/afdesk-root.service/afdesk/"*) ;;
  *) fail "fake worker (pid $WORKER_PID) not under afdesk-root.service/afdesk/: $WORKER_CG" ;;
esac
echo "OK: fake worker (pid $WORKER_PID) cgroup=$WORKER_CG"

if [ "$NO_DISRUPT" -eq 0 ]; then
  RUNNER_PID_BEFORE=$(as_afdesk_user systemctl --user show -p MainPID --value afdesk-runner.service)
  SERVER_STOPPED=1
  as_afdesk_user systemctl --user stop afdesk-server.service
  sleep 1
  kill -0 "$RUNNER_PID_BEFORE" 2>/dev/null || fail "afdesk-runner (pid $RUNNER_PID_BEFORE) died when afdesk-server stopped"
  kill -0 "$WORKER_PID" 2>/dev/null || fail "fake worker (pid $WORKER_PID) died when afdesk-server stopped"
  as_afdesk_user systemctl --user start afdesk-server.service
  SERVER_STOPPED=0
  echo "OK: runner (pid $RUNNER_PID_BEFORE) and fake worker (pid $WORKER_PID) survived afdesk-server stop"
fi

kill "$SUP_PID" 2>/dev/null || true
wait "$SUP_PID" 2>/dev/null || true
echo "check-scope.sh: PASS"
