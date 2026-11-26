#!/usr/bin/env bash
set -euo pipefail
umask 0022

REGION="ap-northeast-2"
TAG_KEY="AgentFlowDeskRole"
TAG_VALUE="data-volume"
MAX_AGE_HOURS="24"
SNAPSHOTS_JSON=""
NOW_ISO=""
JSON_OUT=0
CHECK_VM_NO_AWS=0
CHECK_IMDS=0
VM_ROOT="/"

usage() {
  cat >&2 <<'EOF'
Usage:
  backup-status.sh [--region <aws-region>] [--tag-key <key>] [--tag-value <val>]
                   [--max-age-hours <n>] [--snapshots-json <file>] [--now <iso8601>] [--json]
  backup-status.sh --check-vm-no-aws-creds [--vm-root <dir>] [--check-imds]
EOF
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --region)
      shift
      REGION="${1:-}"
      [ -n "$REGION" ] || usage
      ;;
    --tag-key)
      shift
      TAG_KEY="${1:-}"
      [ -n "$TAG_KEY" ] || usage
      ;;
    --tag-value)
      shift
      TAG_VALUE="${1:-}"
      [ -n "$TAG_VALUE" ] || usage
      ;;
    --max-age-hours)
      shift
      MAX_AGE_HOURS="${1:-}"
      [ -n "$MAX_AGE_HOURS" ] || usage
      ;;
    --snapshots-json)
      shift
      SNAPSHOTS_JSON="${1:-}"
      [ -n "$SNAPSHOTS_JSON" ] || usage
      ;;
    --now)
      shift
      NOW_ISO="${1:-}"
      [ -n "$NOW_ISO" ] || usage
      ;;
    --json)
      JSON_OUT=1
      ;;
    --check-vm-no-aws-creds)
      CHECK_VM_NO_AWS=1
      ;;
    --vm-root)
      shift
      VM_ROOT="${1:-}"
      [ -n "$VM_ROOT" ] || usage
      ;;
    --check-imds)
      CHECK_IMDS=1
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

check_vm_no_aws_creds() {
  local root="${VM_ROOT%/}"
  local failures=0

  for var_name in AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN AWS_PROFILE AWS_SHARED_CREDENTIALS_FILE AWS_CONFIG_FILE; do
    if [ -n "${!var_name:-}" ]; then
      echo "FAIL: AWS credential environment variable $var_name is set on VM" >&2
      failures=$((failures + 1))
    fi
  done

  for aws_path in \
    "${root}/home/afdesk/.aws" \
    "${root}/root/.aws" \
    "${root}/etc/afdesk/.aws"; do
    if [ -e "$aws_path" ]; then
      echo "FAIL: AWS credential directory/file exists on VM: $aws_path" >&2
      failures=$((failures + 1))
    fi
  done

  for search_dir in "${root}/etc/systemd/user" "${root}/etc/systemd/system"; do
    if [ -d "$search_dir" ]; then
      if grep -REn 'AWS_ACCESS_KEY_ID|AWS_SECRET_ACCESS_KEY|AWS_SESSION_TOKEN|AWS_SHARED_CREDENTIALS_FILE' "$search_dir"/afdesk-* 2>/dev/null; then
        echo "FAIL: AWS credential env found in systemd unit under $search_dir" >&2
        failures=$((failures + 1))
      fi
    fi
  done

  if [ -f "${root}/etc/environment" ] && grep -Eq 'AWS_ACCESS_KEY_ID|AWS_SECRET_ACCESS_KEY|AWS_SESSION_TOKEN' "${root}/etc/environment"; then
    echo "FAIL: AWS credential env found in ${root}/etc/environment" >&2
    failures=$((failures + 1))
  fi

  if [ "$CHECK_IMDS" -eq 1 ]; then
    local imds_token imds_role
    imds_token=$(curl -fsS --max-time 2 -X PUT "http://169.254.169.254/latest/api/token" \
      -H "X-aws-ec2-metadata-token-ttl-seconds: 60" 2>/dev/null || true)
    if [ -n "$imds_token" ]; then
      imds_role=$(curl -fsS --max-time 2 -H "X-aws-ec2-metadata-token: $imds_token" \
        "http://169.254.169.254/latest/meta-data/iam/security-credentials/" 2>/dev/null || true)
      if [ -n "$imds_role" ]; then
        echo "FAIL: EC2 IMDS reports attached IAM instance profile role(s): $imds_role" >&2
        failures=$((failures + 1))
      fi
    fi
  fi

  if [ "$failures" -ne 0 ]; then
    echo "backup-status.sh --check-vm-no-aws-creds: FAILED ($failures violation(s))" >&2
    exit 1
  fi
  echo "backup-status.sh --check-vm-no-aws-creds: PASS (zero AWS credentials on VM)"
}

if [ "$CHECK_VM_NO_AWS" -eq 1 ]; then
  check_vm_no_aws_creds
  exit 0
fi

TMP_JSON=""
cleanup() {
  if [ -n "$TMP_JSON" ]; then
    rm -f "$TMP_JSON"
  fi
}
trap cleanup EXIT

if [ -z "$SNAPSHOTS_JSON" ]; then
  if ! command -v aws >/dev/null 2>&1; then
    echo "FAIL: aws CLI not found (run backup-status.sh from operator workstation or pass --snapshots-json)" >&2
    exit 1
  fi
  TMP_JSON=$(mktemp)
  aws ec2 describe-snapshots \
    --region "$REGION" \
    --owner-ids self \
    --filters "Name=tag:${TAG_KEY},Values=${TAG_VALUE}" \
    --output json > "$TMP_JSON"
  SNAPSHOTS_JSON="$TMP_JSON"
fi

if [ ! -f "$SNAPSHOTS_JSON" ]; then
  echo "FAIL: snapshots JSON file not found: $SNAPSHOTS_JSON" >&2
  exit 1
fi

python3 - "$SNAPSHOTS_JSON" "$MAX_AGE_HOURS" "$NOW_ISO" "$JSON_OUT" <<'PY'
import datetime
import json
import sys

snap_path, max_age_raw, now_raw, json_out_raw = sys.argv[1:5]
json_out = json_out_raw == "1"

try:
    max_age_hours = float(max_age_raw)
    if max_age_hours <= 0:
        raise ValueError("max_age_hours must be > 0")
except ValueError as exc:
    print(f"FAIL: invalid --max-age-hours: {exc}", file=sys.stderr)
    sys.exit(2)

def parse_iso_utc(raw):
    text = raw.strip()
    if text.endswith("Z"):
        text = text[:-1] + "+00:00"
    dt = datetime.datetime.fromisoformat(text)
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=datetime.timezone.utc)
    return dt.astimezone(datetime.timezone.utc)

now_dt = parse_iso_utc(now_raw) if now_raw else datetime.datetime.now(datetime.timezone.utc)

with open(snap_path, "r", encoding="utf-8") as fh:
    payload = json.load(fh)

snapshots = payload.get("Snapshots", [])
valid = []
for snap in snapshots:
    if snap.get("State") != "completed":
        continue
    if snap.get("Encrypted") is not True:
        continue
    start_raw = snap.get("StartTime")
    if not isinstance(start_raw, str) or not start_raw.strip():
        continue
    try:
        start_dt = parse_iso_utc(start_raw)
    except ValueError:
        continue
    valid.append((start_dt, snap))

def emit(ok, report, exit_code):
    if json_out:
        print(json.dumps(report, sort_keys=True))
    else:
        status = "OK" if ok else "FAIL"
        print(
            f"{status}: latest={report['latestSnapshotId']} "
            f"start={report['latestStartTime']} "
            f"ageHours={report['ageHours']} maxAgeHours={report['maxAgeHours']} "
            f"reason={report['reason']}",
            file=(sys.stdout if ok else sys.stderr),
        )
    sys.exit(exit_code)

if not valid:
    emit(
        False,
        {
            "ok": False,
            "latestSnapshotId": None,
            "latestStartTime": None,
            "ageHours": None,
            "maxAgeHours": max_age_hours,
            "encrypted": False,
            "completedCount": 0,
            "reason": "no_completed_encrypted_snapshot",
        },
        1,
    )

valid.sort(key=lambda item: item[0], reverse=True)
latest_dt, latest_snap = valid[0]
age_sec = (now_dt - latest_dt).total_seconds()
age_hours = round(age_sec / 3600.0, 3)

if age_sec < -300:
    emit(
        False,
        {
            "ok": False,
            "latestSnapshotId": latest_snap.get("SnapshotId"),
            "latestStartTime": latest_dt.isoformat(),
            "ageHours": age_hours,
            "maxAgeHours": max_age_hours,
            "encrypted": True,
            "completedCount": len(valid),
            "reason": "snapshot_timestamp_in_future",
        },
        1,
    )

max_age_sec = max_age_hours * 3600.0
if age_sec > max_age_sec:
    emit(
        False,
        {
            "ok": False,
            "latestSnapshotId": latest_snap.get("SnapshotId"),
            "latestStartTime": latest_dt.isoformat(),
            "ageHours": age_hours,
            "maxAgeHours": max_age_hours,
            "encrypted": True,
            "completedCount": len(valid),
            "reason": "rpo_exceeded",
        },
        1,
    )

emit(
    True,
    {
        "ok": True,
        "latestSnapshotId": latest_snap.get("SnapshotId"),
        "latestStartTime": latest_dt.isoformat(),
        "ageHours": age_hours,
        "maxAgeHours": max_age_hours,
        "encrypted": True,
        "completedCount": len(valid),
        "reason": "within_rpo",
    },
    0,
)
PY
