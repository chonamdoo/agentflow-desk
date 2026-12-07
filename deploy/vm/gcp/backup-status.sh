#!/usr/bin/env bash
set -euo pipefail
umask 0022

PROJECT="${GCP_PROJECT:-}"
REGION="asia-northeast3"
LABEL_KEY="agentflow-desk-role"
LABEL_VALUE="data-volume"
DISK_NAME=""
MAX_AGE_HOURS="24"
SNAPSHOTS_JSON=""
NOW_ISO=""
REQUIRE_CMEK=0
JSON_OUT=0
CHECK_VM_NO_GCP=0
CHECK_METADATA=0
VM_ROOT="/"

usage() {
  cat >&2 <<'EOF'
Usage:
  backup-status.sh [--project <gcp-project>] [--region <asia-northeast3>]
                   [--label-key <key>] [--label-value <val>] [--disk-name <name>]
                   [--max-age-hours <n>] [--snapshots-json <file>] [--now <iso8601>]
                   [--require-cmek] [--json]
  backup-status.sh --check-vm-no-gcp-creds [--vm-root <dir>] [--check-metadata]
EOF
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --project)               shift; PROJECT="${1:-}"; [ -n "$PROJECT" ] || usage ;;
    --region)                shift; REGION="${1:-}"; [ -n "$REGION" ] || usage ;;
    --label-key)             shift; LABEL_KEY="${1:-}"; [ -n "$LABEL_KEY" ] || usage ;;
    --label-value)           shift; LABEL_VALUE="${1:-}"; [ -n "$LABEL_VALUE" ] || usage ;;
    --disk-name)             shift; DISK_NAME="${1:-}"; [ -n "$DISK_NAME" ] || usage ;;
    --max-age-hours)         shift; MAX_AGE_HOURS="${1:-}"; [ -n "$MAX_AGE_HOURS" ] || usage ;;
    --snapshots-json)        shift; SNAPSHOTS_JSON="${1:-}"; [ -n "$SNAPSHOTS_JSON" ] || usage ;;
    --now)                   shift; NOW_ISO="${1:-}"; [ -n "$NOW_ISO" ] || usage ;;
    --require-cmek)          REQUIRE_CMEK=1 ;;
    --json)                  JSON_OUT=1 ;;
    --check-vm-no-gcp-creds) CHECK_VM_NO_GCP=1 ;;
    --vm-root)               shift; VM_ROOT="${1:-}"; [ -n "$VM_ROOT" ] || usage ;;
    --check-metadata)        CHECK_METADATA=1 ;;
    -h|--help)               usage ;;
    *)                       usage ;;
  esac
  shift
done

check_vm_no_gcp_creds() {
  local root="${VM_ROOT%/}"
  local failures=0

  for var_name in \
    GOOGLE_APPLICATION_CREDENTIALS \
    CLOUDSDK_AUTH_CREDENTIAL_FILE_OVERRIDE \
    CLOUDSDK_AUTH_ACCESS_TOKEN \
    GOOGLE_OAUTH_ACCESS_TOKEN; do
    if [ -n "${!var_name:-}" ]; then
      echo "FAIL: GCP credential environment variable $var_name is set on VM" >&2
      failures=$((failures + 1))
    fi
  done

  for gcp_path in \
    "${root}/home/afdesk/.config/gcloud" \
    "${root}/root/.config/gcloud" \
    "${root}/etc/afdesk/.config/gcloud" \
    "${root}/etc/afdesk/gcp-sa.json" \
    "${root}/etc/afdesk/application_default_credentials.json"; do
    if [ -e "$gcp_path" ]; then
      echo "FAIL: GCP credential directory/file exists on VM: $gcp_path" >&2
      failures=$((failures + 1))
    fi
  done

  for search_dir in "${root}/etc/systemd/user" "${root}/etc/systemd/system"; do
    if [ -d "$search_dir" ]; then
      if grep -REn 'GOOGLE_APPLICATION_CREDENTIALS|CLOUDSDK_AUTH_CREDENTIAL_FILE_OVERRIDE|CLOUDSDK_AUTH_ACCESS_TOKEN|GOOGLE_OAUTH_ACCESS_TOKEN' "$search_dir"/afdesk-* 2>/dev/null; then
        echo "FAIL: GCP credential env found in systemd unit under $search_dir" >&2
        failures=$((failures + 1))
      fi
    fi
  done

  if [ -f "${root}/etc/environment" ] && grep -Eq 'GOOGLE_APPLICATION_CREDENTIALS|CLOUDSDK_AUTH_CREDENTIAL_FILE_OVERRIDE|CLOUDSDK_AUTH_ACCESS_TOKEN|GOOGLE_OAUTH_ACCESS_TOKEN' "${root}/etc/environment"; then
    echo "FAIL: GCP credential env found in ${root}/etc/environment" >&2
    failures=$((failures + 1))
  fi

  if [ "$CHECK_METADATA" -eq 1 ]; then
    local sa_list
    sa_list=$(curl -fsS --max-time 2 -H "Metadata-Flavor: Google" \
      "http://169.254.169.254/computeMetadata/v1/instance/service-accounts/" 2>/dev/null || true)
    if [ -n "$sa_list" ]; then
      echo "FAIL: GCE metadata reports attached service account(s): $sa_list" >&2
      failures=$((failures + 1))
    fi
  fi

  if [ "$failures" -ne 0 ]; then
    echo "backup-status.sh --check-vm-no-gcp-creds: FAILED ($failures violation(s))" >&2
    exit 1
  fi
  echo "backup-status.sh --check-vm-no-gcp-creds: PASS (zero GCP credentials on VM)"
}

if [ "$CHECK_VM_NO_GCP" -eq 1 ]; then
  check_vm_no_gcp_creds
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
  if ! command -v gcloud >/dev/null 2>&1; then
    echo "FAIL: gcloud CLI not found (run backup-status.sh from operator workstation or pass --snapshots-json)" >&2
    exit 1
  fi
  if [ -z "$PROJECT" ]; then
    PROJECT=$(gcloud config get-value project 2>/dev/null || true)
  fi
  GCLOUD_ARGS=(
    gcloud compute snapshots list
    --filter="labels.${LABEL_KEY}=${LABEL_VALUE}"
    --format=json
  )
  if [ -n "$PROJECT" ] && [ "$PROJECT" != "(unset)" ]; then
    GCLOUD_ARGS+=(--project="$PROJECT")
  fi
  TMP_JSON=$(mktemp)
  "${GCLOUD_ARGS[@]}" > "$TMP_JSON"
  SNAPSHOTS_JSON="$TMP_JSON"
fi

if [ ! -f "$SNAPSHOTS_JSON" ]; then
  echo "FAIL: snapshots JSON file not found: $SNAPSHOTS_JSON" >&2
  exit 1
fi

python3 - "$SNAPSHOTS_JSON" "$MAX_AGE_HOURS" "$NOW_ISO" "$REQUIRE_CMEK" "$DISK_NAME" "$REGION" "$JSON_OUT" <<'PY'
import datetime
import json
import sys

snap_path, max_age_raw, now_raw, cmek_raw, disk_name, region, json_out_raw = sys.argv[1:8]
require_cmek = cmek_raw == "1"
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

if not isinstance(payload, list):
    print("FAIL: GCP snapshots JSON must be a list", file=sys.stderr)
    sys.exit(2)

valid = []
for snap in payload:
    if snap.get("status") != "READY":
        continue
    if disk_name:
        src_disk = snap.get("sourceDisk") or ""
        if not src_disk.endswith(f"/disks/{disk_name}") and src_disk != disk_name:
            continue
    enc = snap.get("snapshotEncryptionKey") or {}
    if require_cmek and not enc.get("kmsKeyName"):
        continue
    ts_raw = snap.get("creationTimestamp")
    if not isinstance(ts_raw, str) or not ts_raw.strip():
        continue
    try:
        ts_dt = parse_iso_utc(ts_raw)
    except ValueError:
        continue
    valid.append((ts_dt, snap, "cmek" if enc.get("kmsKeyName") else "google-managed"))

def emit(ok, report, exit_code):
    if json_out:
        print(json.dumps(report, sort_keys=True))
    else:
        status = "OK" if ok else "FAIL"
        print(
            f"{status}: region={report['region']} latest={report['latestSnapshot']} "
            f"created={report['latestCreationTimestamp']} "
            f"ageHours={report['ageHours']} maxAgeHours={report['maxAgeHours']} "
            f"encryption={report['encryption']} reason={report['reason']}",
            file=(sys.stdout if ok else sys.stderr),
        )
    sys.exit(exit_code)

if not valid:
    emit(
        False,
        {
            "ok": False,
            "region": region,
            "latestSnapshot": None,
            "latestCreationTimestamp": None,
            "ageHours": None,
            "maxAgeHours": max_age_hours,
            "encryption": "cmek" if require_cmek else "none",
            "readyCount": 0,
            "reason": "no_ready_cmek_snapshot" if require_cmek else "no_ready_snapshot",
        },
        1,
    )

valid.sort(key=lambda item: item[0], reverse=True)
latest_dt, latest_snap, enc_mode = valid[0]
age_sec = (now_dt - latest_dt).total_seconds()
age_hours = round(age_sec / 3600.0, 3)

if age_sec < -300:
    emit(
        False,
        {
            "ok": False,
            "region": region,
            "latestSnapshot": latest_snap.get("name"),
            "latestCreationTimestamp": latest_dt.isoformat(),
            "ageHours": age_hours,
            "maxAgeHours": max_age_hours,
            "encryption": enc_mode,
            "readyCount": len(valid),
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
            "region": region,
            "latestSnapshot": latest_snap.get("name"),
            "latestCreationTimestamp": latest_dt.isoformat(),
            "ageHours": age_hours,
            "maxAgeHours": max_age_hours,
            "encryption": enc_mode,
            "readyCount": len(valid),
            "reason": "rpo_exceeded",
        },
        1,
    )

emit(
    True,
    {
        "ok": True,
        "region": region,
        "latestSnapshot": latest_snap.get("name"),
        "latestCreationTimestamp": latest_dt.isoformat(),
        "ageHours": age_hours,
        "maxAgeHours": max_age_hours,
        "encryption": enc_mode,
        "readyCount": len(valid),
        "reason": "within_rpo",
    },
    0,
)
PY
