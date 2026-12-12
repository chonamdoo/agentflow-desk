#!/usr/bin/env bash
set -euo pipefail
umask 0022

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
VM_DIR=$(cd "$SCRIPT_DIR/.." && pwd)
REPO_ROOT=$(cd "$VM_DIR/../.." && pwd)
# shellcheck source=../versions.env
. "$VM_DIR/versions.env"

SUBCMD="${1:-}"
if [ -n "$SUBCMD" ]; then
  shift
fi

PROFILE_ID="gcp-seoul"
LABEL="서울 클라우드 (GCP)"
PROJECT="${GCP_PROJECT:-}"
ZONE="asia-northeast3-a"
REGION="asia-northeast3"
INSTANCE_NAME="afdesk-vm"
MACHINE_TYPE="e2-standard-4"
NETWORK="default"
NETWORK_TAG="afdesk-vm"
DEVICE_NAME="afdesk-data"
DATA_DISK_NAME=""
ATTACH_PORT="$AFDESK_ATTACH_PORT"
DESK_HOME="${AFDESK_LOCAL_HOME:-${HOME}/.agentflow-desk}"
DESTINATION=""
SSH_KEY_OVERRIDE=""
CORE_SOURCE_DIR="${AF_CORE_SOURCE_DIR:-}"
ACTIVATE=0
SKIP_SNAPSHOT_SCHEDULE=0
KEEP_IAP_BOOTSTRAP_RULE=0
DRY_RUN=0

IAP_RULE_NAME="afdesk-bootstrap-iap-ssh"
IAP_SOURCE_CIDR="35.235.240.0/20"
IAP_PRIORITY="90"

usage() {
  cat <<'EOF'
Usage:
  cloud-host.sh up [options]
  cloud-host.sh register --destination <user@host> [options]
  cloud-host.sh start [options]
  cloud-host.sh stop [options]
  cloud-host.sh status [options]
  cloud-host.sh use-cloud [--id <profile-id>] [--desk-home <path>]
  cloud-host.sh use-local [--desk-home <path>]

Commands:
  up         Provision/reuse GCP Seoul VM, bootstrap pure-Rust AgentFlow Desk
             headless server + Tailscale, enforce zero public ingress, and
             register the cloud profile for the desktop app target switcher.
  register   Write or update a cloud host profile in <desk-home>/cloud-hosts.json.
  start      Start a stopped GCP VM (resumes compute; /data volume stays bound).
  stop       Stop a running GCP VM ($0 compute while idle; /data preserved).
  status     Show GCP VM status and registered local cloud-hosts.json entry.
  use-cloud  Set activeTarget in <desk-home>/cloud-hosts.json to <profile-id>.
  use-local  Set activeTarget in <desk-home>/cloud-hosts.json to "local".

Options:
  --id <id>                Cloud profile id (default: gcp-seoul)
  --label <label>          Display label in desktop app (default: 서울 클라우드 (GCP))
  --project <gcp-project>  GCP project id (or GCP_PROJECT / gcloud default)
  --zone <zone>            Compute Engine zone (default: asia-northeast3-a)
  --instance <name>        VM instance name (default: afdesk-vm)
  --machine-type <type>    Machine type for create-vm.sh (default: e2-standard-4)
  --network <name>         VPC network (default: default)
  --tag <network-tag>      Target network tag (default: afdesk-vm)
  --desk-home <path>       Local AgentFlow Desk home (default: ~/.agentflow-desk)
  --destination <target>   SSH destination (e.g. afdesk@100.x.y.z) for register
  --ssh-key <path>         SSH attach private key path override
  --attach-port <port>     Remote ssh-attach port (default: 4327)
  --core-dir <path>        Local agentflow-core git checkout at AF_CORE_SHA
  --activate               Set activeTarget to this profile after up/register
  --skip-snapshots         Skip snapshot-schedule.sh attachment during up
  --keep-iap-rule          Keep IAP TCP:22 rule (35.235.240.0/20) if Tailscale is deferred
  --dry-run                Print planned actions without calling gcloud or mutating VM
  -h, --help               Show this help
EOF
}

case "$SUBCMD" in
  up|register|start|stop|status|use-cloud|use-local) ;;
  -h|--help|"")
    usage
    [ -z "$SUBCMD" ] && exit 2 || exit 0
    ;;
  *)
    echo "FAIL: unknown subcommand '$SUBCMD'" >&2
    usage >&2
    exit 2
    ;;
esac

while [ "$#" -gt 0 ]; do
  case "$1" in
    --id) shift; PROFILE_ID="${1:-}" ;;
    --label) shift; LABEL="${1:-}" ;;
    --project) shift; PROJECT="${1:-}" ;;
    --zone) shift; ZONE="${1:-}" ;;
    --instance) shift; INSTANCE_NAME="${1:-}" ;;
    --machine-type) shift; MACHINE_TYPE="${1:-}" ;;
    --network) shift; NETWORK="${1:-}" ;;
    --tag) shift; NETWORK_TAG="${1:-}" ;;
    --desk-home) shift; DESK_HOME="${1:-}" ;;
    --destination) shift; DESTINATION="${1:-}" ;;
    --ssh-key) shift; SSH_KEY_OVERRIDE="${1:-}" ;;
    --attach-port) shift; ATTACH_PORT="${1:-}" ;;
    --core-dir) shift; CORE_SOURCE_DIR="${1:-}" ;;
    --activate) ACTIVATE=1 ;;
    --skip-snapshots) SKIP_SNAPSHOT_SCHEDULE=1 ;;
    --keep-iap-rule) KEEP_IAP_BOOTSTRAP_RULE=1 ;;
    --dry-run) DRY_RUN=1 ;;
    -h|--help) usage; exit 0 ;;
    *)
      echo "FAIL: unknown argument '$1'" >&2
      usage >&2
      exit 2
      ;;
  esac
  shift
done

if [ "${USER:-}" = "afdesk" ]; then
  echo "FAIL: cloud-host.sh must run from operator workstation, never as afdesk on the VM" >&2
  exit 1
fi

if ! printf '%s' "$PROFILE_ID" | grep -Eq '^[a-z0-9]([-a-z0-9]{0,46}[a-z0-9])?$'; then
  echo "FAIL: invalid --id '$PROFILE_ID' (use lowercase letters, digits, hyphens)" >&2
  exit 2
fi

if ! printf '%s' "$ATTACH_PORT" | grep -Eq '^[0-9]+$' || [ "$ATTACH_PORT" -lt 1 ] || [ "$ATTACH_PORT" -gt 65535 ]; then
  echo "FAIL: invalid --attach-port '$ATTACH_PORT'" >&2
  exit 2
fi

REGION="${ZONE%-*}"
if [ -z "$DATA_DISK_NAME" ]; then
  DATA_DISK_NAME="${INSTANCE_NAME}-data"
fi

REGISTRY_FILE="${DESK_HOME}/cloud-hosts.json"
HOST_KEY_DIR="${DESK_HOME}/cloud-hosts/${PROFILE_ID}"
ATTACH_KEY_PATH="${SSH_KEY_OVERRIDE:-${HOST_KEY_DIR}/id_ed25519_attach}"
CLI_KEY_PATH="${HOST_KEY_DIR}/id_ed25519_cli"

resolve_project() {
  if [ -n "$PROJECT" ]; then
    return 0
  fi
  if [ "$DRY_RUN" -eq 1 ]; then
    PROJECT="REPLACE_GCP_PROJECT"
    return 0
  fi
  if ! command -v gcloud >/dev/null 2>&1; then
    echo "FAIL: gcloud CLI not found" >&2
    exit 1
  fi
  PROJECT=$(gcloud config get-value project 2>/dev/null || true)
  if [ -z "$PROJECT" ] || [ "$PROJECT" = "(unset)" ]; then
    echo "FAIL: --project is required (or set gcloud default project)" >&2
    exit 2
  fi
}

require_jq() {
  if ! command -v jq >/dev/null 2>&1; then
    echo "FAIL: jq is required on operator workstation" >&2
    exit 1
  fi
}

ensure_local_keys() {
  install -d -m 0700 "$DESK_HOME" "${DESK_HOME}/cloud-hosts" "$HOST_KEY_DIR"
  if [ ! -f "$ATTACH_KEY_PATH" ]; then
    ssh-keygen -q -t ed25519 -N "" -C "afdesk-desktop-attach-${PROFILE_ID}" -f "$ATTACH_KEY_PATH"
  fi
  chmod 0600 "$ATTACH_KEY_PATH"
  if [ ! -f "$CLI_KEY_PATH" ]; then
    ssh-keygen -q -t ed25519 -N "" -C "afdesk-cli-${PROFILE_ID}" -f "$CLI_KEY_PATH"
  fi
  chmod 0600 "$CLI_KEY_PATH"
}

write_registry_entry() {
  local dest="$1"
  local key_path="$2"
  local make_active="$3"
  require_jq
  install -d -m 0700 "$DESK_HOME"
  local existing='{"activeTarget":"local","hosts":[]}'
  if [ -f "$REGISTRY_FILE" ]; then
    existing=$(cat "$REGISTRY_FILE")
  fi
  local tmp_file
  tmp_file=$(mktemp "${DESK_HOME}/.cloud-hosts.XXXXXX")
  chmod 0600 "$tmp_file"
  jq \
    --arg id "$PROFILE_ID" \
    --arg label "$LABEL" \
    --arg dest "$dest" \
    --arg ssh_key "$key_path" \
    --argjson attach_port "$ATTACH_PORT" \
    --arg provider "gcp" \
    --arg region "$ZONE" \
    --arg project "${PROJECT:-}" \
    --arg instance "$INSTANCE_NAME" \
    --argjson activate "$make_active" \
    '
      .hosts = ((.hosts // []) | map(select(.id != $id)) + [{
        id: $id,
        label: $label,
        destination: $dest,
        sshKey: (if $ssh_key == "" then null else $ssh_key end),
        attachPort: $attach_port,
        provider: $provider,
        region: $region,
        gcpProject: (if $project == "" then null else $project end),
        instanceName: $instance
      }])
      | .activeTarget = (if $activate == 1 then $id else (.activeTarget // "local") end)
    ' <<<"$existing" > "$tmp_file"
  mv -f "$tmp_file" "$REGISTRY_FILE"
  chmod 0600 "$REGISTRY_FILE"
}

set_active_target_only() {
  local target_value="$1"
  require_jq
  install -d -m 0700 "$DESK_HOME"
  local existing='{"activeTarget":"local","hosts":[]}'
  if [ -f "$REGISTRY_FILE" ]; then
    existing=$(cat "$REGISTRY_FILE")
  fi
  if [ "$target_value" != "local" ]; then
    if ! jq -e --arg id "$target_value" '(.hosts // []) | any(.id == $id)' <<<"$existing" >/dev/null; then
      echo "FAIL: profile '$target_value' is not registered in $REGISTRY_FILE" >&2
      exit 1
    fi
  fi
  local tmp_file
  tmp_file=$(mktemp "${DESK_HOME}/.cloud-hosts.XXXXXX")
  chmod 0600 "$tmp_file"
  jq --arg target "$target_value" '.activeTarget = $target | .hosts = (.hosts // [])' <<<"$existing" > "$tmp_file"
  mv -f "$tmp_file" "$REGISTRY_FILE"
  chmod 0600 "$REGISTRY_FILE"
}

case "$SUBCMD" in
  register)
    if [ -z "$DESTINATION" ]; then
      echo "FAIL: register requires --destination <user@host>" >&2
      exit 2
    fi
    write_registry_entry "$DESTINATION" "$SSH_KEY_OVERRIDE" "$ACTIVATE"
    echo "Registered cloud profile '$PROFILE_ID' ($DESTINATION) in $REGISTRY_FILE"
    exit 0
    ;;
  use-cloud)
    set_active_target_only "$PROFILE_ID"
    echo "Set activeTarget='$PROFILE_ID' in $REGISTRY_FILE"
    exit 0
    ;;
  use-local)
    set_active_target_only "local"
    echo "Set activeTarget='local' in $REGISTRY_FILE"
    exit 0
    ;;
  start)
    resolve_project
    if [ "$DRY_RUN" -eq 1 ]; then
      echo "[dry-run] gcloud compute instances start $INSTANCE_NAME --project=$PROJECT --zone=$ZONE"
      exit 0
    fi
    gcloud compute instances start "$INSTANCE_NAME" --project="$PROJECT" --zone="$ZONE"
    exit 0
    ;;
  stop)
    resolve_project
    if [ "$DRY_RUN" -eq 1 ]; then
      echo "[dry-run] gcloud compute instances stop $INSTANCE_NAME --project=$PROJECT --zone=$ZONE"
      exit 0
    fi
    gcloud compute instances stop "$INSTANCE_NAME" --project="$PROJECT" --zone="$ZONE"
    exit 0
    ;;
  status)
    resolve_project
    if [ "$DRY_RUN" -eq 1 ]; then
      echo "[dry-run] gcloud compute instances describe $INSTANCE_NAME --project=$PROJECT --zone=$ZONE --format=json"
      exit 0
    fi
    VM_STATUS=$(gcloud compute instances describe "$INSTANCE_NAME" \
      --project="$PROJECT" \
      --zone="$ZONE" \
      --format="value(status)" 2>/dev/null || echo "NOT_FOUND")
    echo "GCP VM: project=$PROJECT zone=$ZONE instance=$INSTANCE_NAME status=$VM_STATUS"
    if [ -f "$REGISTRY_FILE" ]; then
      echo "Registry ($REGISTRY_FILE):"
      jq --arg id "$PROFILE_ID" '{activeTarget: .activeTarget, profile: ((.hosts // []) | map(select(.id == $id)) | .[0])}' "$REGISTRY_FILE"
    else
      echo "Registry: $REGISTRY_FILE (not created yet)"
    fi
    exit 0
    ;;
esac

resolve_project

if [ "$DRY_RUN" -eq 1 ]; then
  cat <<EOF
[dry-run] End-to-end GCP Seoul Cloud Host setup (profile=${PROFILE_ID}, project=${PROJECT}, zone=${ZONE}):
  1. Generate dedicated SSH keys in ${HOST_KEY_DIR} (0700 dir, 0600 attach + cli keys)
  2. Create or reuse /data disk (${DATA_DISK_NAME}) and VM (${INSTANCE_NAME}, ${MACHINE_TYPE}, --no-service-account --no-scopes):
     bash ${SCRIPT_DIR}/create-vm.sh --project ${PROJECT} --zone ${ZONE} --instance ${INSTANCE_NAME} --machine-type ${MACHINE_TYPE} --network ${NETWORK} --tag ${NETWORK_TAG}
  3. Attach daily(7d) + weekly(4w) encrypted snapshot schedules to ${DATA_DISK_NAME}:
     bash ${SCRIPT_DIR}/snapshot-schedule.sh --project ${PROJECT} --region ${REGION} --zone ${ZONE} --disk ${DATA_DISK_NAME}
  4. Apply temporary IAP-only TCP:22 rule (${IAP_RULE_NAME}, source=${IAP_SOURCE_CIDR}, priority=${IAP_PRIORITY}) for zero-public-IP bootstrap
  5. Package local server-rs + deploy/vm + migrations + pinned agentflow-core (${AF_CORE_SHA}) without credentials and upload via --tunnel-through-iap
  6. Build /usr/local/bin/{af,af-desk-server,af-desk-host}, format /dev/disk/by-id/google-${DEVICE_NAME}, install /etc/ssh/authorized_keys.d/afdesk, run provision.sh --init-binding, resume host, and join Tailscale
  7. Delete ${IAP_RULE_NAME} and enforce permanent zero-ingress VPC firewall:
     bash ${SCRIPT_DIR}/firewall-zero-ingress.sh --project ${PROJECT} --network ${NETWORK} --tag ${NETWORK_TAG} --include-ipv6
  8. Register cloud host profile '${PROFILE_ID}' in ${REGISTRY_FILE} (activate=${ACTIVATE})
EOF
  exit 0
fi

require_jq
if ! command -v gcloud >/dev/null 2>&1; then
  echo "FAIL: gcloud CLI not found" >&2
  exit 1
fi

ensure_local_keys
ATTACH_PUB=$(cat "${ATTACH_KEY_PATH}.pub")
CLI_PUB=$(cat "${CLI_KEY_PATH}.pub")

gcloud services enable compute.googleapis.com iap.googleapis.com --project="$PROJECT" >/dev/null

EXISTING_STATUS=$(gcloud compute instances describe "$INSTANCE_NAME" \
  --project="$PROJECT" \
  --zone="$ZONE" \
  --format="value(status)" 2>/dev/null || true)

if [ -z "$EXISTING_STATUS" ]; then
  EXISTING_DISK=$(gcloud compute disks describe "$DATA_DISK_NAME" \
    --project="$PROJECT" \
    --zone="$ZONE" \
    --format="value(name)" 2>/dev/null || true)
  CREATE_EXTRA=()
  if [ -n "$EXISTING_DISK" ]; then
    CREATE_EXTRA+=(--existing-data-disk)
  fi
  bash "$SCRIPT_DIR/create-vm.sh" \
    --project "$PROJECT" \
    --zone "$ZONE" \
    --instance "$INSTANCE_NAME" \
    --machine-type "$MACHINE_TYPE" \
    --network "$NETWORK" \
    --tag "$NETWORK_TAG" \
    "${CREATE_EXTRA[@]}"
elif [ "$EXISTING_STATUS" != "RUNNING" ]; then
  gcloud compute instances start "$INSTANCE_NAME" --project="$PROJECT" --zone="$ZONE"
fi

if [ "$SKIP_SNAPSHOT_SCHEDULE" -eq 0 ]; then
  bash "$SCRIPT_DIR/snapshot-schedule.sh" \
    --project "$PROJECT" \
    --region "$REGION" \
    --zone "$ZONE" \
    --disk "$DATA_DISK_NAME"
fi

remove_iap_rule() {
  if [ "$KEEP_IAP_BOOTSTRAP_RULE" -eq 0 ]; then
    gcloud compute firewall-rules delete "$IAP_RULE_NAME" \
      --project="$PROJECT" \
      --quiet >/dev/null 2>&1 || true
  fi
}

STAGE_DIR=$(mktemp -d)
cleanup_up() {
  rm -rf "$STAGE_DIR"
}
trap cleanup_up EXIT

if gcloud compute firewall-rules describe "$IAP_RULE_NAME" --project="$PROJECT" >/dev/null 2>&1; then
  gcloud compute firewall-rules update "$IAP_RULE_NAME" \
    --project="$PROJECT" \
    --priority="$IAP_PRIORITY" \
    --source-ranges="$IAP_SOURCE_CIDR" \
    --rules="tcp:22" \
    --target-tags="$NETWORK_TAG" >/dev/null
else
  gcloud compute firewall-rules create "$IAP_RULE_NAME" \
    --project="$PROJECT" \
    --network="$NETWORK" \
    --direction=INGRESS \
    --priority="$IAP_PRIORITY" \
    --action=ALLOW \
    --rules="tcp:22" \
    --source-ranges="$IAP_SOURCE_CIDR" \
    --target-tags="$NETWORK_TAG" \
    --description="Temporary IAP-only SSH bootstrap for AgentFlow Desk" >/dev/null
fi

echo "Waiting for IAP SSH connectivity to $INSTANCE_NAME ($ZONE)..."
IAP_READY=0
for _ in $(seq 1 30); do
  if gcloud compute ssh "$INSTANCE_NAME" \
    --project="$PROJECT" \
    --zone="$ZONE" \
    --tunnel-through-iap \
    --quiet \
    --ssh-flag="-o ConnectTimeout=8" \
    --command="sudo nft delete table inet afdesk_filter >/dev/null 2>&1 || true; echo READY" >/dev/null 2>&1; then
    IAP_READY=1
    break
  fi
  sleep 4
done
if [ "$IAP_READY" -ne 1 ]; then
  echo "FAIL: timed out waiting for IAP SSH on $INSTANCE_NAME" >&2
  exit 1
fi

echo "Packaging clean source bundle on operator workstation (zero credentials)..."
BUNDLE_ROOT="$STAGE_DIR/bundle"
mkdir -p "$BUNDLE_ROOT/vm" "$BUNDLE_ROOT/vm/migrations" "$BUNDLE_ROOT/desk"

cp -a "$VM_DIR/." "$BUNDLE_ROOT/vm/"
cp -a "$REPO_ROOT/server-rs/crates/af-desk-db/migrations/." "$BUNDLE_ROOT/vm/migrations/"

tar -C "$REPO_ROOT" \
  --exclude='server-rs/target' \
  --exclude='.git' \
  -cf - server-rs | tar -C "$BUNDLE_ROOT/desk" -xf -

if [ -d "$REPO_ROOT/app/apps/web/dist" ]; then
  mkdir -p "$BUNDLE_ROOT/vm/web-dist"
  cp -a "$REPO_ROOT/app/apps/web/dist/." "$BUNDLE_ROOT/vm/web-dist/"
fi

RESOLVED_CORE_DIR=""
if [ -n "$CORE_SOURCE_DIR" ] && [ -d "$CORE_SOURCE_DIR/.git" ]; then
  RESOLVED_CORE_DIR="$CORE_SOURCE_DIR"
elif [ -d "$REPO_ROOT/../agentflow-core/.git" ]; then
  RESOLVED_CORE_DIR="$REPO_ROOT/../agentflow-core"
fi

mkdir -p "$BUNDLE_ROOT/af-core"
if [ -n "$RESOLVED_CORE_DIR" ] && git -C "$RESOLVED_CORE_DIR" cat-file -e "${AF_CORE_SHA}^{commit}" 2>/dev/null; then
  git -C "$RESOLVED_CORE_DIR" archive "$AF_CORE_SHA" | tar -C "$BUNDLE_ROOT/af-core" -xf -
else
  git clone --quiet "$AF_CORE_REPO" "$STAGE_DIR/core-clone"
  git -C "$STAGE_DIR/core-clone" archive "$AF_CORE_SHA" | tar -C "$BUNDLE_ROOT/af-core" -xf -
fi

cat > "$BUNDLE_ROOT/authorized_keys.afdesk" <<EOF
restrict,port-forwarding,permitopen="127.0.0.1:${ATTACH_PORT}",command="/usr/local/bin/af-desk-host session issue --scope desktop:attach --json" ${ATTACH_PUB}
no-port-forwarding,no-agent-forwarding,no-X11-forwarding ${CLI_PUB}
EOF

BUNDLE_TAR="$STAGE_DIR/afdesk-bootstrap.tar.gz"
tar -C "$BUNDLE_ROOT" -czf "$BUNDLE_TAR" .

echo "Uploading source bundle to $INSTANCE_NAME over IAP..."
gcloud compute scp "$BUNDLE_TAR" "${INSTANCE_NAME}:/tmp/afdesk-bootstrap.tar.gz" \
  --project="$PROJECT" \
  --zone="$ZONE" \
  --tunnel-through-iap \
  --quiet

echo "Building and provisioning pure-Rust AgentFlow Desk on $INSTANCE_NAME..."
TAILSCALE_AUTHKEY_VAL="${AFDESK_TAILSCALE_AUTHKEY:-}"

gcloud compute ssh "$INSTANCE_NAME" \
  --project="$PROJECT" \
  --zone="$ZONE" \
  --tunnel-through-iap \
  --quiet \
  --command="sudo env DEVICE_NAME='${DEVICE_NAME}' RUST_VERSION='${RUST_VERSION}' TS_KEY='${TAILSCALE_AUTHKEY_VAL}' bash -s" <<'REMOTE_EOF'
set -euo pipefail
umask 0022

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq \
  build-essential pkg-config libssl-dev libsqlite3-dev \
  curl git jq nftables ca-certificates openssh-server

if ! command -v tailscale >/dev/null 2>&1; then
  curl -fsSL https://tailscale.com/install.sh | sh
fi
systemctl enable --now tailscaled >/dev/null 2>&1 || true

WORK="/tmp/afdesk-build"
rm -rf "$WORK"
mkdir -p "$WORK"
tar -C "$WORK" -xzf /tmp/afdesk-bootstrap.tar.gz
rm -f /tmp/afdesk-bootstrap.tar.gz

export RUSTUP_HOME="/root/.rustup"
export CARGO_HOME="/root/.cargo"
if [ ! -x "/root/.cargo/bin/cargo" ]; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST_VERSION"
fi
export PATH="/root/.cargo/bin:/usr/local/bin:/usr/bin:/bin"
rustup toolchain install "$RUST_VERSION" --profile minimal >/dev/null

if [ ! -x /usr/local/bin/af ]; then
  cargo build --release --locked --manifest-path "$WORK/af-core/Cargo.toml" -p af-cli --bin af
  install -m 0755 -o root -g root "$WORK/af-core/target/release/af" /usr/local/bin/af
fi

cargo build --release --locked --manifest-path "$WORK/desk/server-rs/Cargo.toml" \
  -p af-desk-server --bin af-desk-server --bin af-desk-host
install -m 0755 -o root -g root "$WORK/desk/server-rs/target/release/af-desk-server" /usr/local/bin/af-desk-server
install -m 0755 -o root -g root "$WORK/desk/server-rs/target/release/af-desk-host" /usr/local/bin/af-desk-host

DATA_DEV="/dev/disk/by-id/google-${DEVICE_NAME}"
if [ ! -b "$DATA_DEV" ]; then
  echo "FAIL: data disk $DATA_DEV not attached" >&2
  exit 1
fi
if ! blkid "$DATA_DEV" >/dev/null 2>&1; then
  mkfs.ext4 -F -L afdesk-data "$DATA_DEV"
fi

install -d -m 0755 -o root -g root /etc/ssh/authorized_keys.d
install -m 0644 -o root -g root "$WORK/authorized_keys.afdesk" /etc/ssh/authorized_keys.d/afdesk

bash "$WORK/vm/provision.sh" --init-binding --data-device "$DATA_DEV"
if [ "$(/usr/local/sbin/afdesk-hostctl status | awk -F= '/^mode=/{print $2}')" = "boot-hold" ]; then
  /usr/local/sbin/afdesk-hostctl resume
fi

rm -rf "$WORK"

if [ -n "${TS_KEY:-}" ]; then
  tailscale up --auth-key="$TS_KEY" --ssh=false
fi
REMOTE_EOF

TS_IP=$(gcloud compute ssh "$INSTANCE_NAME" \
  --project="$PROJECT" \
  --zone="$ZONE" \
  --tunnel-through-iap \
  --quiet \
  --command="sudo nft delete table inet afdesk_filter >/dev/null 2>&1 || true; tailscale ip -4 2>/dev/null | head -n 1 || true" | tr -d '\r\n')

if [ -z "$TS_IP" ]; then
  echo "Tailscale login required on $INSTANCE_NAME. Generating one-time Tailscale auth URL..."
  gcloud compute ssh "$INSTANCE_NAME" \
    --project="$PROJECT" \
    --zone="$ZONE" \
    --tunnel-through-iap \
    --quiet \
    --command="sudo tailscale up --ssh=false --qr=false"
  TS_IP=$(gcloud compute ssh "$INSTANCE_NAME" \
    --project="$PROJECT" \
    --zone="$ZONE" \
    --tunnel-through-iap \
    --quiet \
    --command="tailscale ip -4 | head -n 1" | tr -d '\r\n')
fi

gcloud compute ssh "$INSTANCE_NAME" \
  --project="$PROJECT" \
  --zone="$ZONE" \
  --tunnel-through-iap \
  --quiet \
  --command="sudo nft -f /etc/nftables.d/afdesk-filter.nft && sudo /opt/afdesk/gcp/backup-status.sh --check-vm-no-gcp-creds --check-metadata && sudo /opt/afdesk/provision.sh --check && sudo /opt/afdesk/check-sockets.sh"

if [ -n "$TS_IP" ] && [ "$KEEP_IAP_BOOTSTRAP_RULE" -eq 0 ]; then
  remove_iap_rule
  bash "$SCRIPT_DIR/firewall-zero-ingress.sh" \
    --project "$PROJECT" \
    --network "$NETWORK" \
    --tag "$NETWORK_TAG" \
    --include-ipv6
fi

FINAL_DEST="afdesk@${TS_IP}"
write_registry_entry "$FINAL_DEST" "$ATTACH_KEY_PATH" "$ACTIVATE"

cat <<EOF

Cloud Host Ready:
  Profile ID   : ${PROFILE_ID}
  Label        : ${LABEL}
  Destination  : ${FINAL_DEST}
  Attach Key   : ${ATTACH_KEY_PATH}
  Registry     : ${REGISTRY_FILE}
  GCP VM       : ${PROJECT} / ${ZONE} / ${INSTANCE_NAME}

Select '${LABEL}' in the AgentFlow Desk header switcher (로컬 / 클라우드) to attach.
When idle, stop compute billing with:
  deploy/vm/gcp/cloud-host.sh stop --project ${PROJECT} --zone ${ZONE} --instance ${INSTANCE_NAME}
EOF
