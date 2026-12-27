#!/usr/bin/env bash
set -euo pipefail
umask 0022

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=versions.env
. "$SCRIPT_DIR/versions.env"

CHECK_ONLY=0
INIT_BINDING=0
LIMA_REHEARSAL=0
GCP_IAP_SSH=0
DATA_DEVICE=""
FIRST_RELEASE=""
SERVER_VERSION=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --check)          CHECK_ONLY=1 ;;
    --init-binding)   INIT_BINDING=1 ;;
    --lima-rehearsal) LIMA_REHEARSAL=1 ;;
    --gcp-iap-ssh)    GCP_IAP_SSH=1 ;;
    --data-device)
      shift
      DATA_DEVICE="${1:-}"
      [ -n "$DATA_DEVICE" ] || { echo "provision.sh: --data-device requires a value" >&2; exit 2; }
      ;;
    --first-release)
      shift
      FIRST_RELEASE="${1:-}"
      [ -d "$FIRST_RELEASE" ] || { echo "provision.sh: --first-release requires a release directory" >&2; exit 2; }
      ;;
    --server-version)
      shift
      SERVER_VERSION="${1:-}"
      [ -n "$SERVER_VERSION" ] || { echo "provision.sh: --server-version requires a value" >&2; exit 2; }
      ;;
    *)
      echo "Usage: provision.sh [--check] [--init-binding] [--lima-rehearsal] [--gcp-iap-ssh] [--data-device <dev>] [--first-release <dir>] [--server-version <version>]" >&2
      exit 2
      ;;
  esac
  shift
done

if [ "${EUID:-$(id -u)}" -ne 0 ]; then
  echo "provision.sh: must run as root" >&2
  exit 1
fi

AFDESK_HOME="/home/$AFDESK_USER"
HOSTCTL_DST="/usr/local/sbin/afdesk-hostctl"
RELEASE_TOOL_DST="/usr/local/libexec/afdesk/afdesk-release.py"
DEPLOY_DIR="/var/lib/afdesk/deploy"
SUDOERS_DST="/etc/sudoers.d/afdesk-hostctl"
SSHD_DROPIN_DST="/etc/ssh/sshd_config.d/99-afdesk.conf"
AUTHKEYS_DIR="/etc/ssh/authorized_keys.d"
AUTHKEYS_FILE="$AUTHKEYS_DIR/$AFDESK_USER"
NFT_DIR="/etc/nftables.d"
NFT_DST="$NFT_DIR/afdesk-filter.nft"
UMASK_PROFILE_DST="/etc/profile.d/99-afdesk-umask.sh"
BOOT_GUARD_DST="/etc/systemd/system/afdesk-boot-guard.service"
BINDING_FILE="/var/lib/afdesk/binding.json"
PROFILES_ROOT_DIR="/var/lib/afdesk/profiles"
PROFILES_BIND_TARGET="$AFDESK_HOME/.agentflow-desk/profiles"
AGY_GATED_ROOT_DIR="/var/lib/afdesk/agy-gated"
AGY_GATED_BIND_TARGET="$AFDESK_HOME/.agentflow-desk/agy-gated"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

render_boot_guard_unit() {
  local uid="$1"
  sed "s/__AFDESK_UID__/${uid}/g" "$SCRIPT_DIR/systemd/system/afdesk-boot-guard.service"
}

render_nftables_rules() {
  cat "$SCRIPT_DIR/firewall/nftables-afdesk.conf"
  if [ "$LIMA_REHEARSAL" -eq 1 ]; then
    cat <<'EOF'

# Lima rehearsal management SSH only (never enabled in production EC2 mode).
add rule inet afdesk_filter input ip saddr 192.168.5.2 tcp dport 22 accept
EOF
  fi
  if [ "$GCP_IAP_SSH" -eq 1 ]; then
    cat <<'EOF'

add rule inet afdesk_filter input ip saddr 35.235.240.0/20 tcp dport 22 accept
EOF
  fi
}

read_data_disk_serial() {
  local src dev pkname serial
  src=$(findmnt -n -o SOURCE "$AFDESK_DATA_MOUNT" 2>/dev/null || true)
  [ -n "$src" ] || return 0
  dev="$src"
  pkname=$(lsblk -ndo PKNAME "$src" 2>/dev/null | head -n 1 | tr -d ' \t\r\n' || true)
  if [ -n "$pkname" ]; then
    dev="/dev/$pkname"
  fi
  serial=$(lsblk -ndo SERIAL "$dev" 2>/dev/null | head -n 1 | tr -d ' \t\r\n' || true)
  if [ -z "$serial" ] && [ "$dev" != "$src" ]; then
    serial=$(lsblk -ndo SERIAL "$src" 2>/dev/null | head -n 1 | tr -d ' \t\r\n' || true)
  fi
  printf '%s' "$serial"
}

verify_secret_dir_mount() {
  local root_dir="$1"
  local bind_target="$2"
  local uid="${3:-$(id -u "$AFDESK_USER" 2>/dev/null || true)}"
  local gid="${4:-$(id -g "$AFDESK_USER" 2>/dev/null || true)}"
  local root_meta root_id target_id target_dev data_dev
  test -n "$uid" && test -n "$gid" || return 1
  test ! -L "$root_dir" && test -d "$root_dir" || return 1
  test ! -L "$bind_target" && test -d "$bind_target" || return 1
  root_meta=$(stat -c '%u:%g %a' "$root_dir" 2>/dev/null || true)
  test "$root_meta" = "${uid}:${gid} 700" || return 1
  mountpoint -q "$bind_target" || return 1
  root_id=$(stat -c '%d:%i' "$root_dir" 2>/dev/null || true)
  target_id=$(stat -c '%d:%i' "$bind_target" 2>/dev/null || true)
  test -n "$root_id" && test "$root_id" = "$target_id" || return 1
  target_dev=$(stat -c '%d' "$bind_target" 2>/dev/null || true)
  data_dev=$(stat -c '%d' "$AFDESK_DATA_MOUNT" 2>/dev/null || true)
  test -n "$target_dev" && test -n "$data_dev" && test "$target_dev" != "$data_dev"
}

run_check() {
  local failures=0
  check_item() {
    local label="$1"
    shift
    if "$@"; then
      echo "OK: $label"
    else
      echo "FAIL: $label" >&2
      failures=$((failures + 1))
    fi
  }

  id -u "$AFDESK_USER" >/dev/null 2>&1 || fail "user $AFDESK_USER does not exist"
  local uid gid
  uid=$(id -u "$AFDESK_USER")
  gid=$(id -g "$AFDESK_USER")

  check_item "user home on root volume" test "$(getent passwd "$AFDESK_USER" | cut -d: -f6)" = "$AFDESK_HOME"
  check_item "loginctl linger enabled" test "$(loginctl show-user "$AFDESK_USER" -p Linger --value 2>/dev/null)" = "yes"
  check_item "login.defs UMASK 022" grep -Eq '^UMASK[[:space:]]+0?022$' /etc/login.defs
  check_item "login.defs USERGROUPS_ENAB no" grep -Eq '^USERGROUPS_ENAB[[:space:]]+no$' /etc/login.defs
  check_item "profile.d umask 0022" grep -Eq '^umask 0022$' "$UMASK_PROFILE_DST"

  check_item "hostctl installed (0755 root:root)" bash -c "test -x '$HOSTCTL_DST' && test \"\$(stat -c '%u:%g %a' '$HOSTCTL_DST')\" = '0:0 755'"
  check_item "release tool matches (0755 root:root)" bash -c "cmp -s '$SCRIPT_DIR/afdesk-release.py' '$RELEASE_TOOL_DST' && test \"\$(stat -c '%u:%g %a' '$RELEASE_TOOL_DST')\" = '0:0 755'"
  check_item "server release selected" test -x /opt/afdesk/current/af-desk-server
  check_item "server command follows the selected release" test "$(readlink /usr/local/bin/af-desk-server)" = "/opt/afdesk/current/af-desk-server"
  check_item "host command follows the selected release" test "$(readlink /usr/local/bin/af-desk-host)" = "/opt/afdesk/current/af-desk-host"
  check_item "sudoers installed and valid" bash -c "test -f '$SUDOERS_DST' && test \"\$(stat -c '%u:%g %a' '$SUDOERS_DST')\" = '0:0 440' && visudo -cf '$SUDOERS_DST' >/dev/null"
  check_item "sudoers allows only afdesk-hostctl" bash -c "
    cmds=\$(sudo -l -U '$AFDESK_USER' 2>/dev/null | awk '/NOPASSWD:/ {sub(/.*NOPASSWD:[[:space:]]*/, \"\"); print}')
    test -n \"\$cmds\"
    ! printf '%s\n' \"\$cmds\" | tr ',' '\n' | sed 's/^[[:space:]]*//' | grep -Ev '^/usr/local/sbin/afdesk-hostctl( |$)' | grep -q .
  "

  check_item "sshd drop-in installed" cmp -s "$SCRIPT_DIR/ssh/99-afdesk.conf" "$SSHD_DROPIN_DST"
  check_item "sshd AuthorizedKeysFile for afdesk ignores home" bash -c "
    out=\$(sshd -T -C user='$AFDESK_USER' 2>/dev/null | awk '/^authorizedkeysfile / {\$1=\"\"; sub(/^ /,\"\"); print}')
    test \"\$out\" = '/etc/ssh/authorized_keys.d/%u'
  "
  check_item "sshd AcceptEnv empty for afdesk" bash -c "! sshd -T -C user='$AFDESK_USER' 2>/dev/null | grep -q '^acceptenv '"
  check_item "authorized_keys.d/afdesk root-owned 0644" bash -c "test -f '$AUTHKEYS_FILE' && test \"\$(stat -c '%u:%g %a' '$AUTHKEYS_FILE')\" = '0:0 644'"

  check_item "boot-guard system unit matches" bash -c "diff -u <(sed 's/__AFDESK_UID__/${uid}/g' '$SCRIPT_DIR/systemd/system/afdesk-boot-guard.service') '$BOOT_GUARD_DST' >/dev/null"
  check_item "user@uid drop-in matches" cmp -s "$SCRIPT_DIR/systemd/system/user@.service.d/afdesk-boot-guard.conf" "/etc/systemd/system/user@${uid}.service.d/afdesk-boot-guard.conf"
  check_item "user unit afdesk-server.service matches" cmp -s "$SCRIPT_DIR/systemd/user/afdesk-server.service" /etc/systemd/user/afdesk-server.service
  check_item "user unit afdesk-reconcile-all.service matches" cmp -s "$SCRIPT_DIR/systemd/user/afdesk-reconcile-all.service" /etc/systemd/user/afdesk-reconcile-all.service
  check_item "user unit afdesk-reconcile-all.timer matches" cmp -s "$SCRIPT_DIR/systemd/user/afdesk-reconcile-all.timer" /etc/systemd/user/afdesk-reconcile-all.timer
  check_item "afdesk-root.service installed in user home" test -f "$AFDESK_HOME/.config/systemd/user/afdesk-root.service"

  check_item "nftables afdesk_filter table loaded" nft list table inet afdesk_filter >/dev/null 2>&1
  check_item "/data mounted" mountpoint -q "$AFDESK_DATA_MOUNT"
  check_item "af-state bind mounted" mountpoint -q "$AFDESK_HOME/.local/state/agent-flow"
  check_item "desk-home bind mounted" mountpoint -q "$AFDESK_HOME/.agentflow-desk"
  check_item "profiles root-volume bind mount verified (0700, off /data)" verify_secret_dir_mount "$PROFILES_ROOT_DIR" "$PROFILES_BIND_TARGET" "$uid" "$gid"
  check_item "agy-gated root-volume bind mount verified (0700, off /data)" verify_secret_dir_mount "$AGY_GATED_ROOT_DIR" "$AGY_GATED_BIND_TARGET" "$uid" "$gid"
  check_item "/run/afdesk/mode present" test -f /run/afdesk/mode
  check_item "data volume serial non-empty" test -n "$(read_data_disk_serial)"
  check_item "binding.json present" test -f "$BINDING_FILE"

  if [ "$failures" -ne 0 ]; then
    echo "provision.sh --check: $failures check(s) failed" >&2
    exit 1
  fi
  echo "provision.sh --check: all checks passed"
}

if [ "$CHECK_ONLY" -eq 1 ]; then
  run_check
  exit 0
fi

install -d -m 0755 -o root -g root /var/lib/afdesk "$DEPLOY_DIR"
exec 9>>"$DEPLOY_DIR/lock"
chmod 0600 "$DEPLOY_DIR/lock"
flock -n 9 || fail "deploy_in_progress: another command holds the deploy lock"

# Ubuntu 24.04 defaults to USERGROUPS_ENAB=yes (umask 0002), causing af project add to create
# 0775 directories rejected by af start (PF-0 Finding A).
if grep -Eq '^[#[:space:]]*UMASK[[:space:]]+' /etc/login.defs; then
  sed -i 's/^[#[:space:]]*UMASK[[:space:]]\+.*/UMASK\t\t022/' /etc/login.defs
else
  printf '\nUMASK\t\t022\n' >> /etc/login.defs
fi
if grep -Eq '^[#[:space:]]*USERGROUPS_ENAB[[:space:]]+' /etc/login.defs; then
  sed -i 's/^[#[:space:]]*USERGROUPS_ENAB[[:space:]]\+.*/USERGROUPS_ENAB no/' /etc/login.defs
else
  printf 'USERGROUPS_ENAB no\n' >> /etc/login.defs
fi
install -m 0644 -o root -g root /dev/stdin "$UMASK_PROFILE_DST" <<'EOF'
umask 0022
EOF

if ! getent group "$AFDESK_USER" >/dev/null 2>&1; then
  groupadd "$AFDESK_USER"
fi
if ! id -u "$AFDESK_USER" >/dev/null 2>&1; then
  useradd --create-home --home-dir "$AFDESK_HOME" --shell /bin/bash -g "$AFDESK_USER" "$AFDESK_USER"
elif [ "$(id -gn "$AFDESK_USER")" != "$AFDESK_USER" ]; then
  usermod -g "$AFDESK_USER" "$AFDESK_USER"
fi
AFDESK_UID=$(id -u "$AFDESK_USER")
loginctl enable-linger "$AFDESK_USER"

install -d -m 0755 -o root -g root /opt/afdesk /var/lib/afdesk "$AUTHKEYS_DIR" "$NFT_DIR"
if [ "$SCRIPT_DIR" != "/opt/afdesk" ]; then
  cp -a "$SCRIPT_DIR/." /opt/afdesk/
  chown -R root:root /opt/afdesk
  chmod 0755 /opt/afdesk/provision.sh /opt/afdesk/afdesk-hostctl \
    /opt/afdesk/check-scope.sh /opt/afdesk/check-sockets.sh /opt/afdesk/check-state-root.sh
fi
LAYOUT_ARGS=(--lock-fd 9)
[ -z "$FIRST_RELEASE" ] || LAYOUT_ARGS+=("--first-release=$FIRST_RELEASE")
[ -z "$SERVER_VERSION" ] || LAYOUT_ARGS+=("--server-version=$SERVER_VERSION")
[ ! -d "$SCRIPT_DIR/migrations" ] || LAYOUT_ARGS+=("--migrations=$SCRIPT_DIR/migrations")
python3 -I "$SCRIPT_DIR/afdesk-release.py" init-layout "${LAYOUT_ARGS[@]}"
install -d -m 0750 -o root -g "$AFDESK_USER" /etc/afdesk
install -d -m 0755 -o "$AFDESK_USER" -g "$AFDESK_USER" \
  "$AFDESK_HOME/.local" \
  "$AFDESK_HOME/.local/state"
if ! mountpoint -q "$AFDESK_HOME/.local/state/agent-flow" 2>/dev/null; then
  install -d -m 0755 -o "$AFDESK_USER" -g "$AFDESK_USER" "$AFDESK_HOME/.local/state/agent-flow"
fi
if ! mountpoint -q "$AFDESK_HOME/.agentflow-desk" 2>/dev/null; then
  install -d -m 0755 -o "$AFDESK_USER" -g "$AFDESK_USER" "$AFDESK_HOME/.agentflow-desk"
fi
install -d -m 0700 -o "$AFDESK_USER" -g "$AFDESK_USER" \
  "$PROFILES_ROOT_DIR" \
  "$AGY_GATED_ROOT_DIR"

if [ ! -f "$AUTHKEYS_FILE" ]; then
  install -m 0644 -o root -g root /dev/null "$AUTHKEYS_FILE"
else
  chown root:root "$AUTHKEYS_FILE"
  chmod 0644 "$AUTHKEYS_FILE"
fi

install -d -m 0755 -o root -g root "$(dirname "$RELEASE_TOOL_DST")"
install -m 0755 -o root -g root "$SCRIPT_DIR/afdesk-release.py" "$RELEASE_TOOL_DST"
install -m 0755 -o root -g root "$SCRIPT_DIR/afdesk-hostctl" "$HOSTCTL_DST"
TMP_SUDOERS=$(mktemp)
trap 'rm -f "$TMP_SUDOERS"' EXIT
install -m 0440 -o root -g root "$SCRIPT_DIR/sudoers/afdesk-hostctl" "$TMP_SUDOERS"
visudo -cf "$TMP_SUDOERS" >/dev/null
mv -f "$TMP_SUDOERS" "$SUDOERS_DST"
chmod 0440 "$SUDOERS_DST"
chown root:root "$SUDOERS_DST"

install -m 0644 -o root -g root "$SCRIPT_DIR/ssh/99-afdesk.conf" "$SSHD_DROPIN_DST"
if grep -Eq '^[[:space:]]*AcceptEnv[[:space:]]+' /etc/ssh/sshd_config; then
  sed -i 's/^[[:space:]]*AcceptEnv[[:space:]]\+/# disabled by afdesk provision.sh: &/' /etc/ssh/sshd_config
fi
install -d -m 0755 -o root -g root /run/sshd /etc/tmpfiles.d
install -m 0644 -o root -g root /dev/stdin /etc/tmpfiles.d/afdesk-sshd.conf <<'EOF'
d /run/sshd 0755 root root -
EOF
sshd -t
systemctl reload ssh 2>/dev/null || systemctl reload sshd 2>/dev/null || true

render_nftables_rules > "$NFT_DST"
chmod 0644 "$NFT_DST"
chown root:root "$NFT_DST"
if [ -f /etc/nftables.conf ] && ! grep -Fq 'include "/etc/nftables.d/*.nft"' /etc/nftables.conf; then
  printf '\ninclude "/etc/nftables.d/*.nft"\n' >> /etc/nftables.conf
fi
nft -f "$NFT_DST"
systemctl enable nftables >/dev/null 2>&1 || true

mkdir -p "$AFDESK_DATA_MOUNT"
if [ -n "$DATA_DEVICE" ] && ! grep -Eq "^[^#]+[[:space:]]+${AFDESK_DATA_MOUNT}[[:space:]]" /etc/fstab; then
  printf '%s %s ext4 defaults,noatime,nofail 0 2\n' "$DATA_DEVICE" "$AFDESK_DATA_MOUNT" >> /etc/fstab
fi
if ! mountpoint -q "$AFDESK_DATA_MOUNT" && grep -Eq "^[^#]+[[:space:]]+${AFDESK_DATA_MOUNT}[[:space:]]" /etc/fstab; then
  mount -o ro "$AFDESK_DATA_MOUNT"
fi

if [ "$INIT_BINDING" -eq 1 ] && [ ! -f "$BINDING_FILE" ]; then
  CUR_MID=$(tr -d ' \t\r\n' < /etc/machine-id)
  CUR_SERIAL=$(read_data_disk_serial)
  if [ -z "$CUR_MID" ] || [ -z "$CUR_SERIAL" ]; then
    fail "cannot initialize binding.json: machine-id or lsblk SERIAL for $AFDESK_DATA_MOUNT is empty (§7.4)"
  fi
  python3 - "$CUR_MID" "$CUR_SERIAL" "$BINDING_FILE" <<'PY'
import json, os, sys, tempfile
mid, serial, dst = sys.argv[1], sys.argv[2], sys.argv[3]
fd, tmp = tempfile.mkstemp(dir=os.path.dirname(dst))
with os.fdopen(fd, "w", encoding="utf-8") as fh:
    json.dump({"machineId": mid, "dataVolumeSerial": serial}, fh, sort_keys=True)
    fh.write("\n")
os.chmod(tmp, 0o644)
os.replace(tmp, dst)
PY
fi

render_boot_guard_unit "$AFDESK_UID" > "$BOOT_GUARD_DST"
chmod 0644 "$BOOT_GUARD_DST"
chown root:root "$BOOT_GUARD_DST"

install -d -m 0755 -o root -g root "/etc/systemd/system/user@${AFDESK_UID}.service.d"
install -m 0644 -o root -g root \
  "$SCRIPT_DIR/systemd/system/user@.service.d/afdesk-boot-guard.conf" \
  "/etc/systemd/system/user@${AFDESK_UID}.service.d/afdesk-boot-guard.conf"

install -d -m 0755 -o root -g root /etc/systemd/user
for unit in afdesk-server.service afdesk-reconcile-all.service afdesk-reconcile-all.timer; do
  install -m 0644 -o root -g root "$SCRIPT_DIR/systemd/user/$unit" "/etc/systemd/user/$unit"
done

systemctl daemon-reload
systemctl enable afdesk-boot-guard.service >/dev/null
exec 9>&-
systemctl start afdesk-boot-guard.service

BOOT_MODE=$(cat /run/afdesk/mode 2>/dev/null || echo unknown)
if [ "$BOOT_MODE" = "quarantine" ] || [ "$BOOT_MODE" = "adopting" ]; then
  echo "provision.sh: host is in $BOOT_MODE; skipping af scope init and server start (complete host adopt before resuming)"
  exit 0
fi

AFDESK_GID=$(id -g "$AFDESK_USER")
if ! verify_secret_dir_mount "$PROFILES_ROOT_DIR" "$PROFILES_BIND_TARGET" "$AFDESK_UID" "$AFDESK_GID" >/dev/null 2>&1 || \
   ! verify_secret_dir_mount "$AGY_GATED_ROOT_DIR" "$AGY_GATED_BIND_TARGET" "$AFDESK_UID" "$AFDESK_GID" >/dev/null 2>&1; then
  if sudo -u "$AFDESK_USER" env HOME="$AFDESK_HOME" XDG_RUNTIME_DIR="/run/user/$AFDESK_UID" \
      systemctl --user is-active --quiet afdesk-server.service 2>/dev/null; then
    sudo -u "$AFDESK_USER" env HOME="$AFDESK_HOME" XDG_RUNTIME_DIR="/run/user/$AFDESK_UID" \
      systemctl --user stop afdesk-server.service
  fi
  env -u SUDO_USER "$HOSTCTL_DST" sync-secret-mounts
fi

systemctl start "user@${AFDESK_UID}.service"
if [ -x /usr/local/bin/af ]; then
  sudo -u "$AFDESK_USER" env HOME="$AFDESK_HOME" XDG_RUNTIME_DIR="/run/user/$AFDESK_UID" \
    /usr/local/bin/af scope init --delegate
fi

sudo -u "$AFDESK_USER" env HOME="$AFDESK_HOME" XDG_RUNTIME_DIR="/run/user/$AFDESK_UID" \
  systemctl --user daemon-reload
sudo -u "$AFDESK_USER" env HOME="$AFDESK_HOME" XDG_RUNTIME_DIR="/run/user/$AFDESK_UID" \
  systemctl --user enable afdesk-server.service afdesk-reconcile-all.timer >/dev/null

if [ -f /run/afdesk/start-ok ]; then
  sudo -u "$AFDESK_USER" env HOME="$AFDESK_HOME" XDG_RUNTIME_DIR="/run/user/$AFDESK_UID" \
    systemctl --user start afdesk-server.service afdesk-reconcile-all.timer
fi

echo "provision.sh: complete (mode=$(cat /run/afdesk/mode 2>/dev/null || echo unknown))"
