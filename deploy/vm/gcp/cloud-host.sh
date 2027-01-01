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
TAG_EXPLICIT=0
DEVICE_NAME="afdesk-data"
DATA_DISK_NAME=""
DATA_DISK_SIZE=""
BOOT_DISK_SIZE=""
ATTACH_PORT="$AFDESK_ATTACH_PORT"
DESK_HOME="${AFDESK_LOCAL_HOME:-${HOME}/.agentflow-desk}"
DESTINATION=""
SSH_KEY_OVERRIDE=""
CORE_SOURCE_DIR="${AF_CORE_SOURCE_DIR:-}"
ACTIVATE=0
SKIP_SNAPSHOT_SCHEDULE=0
INIT_LAYOUT=0
DRY_RUN=0

IAP_RULE_NAME="afdesk-bootstrap-iap-ssh"
IAP_SOURCE_CIDR="35.235.240.0/20"
IAP_PRIORITY="90"

usage() {
  cat <<'EOF'
Usage:
  cloud-host.sh up [options]
  cloud-host.sh deploy [--init-layout] [options]
  cloud-host.sh register --destination <user@host> [options]
  cloud-host.sh start [options]
  cloud-host.sh stop [options]
  cloud-host.sh status [options]
  cloud-host.sh use-cloud [--id <profile-id>] [--desk-home <path>]
  cloud-host.sh use-local [--desk-home <path>]

Commands:
  up         Provision/reuse GCP Seoul VM, bootstrap pure-Rust Nara
             headless server + Tailscale, enforce zero public ingress, and
             register the cloud profile for the desktop app target switcher.
  deploy     Build this main commit on the VM and hand it to afdesk-hostctl deploy.
             Opens the temporary IAP SSH rule and removes it at the end. Exit code:
             0 confirmed, 1 refused or cancelled, 3 returned to the previous
             release, 4 halted, 5 confirmed but the firewall rule could not be
             deleted or checked: delete it by hand.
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
  --data-disk-size <size>  Data disk size for create-vm.sh (optional)
  --boot-disk-size <size>  Boot disk size for create-vm.sh (optional)
  --network <name>         VPC network (default: default)
  --tag <network-tag>      Target network tag (default: afdesk-vm, or <instance> for custom --instance)
  --desk-home <path>       Local Nara home (default: ~/.agentflow-desk)
  --destination <target>   SSH destination (e.g. afdesk@100.x.y.z) for register
  --ssh-key <path>         SSH attach private key path override
  --attach-port <port>     Remote ssh-attach port (default: 4327)
  --core-dir <path>        Local agentflow-core git checkout at AF_CORE_SHA
  --activate               Set activeTarget to this profile after up/register
  --init-layout            deploy: run provision.sh first to move an older VM to the release layout
  --skip-snapshots         Skip snapshot-schedule.sh attachment during up
  --dry-run                Print planned actions without calling gcloud or mutating VM
  -h, --help               Show this help
EOF
}

case "$SUBCMD" in
  up|deploy|register|start|stop|status|use-cloud|use-local) ;;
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

validate_disk_size() {
  local flag="$1"
  local value="$2"
  if ! printf '%s' "$value" | grep -Eq '^[1-9][0-9]*(GB|TB)$'; then
    echo "FAIL: invalid ${flag} '${value}' (expected positive integer followed by GB or TB)" >&2
    exit 2
  fi
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --id) shift; PROFILE_ID="${1:-}" ;;
    --label) shift; LABEL="${1:-}" ;;
    --project) shift; PROJECT="${1:-}" ;;
    --zone) shift; ZONE="${1:-}" ;;
    --instance) shift; INSTANCE_NAME="${1:-}" ;;
    --machine-type) shift; MACHINE_TYPE="${1:-}" ;;
    --data-disk-size)
      shift
      DATA_DISK_SIZE="${1:-}"
      validate_disk_size "--data-disk-size" "$DATA_DISK_SIZE"
      ;;
    --boot-disk-size)
      shift
      BOOT_DISK_SIZE="${1:-}"
      validate_disk_size "--boot-disk-size" "$BOOT_DISK_SIZE"
      ;;
    --network) shift; NETWORK="${1:-}" ;;
    --tag) shift; NETWORK_TAG="${1:-}"; TAG_EXPLICIT=1 ;;
    --desk-home) shift; DESK_HOME="${1:-}" ;;
    --destination) shift; DESTINATION="${1:-}" ;;
    --ssh-key) shift; SSH_KEY_OVERRIDE="${1:-}" ;;
    --attach-port) shift; ATTACH_PORT="${1:-}" ;;
    --core-dir) shift; CORE_SOURCE_DIR="${1:-}" ;;
    --activate) ACTIVATE=1 ;;
    --skip-snapshots) SKIP_SNAPSHOT_SCHEDULE=1 ;;
    --init-layout) INIT_LAYOUT=1 ;;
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
if [ "$INSTANCE_NAME" != "afdesk-vm" ] && [ "$TAG_EXPLICIT" -eq 0 ]; then
  NETWORK_TAG="$INSTANCE_NAME"
fi
if [ "$INSTANCE_NAME" = "afdesk-vm" ]; then
  IAP_RULE_NAME="afdesk-bootstrap-iap-ssh"
else
  if command -v sha256sum >/dev/null 2>&1; then
    IAP_HASH=$(printf '%s' "$INSTANCE_NAME" | sha256sum | cut -c1-8)
  else
    IAP_HASH=$(printf '%s' "$INSTANCE_NAME" | shasum -a 256 | cut -c1-8)
  fi
  IAP_SHORT=$(printf '%s' "$INSTANCE_NAME" | tr '[:upper:]' '[:lower:]' | sed -E 's/[^a-z0-9-]+/-/g; s/^-+//; s/-+$//' | cut -c1-42 | sed -E 's/-+$//')
  if [ -z "$IAP_SHORT" ]; then
    IAP_SHORT="vm"
  fi
  IAP_RULE_NAME="afdesk-iap-${IAP_SHORT}-${IAP_HASH}"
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

STAGE_DIR=""
IAP_CREATED=0
RELEASE_SHA=""
BUILD_NUMBER=0
RELEASE_VERSION=""

remove_iap_rule() {
  if [ "$IAP_CREATED" -eq 1 ]; then
    gcloud compute firewall-rules delete "$IAP_RULE_NAME" --project="$PROJECT" --quiet || return 1
    IAP_CREATED=0
  fi
}

cleanup_remote_session() {
  local code=$?
  [ -z "$STAGE_DIR" ] || rm -rf "$STAGE_DIR"
  if ! remove_iap_rule; then
    echo "FAIL: $IAP_RULE_NAME was not deleted; delete it by hand" >&2
    [ "$code" -ne 0 ] || code=1
  fi
  exit "$code"
}

open_iap_session() {
  STAGE_DIR=$(mktemp -d)
  trap cleanup_remote_session EXIT
  gcloud compute firewall-rules create "$IAP_RULE_NAME" \
    --project="$PROJECT" --network="$NETWORK" --direction=INGRESS \
    --priority="$IAP_PRIORITY" --action=ALLOW --rules="tcp:22" \
    --source-ranges="$IAP_SOURCE_CIDR" --target-tags="$NETWORK_TAG" \
    --description="Temporary IAP-only SSH bootstrap for Nara" >/dev/null
  IAP_CREATED=1

  echo "Waiting for IAP SSH connectivity to $INSTANCE_NAME ($ZONE)..."
  for _ in $(seq 1 30); do
    if gcloud compute ssh "$INSTANCE_NAME" \
      --project="$PROJECT" \
      --zone="$ZONE" \
      --tunnel-through-iap \
      --quiet \
      --ssh-flag="-o ConnectTimeout=8" \
      --command="sudo -n true" </dev/null; then
      return 0
    fi
    sleep 4
  done
  echo "FAIL: timed out waiting for IAP SSH on $INSTANCE_NAME" >&2
  exit 1
}

package_desk_source() {
  mkdir -p "$BUNDLE_ROOT/vm" "$BUNDLE_ROOT/desk"
  git -C "$REPO_ROOT" archive HEAD .cargo server-rs skills design/tokens | tar -C "$BUNDLE_ROOT/desk" -xf -
  git -C "$REPO_ROOT" ls-files -z -- deploy/vm | COPYFILE_DISABLE=1 tar -C "$REPO_ROOT" --null -T - -cf - |
    tar -C "$BUNDLE_ROOT/vm" --strip-components=2 -xf -
}

upload_bundle() {
  local bundle="$STAGE_DIR/$1"
  COPYFILE_DISABLE=1 tar -C "$BUNDLE_ROOT" -czf "$bundle" .
  echo "Uploading source bundle to $INSTANCE_NAME over IAP..."
  gcloud compute scp "$bundle" "${INSTANCE_NAME}:$1" \
    --project="$PROJECT" \
    --zone="$ZONE" \
    --tunnel-through-iap \
    --quiet
}

read_release_identity() {
  local head
  head=$(git -C "$REPO_ROOT" rev-parse HEAD)
  RELEASE_VERSION=$(git -C "$REPO_ROOT" show HEAD:server-rs/crates/af-desk-server/src/config.rs |
    sed -n 's/^pub const DEFAULT_VERSION: &str = "\(.*\)";$/\1/p')
  if [ -z "$RELEASE_VERSION" ]; then
    echo "FAIL: cannot read DEFAULT_VERSION at HEAD" >&2
    exit 1
  fi
  if [ "$(git -C "$REPO_ROOT" rev-parse --is-shallow-repository)" = "false" ] &&
    [ -n "$(git -C "$REPO_ROOT" rev-list --first-parent origin/main 2>/dev/null | grep -x "$head")" ]; then
    RELEASE_SHA="$head"
    BUILD_NUMBER=$(git -C "$REPO_ROOT" rev-list --count --first-parent "$head")
  fi
}

remote_desk_build() {
  cat <<'REMOTE_EOF'
export RUSTUP_HOME="/root/.rustup"
export CARGO_HOME="/root/.cargo"
if [ ! -x "/root/.cargo/bin/cargo" ]; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST_VERSION"
fi
export PATH="/root/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
export CARGO_TARGET_DIR=/var/cache/afdesk/target
export CARGO_PROFILE_DIST_LTO=false CARGO_PROFILE_DIST_CODEGEN_UNITS=16
rustup toolchain install "$RUST_VERSION" --profile minimal >/dev/null

(cd "$WORK/desk" && cargo +"$RUST_VERSION" build --profile dist --locked --manifest-path server-rs/Cargo.toml \
  -p af-desk-server --bin af-desk-server --bin af-desk-host)
RELEASE_BUNDLE_SHA=$(python3 -I "$WORK/vm/afdesk-release.py" pack \
  --server "$CARGO_TARGET_DIR/dist/af-desk-server" \
  --host-cli "$CARGO_TARGET_DIR/dist/af-desk-host" \
  --migrations "$WORK/desk/server-rs/crates/af-desk-db/migrations" \
  --version "$RELEASE_VERSION" --git-sha "$RELEASE_SHA" --build-number "$BUILD_NUMBER" \
  --tree "$WORK/release" --bundle "$WORK/release.tar.gz")
REMOTE_EOF
}

if [ "$SUBCMD" = "deploy" ]; then
  if [ "$DRY_RUN" -eq 1 ]; then
    cat <<EOF
[dry-run] Deploy the Nara server at HEAD to ${INSTANCE_NAME} (project=${PROJECT}, zone=${ZONE}):
  1. Require HEAD to be a first-parent commit of origin/main
  2. Apply temporary IAP-only TCP:22 rule (${IAP_RULE_NAME}, source=${IAP_SOURCE_CIDR}, priority=${IAP_PRIORITY})
  3. Upload server-rs + deploy/vm, build on the VM and pack one release bundle (init-layout=${INIT_LAYOUT})
  4. Run afdesk-hostctl deploy --release <bundle> --sha256 <hex>
  5. Delete ${IAP_RULE_NAME} and audit zero ingress:
     bash ${SCRIPT_DIR}/firewall-zero-ingress.sh --check --project ${PROJECT} --network ${NETWORK} --tag ${NETWORK_TAG} --include-ipv6
EOF
    exit 0
  fi
  read_release_identity
  if [ -z "$RELEASE_SHA" ]; then
    echo "FAIL: deploy needs a full clone whose HEAD is a first-parent commit of origin/main" >&2
    exit 1
  fi
  if ! command -v gcloud >/dev/null 2>&1; then
    echo "FAIL: gcloud CLI not found" >&2
    exit 1
  fi
  open_iap_session
  BUNDLE_ROOT="$STAGE_DIR/bundle"
  package_desk_source
  upload_bundle afdesk-deploy.tar.gz
  echo "Building ${RELEASE_VERSION} (${RELEASE_SHA}) on $INSTANCE_NAME and deploying it..."
  DEPLOY_CODE=0
  {
    cat <<'REMOTE_EOF'
set -euo pipefail
{
umask 0022
WORK=$(mktemp -d /var/tmp/afdesk-build.XXXXXXXX)
trap 'rm -rf "$WORK"' EXIT
tar -C "$WORK" -xzf afdesk-deploy.tar.gz
rm -f afdesk-deploy.tar.gz
REMOTE_EOF
    remote_desk_build
    cat <<'REMOTE_EOF'
if [ "$INIT_LAYOUT" = 1 ]; then
  bash "$WORK/vm/provision.sh" --gcp-iap-ssh
fi
/usr/local/sbin/afdesk-hostctl deploy --release "$WORK/release.tar.gz" --sha256 "$RELEASE_BUNDLE_SHA"
} </dev/null
REMOTE_EOF
  } | gcloud compute ssh "$INSTANCE_NAME" \
    --project="$PROJECT" --zone="$ZONE" --tunnel-through-iap --quiet \
    --command="sudo env RUST_VERSION='${RUST_VERSION}' RELEASE_VERSION='${RELEASE_VERSION}' RELEASE_SHA='${RELEASE_SHA}' BUILD_NUMBER=$BUILD_NUMBER INIT_LAYOUT=$INIT_LAYOUT bash -s" ||
    DEPLOY_CODE=$?
  echo "afdesk-hostctl deploy exit code: $DEPLOY_CODE"
  FIREWALL_CLOSED=1
  remove_iap_rule || FIREWALL_CLOSED=0
  bash "$SCRIPT_DIR/firewall-zero-ingress.sh" --check --project "$PROJECT" --network "$NETWORK" --tag "$NETWORK_TAG" --include-ipv6 ||
    FIREWALL_CLOSED=0
  if [ "$FIREWALL_CLOSED" -eq 0 ]; then
    echo "FAIL: cannot prove that $IAP_RULE_NAME is gone; delete it by hand and run firewall-zero-ingress.sh --check" >&2
    [ "$DEPLOY_CODE" -ne 0 ] || DEPLOY_CODE=5
  fi
  exit "$DEPLOY_CODE"
fi

if [ "$DRY_RUN" -eq 1 ]; then
  DRY_CREATE_CMD="bash ${SCRIPT_DIR}/create-vm.sh --project ${PROJECT} --zone ${ZONE} --instance ${INSTANCE_NAME} --machine-type ${MACHINE_TYPE} --network ${NETWORK} --tag ${NETWORK_TAG}"
  if [ -n "$DATA_DISK_SIZE" ]; then
    DRY_CREATE_CMD="${DRY_CREATE_CMD} --data-disk-size ${DATA_DISK_SIZE}"
  fi
  if [ -n "$BOOT_DISK_SIZE" ]; then
    DRY_CREATE_CMD="${DRY_CREATE_CMD} --boot-disk-size ${BOOT_DISK_SIZE}"
  fi
  cat <<EOF
[dry-run] End-to-end GCP Seoul Cloud Host setup (profile=${PROFILE_ID}, project=${PROJECT}, zone=${ZONE}):
  1. Generate dedicated SSH keys in ${HOST_KEY_DIR} (0700 dir, 0600 attach + cli keys)
  2. Create or reuse /data disk (${DATA_DISK_NAME}) and VM (${INSTANCE_NAME}, ${MACHINE_TYPE}, --no-service-account --no-scopes):
     ${DRY_CREATE_CMD}
  3. Attach one daily encrypted snapshot schedule (28-day retention) to ${DATA_DISK_NAME}:
     bash ${SCRIPT_DIR}/snapshot-schedule.sh --project ${PROJECT} --region ${REGION} --zone ${ZONE} --disk ${DATA_DISK_NAME}
  4. Apply temporary IAP-only TCP:22 rule (${IAP_RULE_NAME}, source=${IAP_SOURCE_CIDR}, priority=${IAP_PRIORITY}) without public SSH
  5. Package local server-rs + deploy/vm + migrations + pinned agentflow-core (${AF_CORE_SHA}) without credentials and upload via --tunnel-through-iap
  6. Build af and the first Desk release (/opt/afdesk/releases, selected by /opt/afdesk/current), format /dev/disk/by-id/google-${DEVICE_NAME} only when newly created, install /etc/ssh/authorized_keys.d/afdesk, run provision.sh --gcp-iap-ssh (with --init-binding only when newly formatted or pending), resume host, and join Tailscale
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
bash "$SCRIPT_DIR/firewall-zero-ingress.sh" --project "$PROJECT" --network "$NETWORK" --tag "$NETWORK_TAG" --include-ipv6

EXISTING_STATUS=$(gcloud compute instances describe "$INSTANCE_NAME" \
  --project="$PROJECT" \
  --zone="$ZONE" \
  --format="value(status)" 2>/dev/null || true)

NEW_DATA_DISK=0
if [ -z "$EXISTING_STATUS" ]; then
  EXISTING_DISK=$(gcloud compute disks describe "$DATA_DISK_NAME" \
    --project="$PROJECT" \
    --zone="$ZONE" \
    --format="value(name)" 2>/dev/null || true)
  CREATE_EXTRA=()
  if [ -n "$EXISTING_DISK" ]; then
    CREATE_EXTRA+=(--existing-data-disk)
  else
    NEW_DATA_DISK=1
  fi
  if [ -n "$DATA_DISK_SIZE" ]; then
    CREATE_EXTRA+=(--data-disk-size "$DATA_DISK_SIZE")
  fi
  if [ -n "$BOOT_DISK_SIZE" ]; then
    CREATE_EXTRA+=(--boot-disk-size "$BOOT_DISK_SIZE")
  fi
  bash "$SCRIPT_DIR/create-vm.sh" \
    --project "$PROJECT" \
    --zone "$ZONE" \
    --instance "$INSTANCE_NAME" \
    --machine-type "$MACHINE_TYPE" \
    --network "$NETWORK" \
    --tag "$NETWORK_TAG" \
    ${CREATE_EXTRA[@]+"${CREATE_EXTRA[@]}"}
elif [ "$EXISTING_STATUS" != "RUNNING" ]; then
  gcloud compute instances start "$INSTANCE_NAME" --project="$PROJECT" --zone="$ZONE"
fi

gcloud compute instances describe "$INSTANCE_NAME" --project="$PROJECT" --zone="$ZONE" --format=json |
  jq -e --arg tag "$NETWORK_TAG" --arg network "$NETWORK" --arg disk "$DATA_DISK_NAME" --arg device "$DEVICE_NAME" '
    ((.serviceAccounts // []) | length == 0) and (.tags.items | index($tag) != null)
    and (.networkInterfaces | length == 1 and (.[0].network | endswith("/networks/" + $network)))
    and any(.disks[]; .deviceName == $device and (.boot | not) and (.source | endswith("/disks/" + $disk)))
  ' >/dev/null || { echo "FAIL: VM identity, credentials, network or disk mismatch" >&2; exit 1; }

if [ "$SKIP_SNAPSHOT_SCHEDULE" -eq 0 ]; then
  bash "$SCRIPT_DIR/snapshot-schedule.sh" \
    --project "$PROJECT" \
    --region "$REGION" \
    --zone "$ZONE" \
    --disk "$DATA_DISK_NAME"
fi

check_host() {
  ssh -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=15 \
    -i "$CLI_KEY_PATH" "$1" '/usr/local/bin/af-desk-host host status --json' |
    jq -e '.mode == "normal"' >/dev/null
}

if [ -n "$EXISTING_STATUS" ] && [ -f "$REGISTRY_FILE" ]; then
  REGISTERED_DEST=$(jq -r --arg id "$PROFILE_ID" --arg project "$PROJECT" --arg zone "$ZONE" --arg vm "$INSTANCE_NAME" '
    .hosts[]? | select(.id == $id and .gcpProject == $project and .region == $zone and .instanceName == $vm)
    | .destination' "$REGISTRY_FILE")
  if [[ "$REGISTERED_DEST" =~ ^afdesk@100\.[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    bash "$SCRIPT_DIR/firewall-zero-ingress.sh" --check --project "$PROJECT" --network "$NETWORK" --tag "$NETWORK_TAG" --include-ipv6
    check_host "$REGISTERED_DEST"
    if [ "$ACTIVATE" -eq 1 ]; then
      set_active_target_only "$PROFILE_ID"
    fi
    echo "Cloud Host Ready: $PROFILE_ID ($REGISTERED_DEST)"
    exit 0
  fi
fi

read_release_identity
open_iap_session

echo "Packaging clean source bundle on operator workstation (zero credentials)..."
BUNDLE_ROOT="$STAGE_DIR/bundle"
package_desk_source

RESOLVED_CORE_DIR=""
if [ -n "$CORE_SOURCE_DIR" ] && [ -d "$CORE_SOURCE_DIR/.git" ]; then
  RESOLVED_CORE_DIR="$CORE_SOURCE_DIR"
elif [ -d "$REPO_ROOT/../agentflow-core/.git" ]; then
  RESOLVED_CORE_DIR="$REPO_ROOT/../agentflow-core"
elif [ -d "$REPO_ROOT/../agentFlow/.git" ]; then
  RESOLVED_CORE_DIR="$REPO_ROOT/../agentFlow"
fi

mkdir -p "$BUNDLE_ROOT/af-core"
if git -C "$REPO_ROOT" cat-file -e "${AF_CORE_SHA}:core/Cargo.toml" 2>/dev/null; then
  git -C "$REPO_ROOT" archive "${AF_CORE_SHA}:core" | tar -C "$BUNDLE_ROOT/af-core" -xf -
elif git -C "$REPO_ROOT" cat-file -e "${AF_CORE_SHA}^{commit}" 2>/dev/null; then
  git -C "$REPO_ROOT" archive "$AF_CORE_SHA" | tar -C "$BUNDLE_ROOT/af-core" -xf -
elif [ -n "$RESOLVED_CORE_DIR" ] && git -C "$RESOLVED_CORE_DIR" cat-file -e "${AF_CORE_SHA}^{commit}" 2>/dev/null; then
  git -C "$RESOLVED_CORE_DIR" archive "$AF_CORE_SHA" | tar -C "$BUNDLE_ROOT/af-core" -xf -
else
  core_slug=${AF_CORE_REPO#https://github.com/}
  gh api "repos/${core_slug%.git}/tarball/$AF_CORE_SHA" | tar -C "$BUNDLE_ROOT/af-core" --strip-components=1 -xzf -
fi

cat > "$BUNDLE_ROOT/authorized_keys.afdesk" <<EOF
restrict,port-forwarding,permitopen="127.0.0.1:${ATTACH_PORT}",command="/usr/local/bin/af-desk-host session issue --scope desktop:attach --json" ${ATTACH_PUB}
no-port-forwarding,no-agent-forwarding,no-X11-forwarding ${CLI_PUB}
EOF

upload_bundle afdesk-bootstrap.tar.gz

echo "Building and provisioning pure-Rust Nara on $INSTANCE_NAME..."
{
  printf 'TS_KEY=%q\n' "${AFDESK_TAILSCALE_AUTHKEY:-}"
  cat <<'REMOTE_EOF'
set -euo pipefail
{
umask 0022

DATA_DEV="/dev/disk/by-id/google-${DEVICE_NAME}"
INIT_BINDING_PENDING="/var/lib/afdesk/init-binding-pending"
BINDING_FILE="/var/lib/afdesk/binding.json"
if [ "$NEW_DATA_DISK" = 1 ]; then
  if [ ! -b "$DATA_DEV" ]; then
    echo "FAIL: data disk $DATA_DEV not attached" >&2
    exit 1
  fi
  DISK_SERIAL=$(lsblk -ndo SERIAL "$DATA_DEV" 2>/dev/null | head -n 1 | tr -d ' \t\r\n' || true)
  if [ -z "$DISK_SERIAL" ]; then
    echo "FAIL: empty lsblk SERIAL for $DATA_DEV; refusing to record init-binding-pending" >&2
    exit 1
  fi
  if [ -r /proc/sys/kernel/random/uuid ]; then
    EXPECTED_UUID=$(tr -d ' \t\r\n' < /proc/sys/kernel/random/uuid)
  elif command -v uuidgen >/dev/null 2>&1; then
    EXPECTED_UUID=$(uuidgen | tr '[:upper:]' '[:lower:]' | tr -d ' \t\r\n')
  else
    EXPECTED_UUID=$(python3 -c 'import uuid; print(uuid.uuid4())')
  fi
  if [ -z "$EXPECTED_UUID" ]; then
    echo "FAIL: cannot generate filesystem UUID for $DATA_DEV" >&2
    exit 1
  fi
  install -d -m 0755 -o root -g root /var/lib/afdesk
  umask 0077
  printf 'serial=%s\nuuid=%s\n' "$DISK_SERIAL" "$EXPECTED_UUID" > "$INIT_BINDING_PENDING"
  chmod 0600 "$INIT_BINDING_PENDING"
  umask 0022
fi

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq \
  build-essential pkg-config libssl-dev libsqlite3-dev \
  curl git jq nftables ca-certificates openssh-server

if ! command -v tailscale >/dev/null 2>&1; then
  curl -fsSL https://tailscale.com/install.sh | sh
fi
systemctl enable --now tailscaled
if [ -n "$TS_KEY" ]; then
  tailscale up --auth-key=file:/dev/stdin --ssh=false <<<"$TS_KEY"
else
  tailscale up --ssh=false --qr=false --timeout=20m </dev/null &
  LOGIN_PID=$!
fi
unset TS_KEY

WORK=$(mktemp -d /var/tmp/afdesk-build.XXXXXXXX)
trap 'rm -rf "$WORK"' EXIT
tar -C "$WORK" -xzf afdesk-bootstrap.tar.gz
rm -f afdesk-bootstrap.tar.gz

REMOTE_EOF
  remote_desk_build
  cat <<'REMOTE_EOF'
cargo +"$RUST_VERSION" build --release --locked --manifest-path "$WORK/af-core/Cargo.toml" -p af-cli --bin af
if [ -n "${LOGIN_PID:-}" ]; then
  wait "$LOGIN_PID"
fi
TS_IP=$(tailscale ip -4)
install -m 0755 -o root -g root "$CARGO_TARGET_DIR"/release/af /usr/local/bin/

if [ ! -b "$DATA_DEV" ]; then
  echo "FAIL: data disk $DATA_DEV not attached" >&2
  exit 1
fi
if [ "$NEW_DATA_DISK" = 1 ]; then
  mkfs.ext4 -L afdesk-data -U "$EXPECTED_UUID" "$DATA_DEV" </dev/null
  DISK_UUID=$(blkid -p -s UUID -o value "$DATA_DEV" 2>/dev/null | head -n 1 | tr -d ' \t\r\n' || true)
  if [ "$DISK_UUID" != "$EXPECTED_UUID" ]; then
    echo "FAIL: formatted UUID ($DISK_UUID) does not match expected UUID ($EXPECTED_UUID) on $DATA_DEV" >&2
    exit 1
  fi
else
  BLKID_RC=0
  FS_TYPE=$(blkid -p -s TYPE -o value "$DATA_DEV" 2>/dev/null) || BLKID_RC=$?
  if [ "$BLKID_RC" -ne 0 ] && [ "$BLKID_RC" -ne 2 ]; then
    echo "FAIL: blkid failed on $DATA_DEV (rc=$BLKID_RC); refusing to format" >&2
    exit 1
  fi
  if [ "$FS_TYPE" != ext4 ]; then
    echo "FAIL: expected an ext4 filesystem on existing disk $DATA_DEV; refusing to format. If you confirm this disk is from an interrupted first setup, run 'sudo mkfs.ext4 -L afdesk-data -U <UUID> $DATA_DEV' (using the uuid in /var/lib/afdesk/init-binding-pending, or a new UUID recorded together with serial=<SERIAL> and uuid=<UUID> in /var/lib/afdesk/init-binding-pending with chmod 0600) before retrying." >&2
    exit 1
  fi
fi

install -d -m 0755 -o root -g root /etc/ssh/authorized_keys.d
install -m 0644 -o root -g root "$WORK/authorized_keys.afdesk" /etc/ssh/authorized_keys.d/afdesk

if [ ! -e /etc/xdg/systemd/user/afdesk-server.service ] && [ ! -e /etc/afdesk/git-credential ]; then
  install -D -m 0644 -o root -g root /dev/stdin /etc/systemd/user/afdesk-server.service.d/no-publish.conf <<'UNIT'
[Service]
UnsetEnvironment=CODEDEN_GIT_CREDENTIAL_FILE
UNIT
fi
ALLOW_INIT_BINDING=0
if [ -f "$INIT_BINDING_PENDING" ]; then
  PENDING_SERIAL=$(awk -F= '/^serial=/{print substr($0,8); exit}' "$INIT_BINDING_PENDING" | tr -d ' \t\r\n')
  PENDING_UUID=$(awk -F= '/^uuid=/{print substr($0,6); exit}' "$INIT_BINDING_PENDING" | tr -d ' \t\r\n')
  CUR_SERIAL=$(lsblk -ndo SERIAL "$DATA_DEV" 2>/dev/null | head -n 1 | tr -d ' \t\r\n' || true)
  CUR_UUID=$(blkid -p -s UUID -o value "$DATA_DEV" 2>/dev/null | head -n 1 | tr -d ' \t\r\n' || true)
  if [ -n "$PENDING_SERIAL" ] && [ -n "$PENDING_UUID" ] && [ -n "$CUR_SERIAL" ] && [ -n "$CUR_UUID" ] && \
     [ "$PENDING_SERIAL" = "$CUR_SERIAL" ] && [ "$PENDING_UUID" = "$CUR_UUID" ]; then
    ALLOW_INIT_BINDING=1
  else
    echo "WARN: $INIT_BINDING_PENDING (serial=$PENDING_SERIAL, uuid=$PENDING_UUID) does not strictly match $DATA_DEV (serial=$CUR_SERIAL, uuid=$CUR_UUID); skipping --init-binding" >&2
  fi
fi
PROVISION_ARGS=(--gcp-iap-ssh --data-device "$DATA_DEV" --first-release "$WORK/release")
if [ "$ALLOW_INIT_BINDING" = 1 ]; then
  PROVISION_ARGS+=(--init-binding)
fi
bash "$WORK/vm/provision.sh" "${PROVISION_ARGS[@]}"
if [ -f "$BINDING_FILE" ]; then
  rm -f "$INIT_BINDING_PENDING"
fi
HOST_MODE=$(/usr/local/sbin/afdesk-hostctl status | awk -F= '/^mode=/{print $2}')
if [ "$HOST_MODE" = "quarantine" ] || [ "$HOST_MODE" = "adopting" ]; then
  echo "FAIL: host is in $HOST_MODE mode (existing or restored data disk requires manual adoption). Complete: af-desk-host host adopt --original-retired <old-instance>, af hold --global --pause, af status --all --board, af-desk-host host adopt --commit, af-desk-host host resume, then rerun deploy/vm/gcp/cloud-host.sh up to finish af scope init and unit enablement" >&2
  exit 1
fi
if [ "$HOST_MODE" = "boot-hold" ]; then
  /usr/local/sbin/afdesk-hostctl resume
fi

/opt/afdesk/gcp/backup-status.sh --check-vm-no-gcp-creds --check-metadata
/opt/afdesk/provision.sh --check
if ! curl -fsS --retry 10 --retry-delay 1 --retry-connrefused --max-time 5 http://127.0.0.1:4317/api/health >/dev/null; then
  echo "FAIL: check journalctl --user -u afdesk-server.service as afdesk" >&2
  exit 1
fi
/opt/afdesk/check-sockets.sh
printf 'AFDESK_HOST %s %s\n' "$TS_IP" "$(cut -d' ' -f1-2 /etc/ssh/ssh_host_ed25519_key.pub)"
} </dev/null
REMOTE_EOF
} | gcloud compute ssh "$INSTANCE_NAME" \
  --project="$PROJECT" --zone="$ZONE" --tunnel-through-iap --quiet \
  --command="sudo env DEVICE_NAME='${DEVICE_NAME}' NEW_DATA_DISK=$NEW_DATA_DISK RUST_VERSION='${RUST_VERSION}' RELEASE_VERSION='${RELEASE_VERSION}' RELEASE_SHA='${RELEASE_SHA}' BUILD_NUMBER=$BUILD_NUMBER bash -s" |
  tee "$STAGE_DIR/provision.out"

remove_iap_rule
bash "$SCRIPT_DIR/firewall-zero-ingress.sh" --check --project "$PROJECT" --network "$NETWORK" --tag "$NETWORK_TAG" --include-ipv6
read -r TS_IP KEY_TYPE HOST_KEY < <(awk '$1=="AFDESK_HOST" {print $2,$3,$4}' "$STAGE_DIR/provision.out")
[[ "$TS_IP" =~ ^100\.[0-9]+\.[0-9]+\.[0-9]+$ && "$KEY_TYPE" == ssh-ed25519 && -n "$HOST_KEY" ]] || exit 1
FINAL_DEST="afdesk@${TS_IP}"
if ! ssh-keygen -F "$TS_IP" -f "$HOME/.ssh/known_hosts" >/dev/null 2>&1; then
  printf '%s %s %s\n' "$TS_IP" "$KEY_TYPE" "$HOST_KEY" >> "$HOME/.ssh/known_hosts"
fi
check_host "$FINAL_DEST"
write_registry_entry "$FINAL_DEST" "$ATTACH_KEY_PATH" "$ACTIVATE"

cat <<EOF

Cloud Host Ready:
  Profile ID   : ${PROFILE_ID}
  Label        : ${LABEL}
  Destination  : ${FINAL_DEST}
  Attach Key   : ${ATTACH_KEY_PATH}
  Registry     : ${REGISTRY_FILE}
  GCP VM       : ${PROJECT} / ${ZONE} / ${INSTANCE_NAME}

Select '${LABEL}' in the Nara header switcher (로컬 / 클라우드) to attach.
When idle, stop compute billing with:
  deploy/vm/gcp/cloud-host.sh stop --project ${PROJECT} --zone ${ZONE} --instance ${INSTANCE_NAME}
EOF
