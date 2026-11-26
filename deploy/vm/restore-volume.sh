#!/usr/bin/env bash
set -euo pipefail
umask 0022

REGION="ap-northeast-2"
MODE=""
SNAPSHOT_ID=""
AZ=""
KMS_KEY_ID=""
INSTANCE_ID=""
DEVICE="/dev/sdf"
DRY_RUN=0

usage() {
  cat >&2 <<'EOF'
Usage:
  restore-volume.sh --mode <new-instance|same-instance-rollback> \
    --snapshot-id <snap-...> \
    --availability-zone <az> \
    [--region <aws-region>] \
    [--kms-key-id <arn-or-alias>] \
    [--instance-id <i-...>] \
    [--device </dev/sdf>] \
    [--dry-run]
EOF
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --mode)
      shift
      MODE="${1:-}"
      ;;
    --snapshot-id)
      shift
      SNAPSHOT_ID="${1:-}"
      ;;
    --availability-zone)
      shift
      AZ="${1:-}"
      ;;
    --region)
      shift
      REGION="${1:-}"
      ;;
    --kms-key-id)
      shift
      KMS_KEY_ID="${1:-}"
      ;;
    --instance-id)
      shift
      INSTANCE_ID="${1:-}"
      ;;
    --device)
      shift
      DEVICE="${1:-}"
      ;;
    --dry-run)
      DRY_RUN=1
      ;;
    -h|--help)
      usage
      ;;
    *)
      usage
      ;;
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

if ! printf '%s' "$SNAPSHOT_ID" | grep -Eq '^snap-[0-9a-f]{8,17}$'; then
  echo "FAIL: invalid --snapshot-id '$SNAPSHOT_ID'" >&2
  exit 2
fi

if [ -z "$AZ" ]; then
  echo "FAIL: --availability-zone is required" >&2
  exit 2
fi

if [ "$MODE" = "same-instance-rollback" ]; then
  if ! printf '%s' "$INSTANCE_ID" | grep -Eq '^i-[0-9a-f]{8,17}$'; then
    echo "FAIL: --instance-id (i-...) is required for same-instance-rollback" >&2
    exit 2
  fi
fi

TAG_SPEC="ResourceType=volume,Tags=[{Key=AgentFlowDeskRole,Value=data-volume},{Key=RestoredFromSnapshot,Value=${SNAPSHOT_ID}},{Key=RestoreMode,Value=${MODE}}]"

CREATE_ARGS=(
  aws ec2 create-volume
  --region "$REGION"
  --availability-zone "$AZ"
  --snapshot-id "$SNAPSHOT_ID"
  --volume-type gp3
  --encrypted
  --tag-specifications "$TAG_SPEC"
)
if [ -n "$KMS_KEY_ID" ]; then
  CREATE_ARGS+=(--kms-key-id "$KMS_KEY_ID")
fi

print_next_steps() {
  local vol_label="$1"
  cat <<EOF

Next steps (EV-3 / §7.4 quarantine -> adopt -> boot-hold -> resume):
1. Boot the target instance with restored data volume ${vol_label}.
   - Because the restored EBS volume has a new NVMe SERIAL, afdesk-boot-guard.service enters quarantine:
     /data mounted read-only, server/runner/timer stopped, Tailscale Serve reset, 0 workers.
2. Verify read-only ledger integrity against baseline (cmp / sha256sum) before any write.
3. Operator retires the original instance and revokes its GitHub token and Tailscale node.
4. On the restored VM (as afdesk):
   codeden host adopt --original-retired <original-instance-id>
   af hold --global --pause
   af status --all --board   # verify global.hold == {mode: "pause", drained: true}
   codeden host adopt --commit
5. Start/reboot into boot-hold, confirm 0 workers and old tokens/sessions rejected, then resume:
   codeden host resume
EOF
}

if [ "$DRY_RUN" -eq 1 ]; then
  echo "[dry-run] Verify snapshot is completed and encrypted:"
  echo "aws ec2 describe-snapshots --region ${REGION} --snapshot-ids ${SNAPSHOT_ID} --query 'Snapshots[0].[State,Encrypted]' --output text"
  echo "[dry-run] Create encrypted gp3 data volume from snapshot:"
  printf '%q ' "${CREATE_ARGS[@]}"
  printf '\n'
  if [ "$MODE" = "same-instance-rollback" ]; then
    echo "[dry-run] Stop instance, detach current /data volume, attach restored volume, and start instance:"
    echo "aws ec2 stop-instances --region ${REGION} --instance-ids ${INSTANCE_ID}"
    echo "aws ec2 wait instance-stopped --region ${REGION} --instance-ids ${INSTANCE_ID}"
    echo "aws ec2 detach-volume --region ${REGION} --instance-id ${INSTANCE_ID} --volume-id <current-data-vol-id>"
    echo "aws ec2 attach-volume --region ${REGION} --instance-id ${INSTANCE_ID} --volume-id <new-vol-id> --device ${DEVICE}"
    echo "aws ec2 start-instances --region ${REGION} --instance-ids ${INSTANCE_ID}"
  elif [ -n "$INSTANCE_ID" ]; then
    echo "[dry-run] Attach restored volume to new instance:"
    echo "aws ec2 attach-volume --region ${REGION} --instance-id ${INSTANCE_ID} --volume-id <new-vol-id> --device ${DEVICE}"
  fi
  print_next_steps "<new-vol-id>"
  exit 0
fi

if ! command -v aws >/dev/null 2>&1; then
  echo "FAIL: aws CLI not found" >&2
  exit 1
fi

SNAP_META=$(aws ec2 describe-snapshots \
  --region "$REGION" \
  --snapshot-ids "$SNAPSHOT_ID" \
  --query 'Snapshots[0].[State,Encrypted]' \
  --output text)
SNAP_STATE=$(printf '%s' "$SNAP_META" | awk '{print $1}')
SNAP_ENC=$(printf '%s' "$SNAP_META" | awk '{print $2}')

if [ "$SNAP_STATE" != "completed" ] || [ "$SNAP_ENC" != "True" ]; then
  echo "FAIL: snapshot $SNAPSHOT_ID must be completed and encrypted (got state=$SNAP_STATE encrypted=$SNAP_ENC)" >&2
  exit 1
fi

NEW_VOL_ID=$("${CREATE_ARGS[@]}" --query 'VolumeId' --output text)
aws ec2 wait volume-available --region "$REGION" --volume-ids "$NEW_VOL_ID"
echo "Created encrypted gp3 volume: $NEW_VOL_ID (from $SNAPSHOT_ID)"

if [ "$MODE" = "same-instance-rollback" ]; then
  OLD_VOL_ID=$(aws ec2 describe-instances \
    --region "$REGION" \
    --instance-ids "$INSTANCE_ID" \
    --query "Reservations[0].Instances[0].BlockDeviceMappings[?DeviceName=='${DEVICE}'].Ebs.VolumeId | [0]" \
    --output text)
  aws ec2 stop-instances --region "$REGION" --instance-ids "$INSTANCE_ID" >/dev/null
  aws ec2 wait instance-stopped --region "$REGION" --instance-ids "$INSTANCE_ID"
  if [ -n "$OLD_VOL_ID" ] && [ "$OLD_VOL_ID" != "None" ]; then
    aws ec2 detach-volume --region "$REGION" --instance-id "$INSTANCE_ID" --volume-id "$OLD_VOL_ID" >/dev/null
    aws ec2 wait volume-available --region "$REGION" --volume-ids "$OLD_VOL_ID"
  fi
  aws ec2 attach-volume --region "$REGION" --instance-id "$INSTANCE_ID" --volume-id "$NEW_VOL_ID" --device "$DEVICE" >/dev/null
  aws ec2 wait volume-in-use --region "$REGION" --volume-ids "$NEW_VOL_ID"
  aws ec2 start-instances --region "$REGION" --instance-ids "$INSTANCE_ID" >/dev/null
  echo "Rolled back ${INSTANCE_ID} ${DEVICE} from ${OLD_VOL_ID:-none} to ${NEW_VOL_ID}"
elif [ -n "$INSTANCE_ID" ]; then
  aws ec2 attach-volume --region "$REGION" --instance-id "$INSTANCE_ID" --volume-id "$NEW_VOL_ID" --device "$DEVICE" >/dev/null
  aws ec2 wait volume-in-use --region "$REGION" --volume-ids "$NEW_VOL_ID"
  echo "Attached ${NEW_VOL_ID} to ${INSTANCE_ID} at ${DEVICE}"
fi

print_next_steps "$NEW_VOL_ID"
