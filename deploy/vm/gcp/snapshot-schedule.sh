#!/usr/bin/env bash
set -euo pipefail
umask 0022

PROJECT="${GCP_PROJECT:-}"
REGION="asia-northeast3"
ZONE=""
DISK_NAME="afdesk-vm-data"
DAILY_POLICY="afdesk-data-daily-7d"
WEEKLY_POLICY="afdesk-data-weekly-4w"
DAILY_START_TIME="18:00"
WEEKLY_START_TIME="19:00"
WEEKLY_DAY="sunday"
STORAGE_LOCATION=""
DRY_RUN=0

usage() {
  cat >&2 <<'EOF'
Usage:
  snapshot-schedule.sh [--project <gcp-project>] [--region <asia-northeast3>]
                       [--zone <asia-northeast3-a>] [--disk <afdesk-vm-data>]
                       [--daily-policy <name>] [--weekly-policy <name>]
                       [--daily-start-time <HH:MM>] [--weekly-start-time <HH:MM>]
                       [--weekly-day <sunday>] [--storage-location <region>]
                       [--dry-run]
EOF
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --project)           shift; PROJECT="${1:-}"; [ -n "$PROJECT" ] || usage ;;
    --region)            shift; REGION="${1:-}"; [ -n "$REGION" ] || usage ;;
    --zone)              shift; ZONE="${1:-}"; [ -n "$ZONE" ] || usage ;;
    --disk)              shift; DISK_NAME="${1:-}"; [ -n "$DISK_NAME" ] || usage ;;
    --daily-policy)      shift; DAILY_POLICY="${1:-}"; [ -n "$DAILY_POLICY" ] || usage ;;
    --weekly-policy)     shift; WEEKLY_POLICY="${1:-}"; [ -n "$WEEKLY_POLICY" ] || usage ;;
    --daily-start-time)  shift; DAILY_START_TIME="${1:-}"; [ -n "$DAILY_START_TIME" ] || usage ;;
    --weekly-start-time) shift; WEEKLY_START_TIME="${1:-}"; [ -n "$WEEKLY_START_TIME" ] || usage ;;
    --weekly-day)        shift; WEEKLY_DAY="${1:-}"; [ -n "$WEEKLY_DAY" ] || usage ;;
    --storage-location)  shift; STORAGE_LOCATION="${1:-}"; [ -n "$STORAGE_LOCATION" ] || usage ;;
    --dry-run)           DRY_RUN=1 ;;
    -h|--help)           usage ;;
    *)                   usage ;;
  esac
  shift
done

if [ "${USER:-}" = "afdesk" ]; then
  echo "FAIL: snapshot-schedule.sh must run from operator workstation, never as afdesk on the VM" >&2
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

if ! printf '%s' "$REGION" | grep -Eq '^[a-z]+-[a-z0-9]+$'; then
  echo "FAIL: invalid --region '${REGION}'" >&2
  exit 2
fi

if [ -z "$ZONE" ]; then
  ZONE="${REGION}-a"
fi
if ! printf '%s' "$ZONE" | grep -Eq '^[a-z]+-[a-z0-9]+-[a-z]$'; then
  echo "FAIL: invalid --zone '${ZONE}'" >&2
  exit 2
fi

if [ -z "$STORAGE_LOCATION" ]; then
  STORAGE_LOCATION="$REGION"
fi

for hhmm in "$DAILY_START_TIME" "$WEEKLY_START_TIME"; do
  if ! printf '%s' "$hhmm" | grep -Eq '^([01][0-9]|2[0-3]):00$'; then
    echo "FAIL: start time '${hhmm}' must be HH:00 UTC" >&2
    exit 2
  fi
done

case "$WEEKLY_DAY" in
  monday|tuesday|wednesday|thursday|friday|saturday|sunday) ;;
  *)
    echo "FAIL: --weekly-day must be monday..sunday (got '${WEEKLY_DAY}')" >&2
    exit 2
    ;;
esac

validate_gcp_name "disk" "$DISK_NAME"
validate_gcp_name "daily-policy" "$DAILY_POLICY"
validate_gcp_name "weekly-policy" "$WEEKLY_POLICY"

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

DAILY_ARGS=(
  gcloud compute resource-policies create snapshot-schedule "$DAILY_POLICY"
  --project="$PROJECT"
  --region="$REGION"
  --daily-schedule
  --start-time="$DAILY_START_TIME"
  --max-retention-days=7
  --on-source-disk-delete=keep-auto-snapshots
  --storage-location="$STORAGE_LOCATION"
  --snapshot-labels="agentflow-desk-role=data-volume,agentflow-desk-snapshot=true,retention-tier=daily"
)

WEEKLY_ARGS=(
  gcloud compute resource-policies create snapshot-schedule "$WEEKLY_POLICY"
  --project="$PROJECT"
  --region="$REGION"
  --weekly-schedule="$WEEKLY_DAY"
  --start-time="$WEEKLY_START_TIME"
  --max-retention-days=28
  --on-source-disk-delete=keep-auto-snapshots
  --storage-location="$STORAGE_LOCATION"
  --snapshot-labels="agentflow-desk-role=data-volume,agentflow-desk-snapshot=true,retention-tier=weekly"
)

ATTACH_ARGS=(
  gcloud compute disks add-resource-policies "$DISK_NAME"
  --project="$PROJECT"
  --zone="$ZONE"
  --resource-policies="${DAILY_POLICY},${WEEKLY_POLICY}"
)

if [ "$DRY_RUN" -eq 1 ]; then
  echo "[dry-run] Create daily (7d retention) encrypted snapshot policy:"
  printf '%q ' "${DAILY_ARGS[@]}"
  printf '\n'
  echo "[dry-run] Create weekly (4w / 28d retention) encrypted snapshot policy:"
  printf '%q ' "${WEEKLY_ARGS[@]}"
  printf '\n'
  echo "[dry-run] Attach both policies ONLY to /data disk (${DISK_NAME}) with zero GCP credentials on VM:"
  printf '%q ' "${ATTACH_ARGS[@]}"
  printf '\n'
  exit 0
fi

if ! command -v gcloud >/dev/null 2>&1; then
  echo "FAIL: gcloud CLI not found" >&2
  exit 1
fi

verify_existing_policy() {
  local policy_json="$1"
  local policy_name="$2"
  local expected_days="$3"
  local expected_tier="$4"
  python3 - "$policy_json" "$policy_name" "$expected_days" "$expected_tier" <<'PY'
import json, sys

raw, name, exp_days_raw, exp_tier = sys.argv[1:5]
exp_days = int(exp_days_raw)
doc = json.loads(raw)
ssp = doc.get("snapshotSchedulePolicy") or {}
ret = ssp.get("retentionPolicy") or {}
sched = ssp.get("schedule") or {}

actual_days = ret.get("maxRetentionDays")
on_del = ret.get("onSourceDiskDelete")
errors = []
if actual_days != exp_days:
    errors.append(f"maxRetentionDays={actual_days} != expected {exp_days}")
if on_del != "KEEP_AUTO_SNAPSHOTS":
    errors.append(f"onSourceDiskDelete={on_del} != KEEP_AUTO_SNAPSHOTS")
if exp_tier == "daily" and not sched.get("dailySchedule"):
    errors.append("missing dailySchedule")
if exp_tier == "weekly" and not sched.get("weeklySchedule"):
    errors.append("missing weeklySchedule")

if errors:
    print(f"FAIL: existing resource policy '{name}' drifted: {'; '.join(errors)}", file=sys.stderr)
    sys.exit(1)
PY
}

ensure_policy() {
  local policy_name="$1"
  local expected_days="$2"
  local expected_tier="$3"
  shift 3
  local existing_json
  existing_json=$(gcloud compute resource-policies describe "$policy_name" --project="$PROJECT" --region="$REGION" --format=json 2>/dev/null || true)
  if [ -z "$existing_json" ]; then
    "$@"
  else
    verify_existing_policy "$existing_json" "$policy_name" "$expected_days" "$expected_tier"
  fi
}

ensure_policy "$DAILY_POLICY" 7 daily "${DAILY_ARGS[@]}"
ensure_policy "$WEEKLY_POLICY" 28 weekly "${WEEKLY_ARGS[@]}"
"${ATTACH_ARGS[@]}"

echo "Attached snapshot schedules (${DAILY_POLICY}, ${WEEKLY_POLICY}) to /data disk ${DISK_NAME} in ${ZONE}"
