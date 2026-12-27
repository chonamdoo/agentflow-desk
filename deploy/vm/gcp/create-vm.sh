#!/usr/bin/env bash
set -euo pipefail
umask 0022

PROJECT="${GCP_PROJECT:-}"
ZONE="asia-northeast3-a"
INSTANCE_NAME="afdesk-vm"
MACHINE_TYPE="e2-standard-4"
ARCH=""
IMAGE_FAMILY=""
IMAGE_PROJECT="ubuntu-os-cloud"
BOOT_DISK_SIZE="30GB"
BOOT_DISK_TYPE="pd-balanced"
DATA_DISK_NAME=""
DATA_DISK_SIZE="100GB"
DATA_DISK_TYPE="pd-balanced"
DEVICE_NAME="afdesk-data"
EXISTING_DATA_DISK=0
KMS_KEY=""
NETWORK="default"
SUBNET=""
NETWORK_TAG="afdesk-vm"
NO_ADDRESS=0
ALLOW_NON_SEOUL=0
DRY_RUN=0

usage() {
  cat >&2 <<'EOF'
Usage:
  create-vm.sh [--project <gcp-project>] [--zone <asia-northeast3-a>]
               [--instance <name>] [--machine-type <e2-standard-4>]
               [--arch <amd64|arm64>] [--image-family <family>]
               [--boot-disk-size <30GB>] [--boot-disk-type <pd-balanced>]
               [--data-disk <name>] [--data-disk-size <100GB>]
               [--data-disk-type <pd-balanced>] [--device-name <afdesk-data>]
               [--existing-data-disk] [--kms-key <kms-resource>]
               [--network <default>] [--subnet <subnet>] [--tag <afdesk-vm>]
               [--no-address] [--allow-non-seoul] [--dry-run]
EOF
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --project)            shift; PROJECT="${1:-}"; [ -n "$PROJECT" ] || usage ;;
    --zone)               shift; ZONE="${1:-}"; [ -n "$ZONE" ] || usage ;;
    --instance)           shift; INSTANCE_NAME="${1:-}"; [ -n "$INSTANCE_NAME" ] || usage ;;
    --machine-type)       shift; MACHINE_TYPE="${1:-}"; [ -n "$MACHINE_TYPE" ] || usage ;;
    --arch)               shift; ARCH="${1:-}"; [ -n "$ARCH" ] || usage ;;
    --image-family)       shift; IMAGE_FAMILY="${1:-}"; [ -n "$IMAGE_FAMILY" ] || usage ;;
    --image-project)      shift; IMAGE_PROJECT="${1:-}"; [ -n "$IMAGE_PROJECT" ] || usage ;;
    --boot-disk-size)     shift; BOOT_DISK_SIZE="${1:-}"; [ -n "$BOOT_DISK_SIZE" ] || usage ;;
    --boot-disk-type)     shift; BOOT_DISK_TYPE="${1:-}"; [ -n "$BOOT_DISK_TYPE" ] || usage ;;
    --data-disk)          shift; DATA_DISK_NAME="${1:-}"; [ -n "$DATA_DISK_NAME" ] || usage ;;
    --data-disk-size)     shift; DATA_DISK_SIZE="${1:-}"; [ -n "$DATA_DISK_SIZE" ] || usage ;;
    --data-disk-type)     shift; DATA_DISK_TYPE="${1:-}"; [ -n "$DATA_DISK_TYPE" ] || usage ;;
    --device-name)        shift; DEVICE_NAME="${1:-}"; [ -n "$DEVICE_NAME" ] || usage ;;
    --existing-data-disk) EXISTING_DATA_DISK=1 ;;
    --kms-key)            shift; KMS_KEY="${1:-}"; [ -n "$KMS_KEY" ] || usage ;;
    --network)            shift; NETWORK="${1:-}"; [ -n "$NETWORK" ] || usage ;;
    --subnet)             shift; SUBNET="${1:-}"; [ -n "$SUBNET" ] || usage ;;
    --tag)                shift; NETWORK_TAG="${1:-}"; [ -n "$NETWORK_TAG" ] || usage ;;
    --no-address)         NO_ADDRESS=1 ;;
    --allow-non-seoul)    ALLOW_NON_SEOUL=1 ;;
    --dry-run)            DRY_RUN=1 ;;
    -h|--help)            usage ;;
    *)                    usage ;;
  esac
  shift
done

if [ "${USER:-}" = "afdesk" ]; then
  echo "FAIL: create-vm.sh must run from operator workstation, never as afdesk on the VM" >&2
  exit 1
fi

validate_gcp_name() {
  local label="$1"
  local value="$2"
  if ! printf '%s' "$value" | grep -Eq '^[a-z]([-a-z0-9]{0,61}[a-z0-9])?$'; then
    echo "FAIL: invalid ${label} '${value}'" >&2
    exit 2
  fi
}

if ! printf '%s' "$ZONE" | grep -Eq '^[a-z]+-[a-z0-9]+-[a-z]$'; then
  echo "FAIL: invalid --zone '${ZONE}'" >&2
  exit 2
fi

if [ "$ALLOW_NON_SEOUL" -eq 0 ]; then
  case "$ZONE" in
    asia-northeast3-*) ;;
    *)
      echo "FAIL: --zone '${ZONE}' is outside asia-northeast3 (Seoul); pass --allow-non-seoul to override" >&2
      exit 2
      ;;
  esac
fi

if [ -z "$DATA_DISK_NAME" ]; then
  DATA_DISK_NAME="${INSTANCE_NAME}-data"
fi

validate_gcp_name "instance name" "$INSTANCE_NAME"
validate_gcp_name "data disk name" "$DATA_DISK_NAME"
validate_gcp_name "device-name" "$DEVICE_NAME"
validate_gcp_name "network" "$NETWORK"
validate_gcp_name "network tag" "$NETWORK_TAG"

if [ -z "$ARCH" ]; then
  case "$MACHINE_TYPE" in
    t2a-*|c4a-*) ARCH="arm64" ;;
    *)           ARCH="amd64" ;;
  esac
fi

case "$ARCH" in
  amd64|arm64) ;;
  *)
    echo "FAIL: --arch must be amd64 or arm64 (got '${ARCH}')" >&2
    exit 2
    ;;
esac

if [ -z "$IMAGE_FAMILY" ]; then
  IMAGE_FAMILY="ubuntu-2404-lts-${ARCH}"
fi

if [ -z "$PROJECT" ]; then
  if [ "$DRY_RUN" -eq 1 ]; then
    PROJECT="REPLACE_GCP_PROJECT"
  else
    if ! command -v gcloud >/dev/null 2>&1; then
      echo "FAIL: gcloud CLI not found" >&2
      exit 1
    fi
    PROJECT=$(gcloud config get-value project 2>/dev/null || true)
    if [ -z "$PROJECT" ] || [ "$PROJECT" = "(unset)" ]; then
      echo "FAIL: --project is required (or set gcloud default project)" >&2
      exit 2
    fi
  fi
fi

DISK_CREATE_ARGS=(
  gcloud compute disks create "$DATA_DISK_NAME"
  --project="$PROJECT"
  --zone="$ZONE"
  --size="$DATA_DISK_SIZE"
  --type="$DATA_DISK_TYPE"
  --labels="agentflow-desk-role=data-volume"
)
if [ -n "$KMS_KEY" ]; then
  DISK_CREATE_ARGS+=(--kms-key="$KMS_KEY")
fi

VM_CREATE_ARGS=(
  gcloud compute instances create "$INSTANCE_NAME"
  --project="$PROJECT"
  --zone="$ZONE"
  --machine-type="$MACHINE_TYPE"
  --image-family="$IMAGE_FAMILY"
  --image-project="$IMAGE_PROJECT"
  --boot-disk-size="$BOOT_DISK_SIZE"
  --boot-disk-type="$BOOT_DISK_TYPE"
  --boot-disk-auto-delete
  --disk="name=${DATA_DISK_NAME},device-name=${DEVICE_NAME},mode=rw,auto-delete=no"
  --network="$NETWORK"
  --tags="$NETWORK_TAG"
  --no-service-account
  --no-scopes
  --shielded-secure-boot
  --shielded-vtpm
  --shielded-integrity-monitoring
  --labels="agentflow-desk-role=vm"
  --metadata="enable-oslogin=FALSE,serial-port-enable=FALSE"
)
if [ -n "$SUBNET" ]; then
  VM_CREATE_ARGS+=(--subnet="$SUBNET")
fi
if [ "$NO_ADDRESS" -eq 1 ]; then
  VM_CREATE_ARGS+=(--no-address)
fi

print_next_steps() {
  cat <<EOF

Next steps (GCP Seoul ${ZONE}, zero public ingress + zero VM GCP creds):
1. Ensure zero-ingress VPC firewall rule is applied and verified:
   deploy/vm/gcp/firewall-zero-ingress.sh --project ${PROJECT} --network ${NETWORK} --tag ${NETWORK_TAG}
2. Attach daily snapshots with 28-day retention to ${DATA_DISK_NAME} only:
   deploy/vm/gcp/snapshot-schedule.sh --project ${PROJECT} --zone ${ZONE} --disk ${DATA_DISK_NAME}
3. Inside the VM (first boot only when formatting a fresh /data disk):
   sudo mkfs.ext4 -L afdesk-data /dev/disk/by-id/google-${DEVICE_NAME}
   lsblk -ndo SERIAL /dev/disk/by-id/google-${DEVICE_NAME}
   sudo /opt/afdesk/provision.sh --gcp-iap-ssh --init-binding --data-device /dev/disk/by-id/google-${DEVICE_NAME}
4. Verify zero GCP credentials on VM and host posture:
   sudo /opt/afdesk/gcp/backup-status.sh --check-vm-no-gcp-creds --check-metadata
   sudo /opt/afdesk/provision.sh --check
   sudo /opt/afdesk/check-sockets.sh
EOF
}

if [ "$DRY_RUN" -eq 1 ]; then
  if [ "$EXISTING_DATA_DISK" -eq 0 ]; then
    echo "[dry-run] Create persistent /data disk:"
    printf '%q ' "${DISK_CREATE_ARGS[@]}"
    printf '\n'
  else
    echo "[dry-run] Attach existing persistent /data disk: ${DATA_DISK_NAME}"
  fi
  echo "[dry-run] Create Ubuntu 24.04 VM with zero service account and device-name=${DEVICE_NAME}:"
  printf '%q ' "${VM_CREATE_ARGS[@]}"
  printf '\n'
  print_next_steps
  exit 0
fi

if ! command -v gcloud >/dev/null 2>&1; then
  echo "FAIL: gcloud CLI not found" >&2
  exit 1
fi

if [ "$EXISTING_DATA_DISK" -eq 0 ]; then
  "${DISK_CREATE_ARGS[@]}"
fi
"${VM_CREATE_ARGS[@]}"
print_next_steps
