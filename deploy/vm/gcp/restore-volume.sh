#!/usr/bin/env bash
set -euo pipefail
umask 0022

PROJECT="${GCP_PROJECT:-}"
MODE=""
SNAPSHOT_NAME=""
ZONE="asia-northeast3-a"
DISK_NAME=""
DISK_TYPE="pd-balanced"
KMS_KEY=""
INSTANCE_NAME=""
DEVICE_NAME=""
DRY_RUN=0

usage() {
  cat >&2 <<'EOF'
Usage:
  restore-volume.sh --mode <new-instance|same-instance-rollback> \
    --snapshot <snapshot-name> \
    [--zone <asia-northeast3-a>] \
    [--project <gcp-project>] \
    [--disk-name <new-disk-name>] \
    [--disk-type <pd-balanced>] \
    [--kms-key <kms-resource>] \
    [--instance <instance-name>] \
    [--device-name <afdesk-data>] \
    [--dry-run]
EOF
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --mode)        shift; MODE="${1:-}" ;;
    --snapshot)    shift; SNAPSHOT_NAME="${1:-}" ;;
    --zone)        shift; ZONE="${1:-}" ;;
    --project)     shift; PROJECT="${1:-}" ;;
    --disk-name)   shift; DISK_NAME="${1:-}" ;;
    --disk-type)   shift; DISK_TYPE="${1:-}" ;;
    --kms-key)     shift; KMS_KEY="${1:-}" ;;
    --instance)    shift; INSTANCE_NAME="${1:-}" ;;
    --device-name) shift; DEVICE_NAME="${1:-}" ;;
    --dry-run)     DRY_RUN=1 ;;
    -h|--help)     usage ;;
    *)             usage ;;
  esac
  shift
done

if [ "${USER:-}" = "afdesk" ]; then
  echo "FAIL: restore-volume.sh must run from operator workstation, never as afdesk on the VM" >&2
  exit 1
fi

case "$MODE" in
  new-instance|same-instance-rollback) ;;
  *)
    echo "FAIL: --mode must be new-instance or same-instance-rollback" >&2
    exit 2
    ;;
esac

validate_gcp_name() {
  local label="$1"
  local value="$2"
  if ! printf '%s' "$value" | grep -Eq '^[a-z]([-a-z0-9]{0,61}[a-z0-9])?$'; then
    echo "FAIL: invalid ${label} '${value}'" >&2
    exit 2
  fi
}

if [ -z "$SNAPSHOT_NAME" ]; then
  echo "FAIL: --snapshot is required" >&2
  exit 2
fi
validate_gcp_name "snapshot" "$SNAPSHOT_NAME"

if ! printf '%s' "$ZONE" | grep -Eq '^[a-z]+-[a-z0-9]+-[a-z]$'; then
  echo "FAIL: invalid --zone '${ZONE}'" >&2
  exit 2
fi

if [ "$MODE" = "same-instance-rollback" ]; then
  if [ -z "$INSTANCE_NAME" ]; then
    echo "FAIL: --instance is required for same-instance-rollback" >&2
    exit 2
  fi
  validate_gcp_name "instance" "$INSTANCE_NAME"
elif [ -n "$INSTANCE_NAME" ]; then
  validate_gcp_name "instance" "$INSTANCE_NAME"
fi

if [ -z "$DISK_NAME" ]; then
  DISK_NAME="afdesk-data-restored-$(date -u +%Y%m%d%H%M%S)"
fi
validate_gcp_name "disk-name" "$DISK_NAME"

if [ -z "$DEVICE_NAME" ]; then
  if [ "$MODE" = "same-instance-rollback" ]; then
    DEVICE_NAME="$DISK_NAME"
  else
    DEVICE_NAME="afdesk-data"
  fi
fi
validate_gcp_name "device-name" "$DEVICE_NAME"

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

CREATE_ARGS=(
  gcloud compute disks create "$DISK_NAME"
  --project="$PROJECT"
  --zone="$ZONE"
  --source-snapshot="$SNAPSHOT_NAME"
  --type="$DISK_TYPE"
  --labels="agentflow-desk-role=data-volume,restored-from-snapshot=${SNAPSHOT_NAME},restore-mode=${MODE}"
)
if [ -n "$KMS_KEY" ]; then
  CREATE_ARGS+=(--kms-key="$KMS_KEY")
fi

print_next_steps() {
  local disk_label="$1"
  cat <<EOF

Next steps (EV-3 / §7.4 quarantine -> adopt -> boot-hold -> resume):
1. Boot the target GCE instance with restored data disk ${disk_label} (device-name=${DEVICE_NAME}).
   - Ensure /etc/fstab mounts /dev/disk/by-id/google-${DEVICE_NAME} at /data (on same-instance-rollback,
     using a distinct device-name changes lsblk -ndo SERIAL so afdesk-boot-guard enters quarantine).
   - In quarantine: /data mounted read-only, server/timer stopped, Tailscale Serve reset, 0 workers.
2. Verify read-only ledger integrity against baseline (cmp / sha256sum) before any write.
3. Operator retires the original instance and revokes its GitHub token and Tailscale node.
4. On the restored VM (as afdesk):
   af-desk-host host adopt --original-retired <original-instance-id>
   af hold --global --pause
   af status --all --board
   af-desk-host host adopt --commit
5. Start/reboot into boot-hold, confirm 0 workers and old tokens/sessions rejected, then resume:
   af-desk-host host resume
EOF
}

if [ "$DRY_RUN" -eq 1 ]; then
  echo "[dry-run] Verify snapshot status is READY:"
  echo "gcloud compute snapshots describe ${SNAPSHOT_NAME} --project=${PROJECT} --format='value(status)'"
  echo "[dry-run] Create encrypted persistent /data disk from snapshot:"
  printf '%q ' "${CREATE_ARGS[@]}"
  printf '\n'
  if [ "$MODE" = "same-instance-rollback" ]; then
    echo "[dry-run] Inspect current non-boot disk, stop instance, detach old /data disk, attach restored disk with device-name=${DEVICE_NAME}, and start instance:"
    echo "gcloud compute instances describe ${INSTANCE_NAME} --project=${PROJECT} --zone=${ZONE} --format=json"
    echo "gcloud compute instances stop ${INSTANCE_NAME} --project=${PROJECT} --zone=${ZONE}"
    echo "gcloud compute instances detach-disk ${INSTANCE_NAME} --project=${PROJECT} --zone=${ZONE} --device-name=<current-data-device-name>"
    echo "gcloud compute instances attach-disk ${INSTANCE_NAME} --project=${PROJECT} --zone=${ZONE} --disk=${DISK_NAME} --device-name=${DEVICE_NAME} --mode=rw"
    echo "gcloud compute instances start ${INSTANCE_NAME} --project=${PROJECT} --zone=${ZONE}"
  elif [ -n "$INSTANCE_NAME" ]; then
    echo "[dry-run] Attach restored disk to new instance:"
    echo "gcloud compute instances attach-disk ${INSTANCE_NAME} --project=${PROJECT} --zone=${ZONE} --disk=${DISK_NAME} --device-name=${DEVICE_NAME} --mode=rw"
  fi
  print_next_steps "$DISK_NAME"
  exit 0
fi

if ! command -v gcloud >/dev/null 2>&1; then
  echo "FAIL: gcloud CLI not found" >&2
  exit 1
fi

SNAP_STATUS=$(gcloud compute snapshots describe "$SNAPSHOT_NAME" \
  --project="$PROJECT" \
  --format="value(status)")
if [ "$SNAP_STATUS" != "READY" ]; then
  echo "FAIL: snapshot ${SNAPSHOT_NAME} must be READY (got status=${SNAP_STATUS})" >&2
  exit 1
fi

"${CREATE_ARGS[@]}" >/dev/null
echo "Created persistent disk: ${DISK_NAME} (from ${SNAPSHOT_NAME} in ${ZONE})"

if [ "$MODE" = "same-instance-rollback" ]; then
  INSTANCE_JSON=$(gcloud compute instances describe "$INSTANCE_NAME" \
    --project="$PROJECT" \
    --zone="$ZONE" \
    --format=json)
  OLD_DEVICE_NAME=$(python3 - "$INSTANCE_JSON" <<'PY'
import json, sys
data = json.loads(sys.argv[1])
disks = data.get("disks", [])
non_boot = [d for d in disks if not d.get("boot", False)]
preferred = [d for d in non_boot if str(d.get("deviceName", "")).startswith("afdesk-data")]
target = preferred[0] if preferred else (non_boot[0] if non_boot else None)
if target and target.get("deviceName"):
    sys.stdout.write(target["deviceName"])
PY
)
  gcloud compute instances stop "$INSTANCE_NAME" --project="$PROJECT" --zone="$ZONE" >/dev/null
  if [ -n "$OLD_DEVICE_NAME" ]; then
    gcloud compute instances detach-disk "$INSTANCE_NAME" \
      --project="$PROJECT" \
      --zone="$ZONE" \
      --device-name="$OLD_DEVICE_NAME" >/dev/null
  fi
  gcloud compute instances attach-disk "$INSTANCE_NAME" \
    --project="$PROJECT" \
    --zone="$ZONE" \
    --disk="$DISK_NAME" \
    --device-name="$DEVICE_NAME" \
    --mode=rw >/dev/null
  gcloud compute instances start "$INSTANCE_NAME" --project="$PROJECT" --zone="$ZONE" >/dev/null
  echo "Rolled back ${INSTANCE_NAME} data device from ${OLD_DEVICE_NAME:-none} to ${DISK_NAME} (device-name=${DEVICE_NAME})"
elif [ -n "$INSTANCE_NAME" ]; then
  gcloud compute instances attach-disk "$INSTANCE_NAME" \
    --project="$PROJECT" \
    --zone="$ZONE" \
    --disk="$DISK_NAME" \
    --device-name="$DEVICE_NAME" \
    --mode=rw >/dev/null
  echo "Attached ${DISK_NAME} to ${INSTANCE_NAME} (device-name=${DEVICE_NAME})"
fi

print_next_steps "$DISK_NAME"
