#!/usr/bin/env bash
set -euo pipefail
umask 0022

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
GCP_DIR="$SCRIPT_DIR/gcp"
PASS_COUNT=0
FAIL_COUNT=0

pass() {
  echo "PASS: $1"
  PASS_COUNT=$((PASS_COUNT + 1))
}

fail() {
  echo "FAIL: $1" >&2
  FAIL_COUNT=$((FAIL_COUNT + 1))
}

assert_grep() {
  local label="$1"
  local pattern="$2"
  local file="$3"
  if grep -Eq -- "$pattern" "$file"; then
    pass "$label"
  else
    fail "$label (pattern '$pattern' not found in $file)"
  fi
}

assert_not_grep() {
  local label="$1"
  local pattern="$2"
  local file="$3"
  if ! grep -Eq -- "$pattern" "$file"; then
    pass "$label"
  else
    fail "$label (forbidden pattern '$pattern' matched in $file)"
  fi
}

for f in \
  "$GCP_DIR/create-vm.sh" \
  "$GCP_DIR/snapshot-schedule.sh" \
  "$GCP_DIR/firewall-zero-ingress.sh" \
  "$GCP_DIR/backup-status.sh" \
  "$GCP_DIR/restore-volume.sh" \
  "$GCP_DIR/cloud-host.sh" \
  "$SCRIPT_DIR/test-gcp.sh"; do
  if [ -f "$f" ] && [ -x "$f" ] && bash -n "$f"; then
    pass "executable + bash -n $(basename "$f")"
  else
    fail "executable + bash -n $(basename "$f")"
  fi
done

if command -v shellcheck >/dev/null 2>&1; then
  if shellcheck -x \
    "$GCP_DIR/create-vm.sh" \
    "$GCP_DIR/snapshot-schedule.sh" \
    "$GCP_DIR/firewall-zero-ingress.sh" \
    "$GCP_DIR/backup-status.sh" \
    "$GCP_DIR/restore-volume.sh" \
    "$GCP_DIR/cloud-host.sh"; then
    pass "shellcheck all gcp scripts"
  else
    fail "shellcheck all gcp scripts"
  fi
else
  echo "INFO: shellcheck not installed; skipped optional lint"
fi

assert_grep "create-vm.sh keeps /data disk on VM delete" 'auto-delete=no' "$GCP_DIR/create-vm.sh"
assert_grep "snapshot-schedule.sh preserves auto snapshots on disk delete" 'keep-auto-snapshots' "$GCP_DIR/snapshot-schedule.sh"

assert_grep "restore-volume.sh uses af-desk-host adopt" 'af-desk-host host adopt --original-retired' "$GCP_DIR/restore-volume.sh"
assert_grep "restore-volume.sh uses af-desk-host resume" 'af-desk-host host resume' "$GCP_DIR/restore-volume.sh"
assert_not_grep "gcp scripts have no legacy codeden binary refs" 'codeden' "$GCP_DIR/restore-volume.sh"

if ! grep -EIn 'GOOGLE_APPLICATION_CREDENTIALS|CLOUDSDK_AUTH_|gcloud[[:space:]]+compute[[:space:]]+snapshots[[:space:]]+create' \
  "$SCRIPT_DIR/provision.sh" "$SCRIPT_DIR/afdesk-hostctl" "$SCRIPT_DIR/systemd/user/"* "$SCRIPT_DIR/systemd/system/afdesk-boot-guard.service"; then
  pass "VM provisioning and systemd units contain zero GCP credentials or snapshot calls"
else
  fail "VM provisioning and systemd units contain zero GCP credentials or snapshot calls"
fi

DRY_VM=$(env -u GCP_PROJECT PATH=/usr/bin:/bin bash "$GCP_DIR/create-vm.sh" --dry-run)
if grep -q 'asia-northeast3-a' <<< "$DRY_VM" && \
   grep -q 'ubuntu-2404-lts-amd64' <<< "$DRY_VM" && \
   grep -q 'device-name=afdesk-data' <<< "$DRY_VM" && \
   grep -q -- '--no-service-account' <<< "$DRY_VM" && \
   grep -q -- '--no-scopes' <<< "$DRY_VM" && \
   grep -q 'agentflow-desk-role=data-volume' <<< "$DRY_VM"; then
  pass "create-vm.sh --dry-run (default Seoul amd64 + afdesk-data + zero SA)"
else
  fail "create-vm.sh --dry-run (default Seoul amd64 + afdesk-data + zero SA)"
fi

DRY_VM_ARM=$(env -u GCP_PROJECT PATH=/usr/bin:/bin bash "$GCP_DIR/create-vm.sh" --dry-run --machine-type t2a-standard-4 --no-address)
if printf '%s\n' "$DRY_VM_ARM" | grep -q 'ubuntu-2404-lts-arm64' && \
   printf '%s\n' "$DRY_VM_ARM" | grep -q -- '--no-address'; then
  pass "create-vm.sh --dry-run --machine-type t2a-standard-4 selects arm64 + --no-address"
else
  fail "create-vm.sh --dry-run --machine-type t2a-standard-4 selects arm64 + --no-address"
fi

if ! bash "$GCP_DIR/create-vm.sh" --dry-run --zone us-central1-a >/dev/null 2>&1; then
  pass "create-vm.sh rejects non-Seoul zone without --allow-non-seoul"
else
  fail "create-vm.sh rejects non-Seoul zone without --allow-non-seoul"
fi

if ! env USER=afdesk bash "$GCP_DIR/create-vm.sh" --dry-run >/dev/null 2>&1; then
  pass "create-vm.sh refuses to run as afdesk user"
else
  fail "create-vm.sh refuses to run as afdesk user"
fi

DRY_SNAP=$(env -u GCP_PROJECT PATH=/usr/bin:/bin bash "$GCP_DIR/snapshot-schedule.sh" --dry-run)
if printf '%s\n' "$DRY_SNAP" | grep -q -- '--daily-schedule' && \
   printf '%s\n' "$DRY_SNAP" | grep -q -- '--max-retention-days=28' && \
   printf '%s\n' "$DRY_SNAP" | grep -q 'add-resource-policies'; then
  pass "snapshot-schedule.sh --dry-run defines daily(28d) attached to /data disk"
else
  fail "snapshot-schedule.sh --dry-run defines daily(28d) attached to /data disk"
fi

DRY_FW=$(env -u GCP_PROJECT PATH=/usr/bin:/bin bash "$GCP_DIR/firewall-zero-ingress.sh" --dry-run --include-ipv6)
if printf '%s\n' "$DRY_FW" | grep -q -- '--action=DENY' && \
   printf '%s\n' "$DRY_FW" | grep -q -- '--source-ranges=0.0.0.0/0' && \
   printf '%s\n' "$DRY_FW" | grep -q -- '--source-ranges=::/0' && \
   printf '%s\n' "$DRY_FW" | grep -q -- '--target-tags=afdesk-vm'; then
  pass "firewall-zero-ingress.sh --dry-run enforces IPv4 + IPv6 zero public ingress on afdesk-vm"
else
  fail "firewall-zero-ingress.sh --dry-run enforces IPv4 + IPv6 zero public ingress on afdesk-vm"
fi

DRY_RESTORE_NEW=$(env -u GCP_PROJECT PATH=/usr/bin:/bin bash "$GCP_DIR/restore-volume.sh" \
  --dry-run --mode new-instance --snapshot afdesk-snap-20261207 --zone asia-northeast3-a)
if printf '%s\n' "$DRY_RESTORE_NEW" | grep -q -- '--source-snapshot=afdesk-snap-20261207' && \
   printf '%s\n' "$DRY_RESTORE_NEW" | grep -q 'device-name=afdesk-data' && \
   printf '%s\n' "$DRY_RESTORE_NEW" | grep -q 'quarantine'; then
  pass "restore-volume.sh --dry-run new-instance creates disk from snapshot + quarantine drill"
else
  fail "restore-volume.sh --dry-run new-instance"
fi

DRY_RESTORE_RB=$(env -u GCP_PROJECT PATH=/usr/bin:/bin bash "$GCP_DIR/restore-volume.sh" \
  --dry-run --mode same-instance-rollback --snapshot afdesk-snap-20261207 --zone asia-northeast3-a --instance afdesk-vm --disk-name afdesk-data-r1)
if printf '%s\n' "$DRY_RESTORE_RB" | grep -q 'detach-disk' && \
   printf '%s\n' "$DRY_RESTORE_RB" | grep -q 'attach-disk' && \
   printf '%s\n' "$DRY_RESTORE_RB" | grep -q 'device-name=afdesk-data-r1'; then
  pass "restore-volume.sh --dry-run same-instance-rollback uses distinct device-name for quarantine"
else
  fail "restore-volume.sh --dry-run same-instance-rollback"
fi

if ! bash "$GCP_DIR/restore-volume.sh" --dry-run --mode new-instance --snapshot BAD_SNAP --zone asia-northeast3-a >/dev/null 2>&1; then
  pass "restore-volume.sh rejects malformed snapshot name"
else
  fail "restore-volume.sh rejects malformed snapshot name"
fi

if ! bash "$GCP_DIR/restore-volume.sh" --dry-run --mode same-instance-rollback --snapshot afdesk-snap-1 --zone asia-northeast3-a >/dev/null 2>&1; then
  pass "restore-volume.sh requires --instance for same-instance-rollback"
else
  fail "restore-volume.sh requires --instance for same-instance-rollback"
fi

TMP_DIR=$(mktemp -d)
trap 'rm -rf "$TMP_DIR"' EXIT
NOW="2026-12-07T12:00:00Z"

cat > "$TMP_DIR/gcp-snaps-fresh.json" <<'EOF'
[
  {
    "name": "afdesk-data-daily-20261207",
    "status": "READY",
    "creationTimestamp": "2026-12-07T10:00:00.000+00:00",
    "sourceDisk": "https://www.googleapis.com/compute/v1/projects/p/zones/asia-northeast3-a/disks/afdesk-vm-data"
  }
]
EOF

cat > "$TMP_DIR/gcp-snaps-boundary.json" <<'EOF'
[
  {
    "name": "afdesk-data-daily-20261206",
    "status": "READY",
    "creationTimestamp": "2026-12-06T12:00:00Z",
    "sourceDisk": "https://www.googleapis.com/compute/v1/projects/p/zones/asia-northeast3-a/disks/afdesk-vm-data"
  }
]
EOF

cat > "$TMP_DIR/gcp-snaps-stale.json" <<'EOF'
[
  {
    "name": "afdesk-data-daily-20261206-old",
    "status": "READY",
    "creationTimestamp": "2026-12-06T11:00:00Z",
    "sourceDisk": "https://www.googleapis.com/compute/v1/projects/p/zones/asia-northeast3-a/disks/afdesk-vm-data"
  }
]
EOF

cat > "$TMP_DIR/gcp-snaps-failed.json" <<'EOF'
[
  {
    "name": "afdesk-data-daily-failed",
    "status": "FAILED",
    "creationTimestamp": "2026-12-07T11:30:00Z"
  }
]
EOF

cat > "$TMP_DIR/gcp-snaps-cmek.json" <<'EOF'
[
  {
    "name": "afdesk-data-cmek",
    "status": "READY",
    "creationTimestamp": "2026-12-07T11:00:00Z",
    "snapshotEncryptionKey": {
      "kmsKeyName": "projects/p/locations/asia-northeast3/keyRings/r/cryptoKeys/k"
    }
  }
]
EOF

printf '[]\n' > "$TMP_DIR/gcp-snaps-empty.json"

FRESH_OUT=$(bash "$GCP_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/gcp-snaps-fresh.json" --now "$NOW" --json)
if python3 -c 'import json,sys; d=json.loads(sys.argv[1]); assert d["ok"] is True and d["latestSnapshot"]=="afdesk-data-daily-20261207"' "$FRESH_OUT"; then
  pass "gcp/backup-status.sh: fresh READY snapshot (2h old) -> exit 0"
else
  fail "gcp/backup-status.sh: fresh READY snapshot (2h old)"
fi

if bash "$GCP_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/gcp-snaps-boundary.json" --now "$NOW" >/dev/null; then
  pass "gcp/backup-status.sh: boundary READY snapshot (24h old) -> exit 0"
else
  fail "gcp/backup-status.sh: boundary READY snapshot (24h old)"
fi

if ! bash "$GCP_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/gcp-snaps-stale.json" --now "$NOW" >/dev/null 2>&1; then
  pass "gcp/backup-status.sh: stale snapshot (25h > 24h) -> exit 1"
else
  fail "gcp/backup-status.sh: stale snapshot (25h > 24h)"
fi

if ! bash "$GCP_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/gcp-snaps-empty.json" --now "$NOW" >/dev/null 2>&1; then
  pass "gcp/backup-status.sh: empty snapshot list -> exit 1"
else
  fail "gcp/backup-status.sh: empty snapshot list"
fi

if ! bash "$GCP_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/gcp-snaps-failed.json" --now "$NOW" >/dev/null 2>&1; then
  pass "gcp/backup-status.sh: FAILED-only snapshot -> exit 1"
else
  fail "gcp/backup-status.sh: FAILED-only snapshot"
fi

if ! bash "$GCP_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/gcp-snaps-fresh.json" --now "$NOW" --require-cmek >/dev/null 2>&1 && \
   bash "$GCP_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/gcp-snaps-cmek.json" --now "$NOW" --require-cmek >/dev/null; then
  pass "gcp/backup-status.sh --require-cmek rejects Google-managed and accepts CMEK"
else
  fail "gcp/backup-status.sh --require-cmek"
fi

CLEAN_VM="$TMP_DIR/clean-vm"
mkdir -p "$CLEAN_VM/home/afdesk" "$CLEAN_VM/root" "$CLEAN_VM/etc/systemd/user" "$CLEAN_VM/etc/systemd/system"
cp "$SCRIPT_DIR/systemd/user/"* "$CLEAN_VM/etc/systemd/user/"
cp "$SCRIPT_DIR/systemd/system/afdesk-boot-guard.service" "$CLEAN_VM/etc/systemd/system/"

if env -u GOOGLE_APPLICATION_CREDENTIALS -u CLOUDSDK_AUTH_CREDENTIAL_FILE_OVERRIDE -u CLOUDSDK_AUTH_ACCESS_TOKEN -u GOOGLE_OAUTH_ACCESS_TOKEN \
   bash "$GCP_DIR/backup-status.sh" --check-vm-no-gcp-creds --vm-root "$CLEAN_VM" >/dev/null; then
  pass "gcp/backup-status.sh --check-vm-no-gcp-creds: clean VM root -> exit 0"
else
  fail "gcp/backup-status.sh --check-vm-no-gcp-creds: clean VM root"
fi

DIRTY_VM="$TMP_DIR/dirty-vm"
cp -a "$CLEAN_VM" "$DIRTY_VM"
mkdir -p "$DIRTY_VM/home/afdesk/.config/gcloud"
printf '{}\n' > "$DIRTY_VM/home/afdesk/.config/gcloud/application_default_credentials.json"
if ! env -u GOOGLE_APPLICATION_CREDENTIALS -u CLOUDSDK_AUTH_CREDENTIAL_FILE_OVERRIDE \
   bash "$GCP_DIR/backup-status.sh" --check-vm-no-gcp-creds --vm-root "$DIRTY_VM" >/dev/null 2>&1; then
  pass "gcp/backup-status.sh --check-vm-no-gcp-creds: rejects ~/.config/gcloud -> exit 1"
else
  fail "gcp/backup-status.sh --check-vm-no-gcp-creds: rejects ~/.config/gcloud"
fi

if ! env GOOGLE_APPLICATION_CREDENTIALS=/tmp/fake-sa.json \
   bash "$GCP_DIR/backup-status.sh" --check-vm-no-gcp-creds --vm-root "$CLEAN_VM" >/dev/null 2>&1; then
  pass "gcp/backup-status.sh --check-vm-no-gcp-creds: rejects GOOGLE_APPLICATION_CREDENTIALS env -> exit 1"
else
  fail "gcp/backup-status.sh --check-vm-no-gcp-creds: rejects GOOGLE_APPLICATION_CREDENTIALS env"
fi

cat > "$TMP_DIR/fw-good.json" <<'EOF'
[
  {
    "name": "afdesk-deny-all-ingress",
    "network": "https://www.googleapis.com/compute/v1/projects/p/global/networks/default",
    "direction": "INGRESS",
    "priority": 100,
    "denied": [{"IPProtocol": "all"}],
    "sourceRanges": ["0.0.0.0/0"],
    "targetTags": ["afdesk-vm"],
    "disabled": false
  },
  {
    "name": "default-allow-ssh",
    "network": "https://www.googleapis.com/compute/v1/projects/p/global/networks/default",
    "direction": "INGRESS",
    "priority": 65534,
    "allowed": [{"IPProtocol": "tcp", "ports": ["22"]}],
    "sourceRanges": ["0.0.0.0/0"],
    "disabled": false
  }
]
EOF

cat > "$TMP_DIR/fw-missing-deny.json" <<'EOF'
[
  {
    "name": "default-allow-ssh",
    "network": "https://www.googleapis.com/compute/v1/projects/p/global/networks/default",
    "direction": "INGRESS",
    "priority": 65534,
    "allowed": [{"IPProtocol": "tcp", "ports": ["22"]}],
    "sourceRanges": ["0.0.0.0/0"],
    "disabled": false
  }
]
EOF

cat > "$TMP_DIR/fw-tag-allow.json" <<'EOF'
[
  {
    "name": "afdesk-deny-all-ingress",
    "network": "https://www.googleapis.com/compute/v1/projects/p/global/networks/default",
    "direction": "INGRESS",
    "priority": 100,
    "denied": [{"IPProtocol": "all"}],
    "sourceRanges": ["0.0.0.0/0"],
    "targetTags": ["afdesk-vm"],
    "disabled": false
  },
  {
    "name": "rogue-allow-tag",
    "network": "https://www.googleapis.com/compute/v1/projects/p/global/networks/default",
    "direction": "INGRESS",
    "priority": 500,
    "allowed": [{"IPProtocol": "tcp", "ports": ["4317"]}],
    "sourceRanges": ["0.0.0.0/0"],
    "targetTags": ["afdesk-vm"],
    "disabled": false
  }
]
EOF

cat > "$TMP_DIR/fw-unshadowed-wide.json" <<'EOF'
[
  {
    "name": "afdesk-deny-all-ingress",
    "network": "https://www.googleapis.com/compute/v1/projects/p/global/networks/default",
    "direction": "INGRESS",
    "priority": 100,
    "denied": [{"IPProtocol": "all"}],
    "sourceRanges": ["0.0.0.0/0"],
    "targetTags": ["afdesk-vm"],
    "disabled": false
  },
  {
    "name": "high-prio-wide-allow",
    "network": "https://www.googleapis.com/compute/v1/projects/p/global/networks/default",
    "direction": "INGRESS",
    "priority": 50,
    "allowed": [{"IPProtocol": "tcp", "ports": ["22"]}],
    "sourceRanges": ["0.0.0.0/0"],
    "disabled": false
  }
]
EOF

if bash "$GCP_DIR/firewall-zero-ingress.sh" --check --firewall-json "$TMP_DIR/fw-good.json" >/dev/null; then
  pass "firewall-zero-ingress.sh --check: priority-100 deny shadowing default-allow-ssh -> exit 0"
else
  fail "firewall-zero-ingress.sh --check: priority-100 deny"
fi

if ! bash "$GCP_DIR/firewall-zero-ingress.sh" --check --firewall-json "$TMP_DIR/fw-missing-deny.json" >/dev/null 2>&1; then
  pass "firewall-zero-ingress.sh --check disable-to-fail: missing deny rule -> exit 1"
else
  fail "firewall-zero-ingress.sh --check disable-to-fail: missing deny rule"
fi

if ! bash "$GCP_DIR/firewall-zero-ingress.sh" --check --firewall-json "$TMP_DIR/fw-tag-allow.json" >/dev/null 2>&1; then
  pass "firewall-zero-ingress.sh --check disable-to-fail: explicit allow on afdesk-vm tag -> exit 1"
else
  fail "firewall-zero-ingress.sh --check disable-to-fail: explicit allow on afdesk-vm tag"
fi

if ! bash "$GCP_DIR/firewall-zero-ingress.sh" --check --firewall-json "$TMP_DIR/fw-unshadowed-wide.json" >/dev/null 2>&1; then
  pass "firewall-zero-ingress.sh --check disable-to-fail: unshadowed priority-50 wide allow -> exit 1"
else
  fail "firewall-zero-ingress.sh --check disable-to-fail: unshadowed priority-50 wide allow"
fi

cat > "$TMP_DIR/fw-good-v6.json" <<'EOF'
[
  {
    "name": "afdesk-deny-all-ingress",
    "network": "https://www.googleapis.com/compute/v1/projects/p/global/networks/default",
    "direction": "INGRESS",
    "priority": 100,
    "denied": [{"IPProtocol": "all"}],
    "sourceRanges": ["0.0.0.0/0"],
    "targetTags": ["afdesk-vm"],
    "disabled": false
  },
  {
    "name": "afdesk-deny-all-ingress-v6",
    "network": "https://www.googleapis.com/compute/v1/projects/p/global/networks/default",
    "direction": "INGRESS",
    "priority": 100,
    "denied": [{"IPProtocol": "all"}],
    "sourceRanges": ["::/0"],
    "targetTags": ["afdesk-vm"],
    "disabled": false
  },
  {
    "name": "default-allow-ssh",
    "network": "https://www.googleapis.com/compute/v1/projects/p/global/networks/default",
    "direction": "INGRESS",
    "priority": 65534,
    "allowed": [{"IPProtocol": "tcp", "ports": ["22"]}],
    "sourceRanges": ["0.0.0.0/0"],
    "disabled": false
  }
]
EOF

if bash "$GCP_DIR/firewall-zero-ingress.sh" --check --include-ipv6 --firewall-json "$TMP_DIR/fw-good-v6.json" >/dev/null; then
  pass "firewall-zero-ingress.sh --check --include-ipv6: accepts both 0.0.0.0/0 and ::/0 deny rules"
else
  fail "firewall-zero-ingress.sh --check --include-ipv6: accepts both 0.0.0.0/0 and ::/0 deny rules"
fi

if ! bash "$GCP_DIR/firewall-zero-ingress.sh" --check --include-ipv6 --firewall-json "$TMP_DIR/fw-good.json" >/dev/null 2>&1; then
  pass "firewall-zero-ingress.sh --check --include-ipv6 disable-to-fail: missing ::/0 deny -> exit 1"
else
  fail "firewall-zero-ingress.sh --check --include-ipv6 disable-to-fail: missing ::/0 deny"
fi

MOCK_BIN="$TMP_DIR/bin"
MOCK_LOG="$TMP_DIR/gcloud-calls.log"
mkdir -p "$MOCK_BIN"

cat > "$MOCK_BIN/gcloud" <<EOF
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "\$*" >> "$MOCK_LOG"
case "\$*" in
  *"compute resource-policies describe "*)
    exit 1
    ;;
  *"compute firewall-rules describe "*)
    exit 1
    ;;
  *"compute firewall-rules list "*)
    cat "$TMP_DIR/fw-good.json"
    ;;
  *"compute snapshots list "*)
    cat "$TMP_DIR/gcp-snaps-fresh.json"
    ;;
  *"compute snapshots describe "*--format=value\(status\)*)
    printf 'READY\n'
    ;;
  *"compute instances describe "*--format=json*)
    printf '{"name":"afdesk-vm","disks":[{"boot":true,"deviceName":"persistent-disk-0"},{"boot":false,"deviceName":"afdesk-data"}]}\n'
    ;;
  *)
    exit 0
    ;;
esac
EOF
chmod +x "$MOCK_BIN/gcloud"

: > "$MOCK_LOG"
env PATH="$MOCK_BIN:$PATH" bash "$GCP_DIR/create-vm.sh" --project test-proj >/dev/null
if grep -q 'compute disks create afdesk-vm-data .*--zone=asia-northeast3-a .*--labels=agentflow-desk-role=data-volume' "$MOCK_LOG" && \
   grep -q 'compute instances create afdesk-vm .*--image-family=ubuntu-2404-lts-amd64 .*device-name=afdesk-data.*--no-service-account --no-scopes' "$MOCK_LOG"; then
  pass "mocked gcloud: create-vm.sh creates /data disk and Seoul VM with device-name=afdesk-data + zero SA"
else
  fail "mocked gcloud: create-vm.sh"
fi

: > "$MOCK_LOG"
env PATH="$MOCK_BIN:$PATH" bash "$GCP_DIR/snapshot-schedule.sh" --project test-proj >/dev/null
if grep -q 'compute resource-policies create snapshot-schedule afdesk-data-daily-28d .*--max-retention-days=28' "$MOCK_LOG" && \
   [ "$(grep -c 'compute disks add-resource-policies' "$MOCK_LOG")" -eq 1 ] && \
   grep -q 'compute disks add-resource-policies afdesk-vm-data .*--resource-policies=afdesk-data-daily-28d$' "$MOCK_LOG"; then
  pass "mocked gcloud: snapshot-schedule.sh attaches exactly one daily schedule to /data"
else
  fail "mocked gcloud: snapshot-schedule.sh"
fi

: > "$MOCK_LOG"
env PATH="$MOCK_BIN:$PATH" bash "$GCP_DIR/firewall-zero-ingress.sh" --project test-proj >/dev/null
if grep -q 'compute firewall-rules create afdesk-deny-all-ingress .*--action=DENY .*--target-tags=afdesk-vm' "$MOCK_LOG" && \
   grep -q 'compute firewall-rules list ' "$MOCK_LOG"; then
  pass "mocked gcloud: firewall-zero-ingress.sh creates deny rule and passes post-apply audit"
else
  fail "mocked gcloud: firewall-zero-ingress.sh"
fi

: > "$MOCK_LOG"
MOCK_BACKUP_OUT=$(env PATH="$MOCK_BIN:$PATH" bash "$GCP_DIR/backup-status.sh" --project test-proj --now "$NOW" --json)
if grep -q 'compute snapshots list --filter=labels.agentflow-desk-role=data-volume --format=json --project=test-proj' "$MOCK_LOG" && \
   python3 -c 'import json,sys; d=json.loads(sys.argv[1]); assert d["ok"] is True' "$MOCK_BACKUP_OUT"; then
  pass "mocked gcloud: gcp/backup-status.sh queries snapshots and verifies RPO <= 24h"
else
  fail "mocked gcloud: gcp/backup-status.sh"
fi

: > "$MOCK_LOG"
env PATH="$MOCK_BIN:$PATH" bash "$GCP_DIR/restore-volume.sh" \
  --project test-proj \
  --mode same-instance-rollback \
  --snapshot afdesk-data-daily-20261207 \
  --zone asia-northeast3-a \
  --instance afdesk-vm \
  --disk-name afdesk-data-restored-1 >/dev/null
if grep -q 'compute snapshots describe afdesk-data-daily-20261207' "$MOCK_LOG" && \
   grep -q 'compute disks create afdesk-data-restored-1 .*--source-snapshot=afdesk-data-daily-20261207' "$MOCK_LOG" && \
   grep -q 'compute instances stop afdesk-vm' "$MOCK_LOG" && \
   grep -q 'compute instances detach-disk afdesk-vm .*--device-name=afdesk-data' "$MOCK_LOG" && \
   grep -q 'compute instances attach-disk afdesk-vm .*--disk=afdesk-data-restored-1 --device-name=afdesk-data-restored-1' "$MOCK_LOG" && \
   grep -q 'compute instances start afdesk-vm' "$MOCK_LOG"; then
  pass "mocked gcloud: restore-volume.sh executes full same-instance-rollback sequence"
else
  fail "mocked gcloud: restore-volume.sh"
fi

MOCK_BIN_EXISTING="$TMP_DIR/bin-existing"
mkdir -p "$MOCK_BIN_EXISTING"
cat > "$MOCK_BIN_EXISTING/gcloud" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
  *"compute disks describe "*)
    echo "https://www.googleapis.com/compute/v1/projects/test-proj/regions/asia-northeast3/resourcePolicies/${ATTACHED_POLICY:-afdesk-data-daily-28d}"
    ;;
  *"compute disks add-resource-policies "*) exit 1 ;;
  *"compute resource-policies describe afdesk-data-daily-28d "*)
    printf '{"snapshotSchedulePolicy":{"retentionPolicy":{"maxRetentionDays":28,"onSourceDiskDelete":"KEEP_AUTO_SNAPSHOTS"},"schedule":{"dailySchedule":{"daysInCycle":1,"startTime":"18:00"}},"snapshotProperties":{"storageLocations":["asia-northeast3"]}}}\n'
    ;;
  *)
    exit 0
    ;;
esac
EOF
chmod +x "$MOCK_BIN_EXISTING/gcloud"

if env PATH="$MOCK_BIN_EXISTING:$PATH" bash "$GCP_DIR/snapshot-schedule.sh" --project test-proj >/dev/null; then
  pass "mocked gcloud: snapshot-schedule.sh does not reattach a matching policy"
else
  fail "mocked gcloud: snapshot-schedule.sh accepts matching existing policies"
fi

MOCK_BIN_DRIFT="$TMP_DIR/bin-drift"
mkdir -p "$MOCK_BIN_DRIFT"
cat > "$MOCK_BIN_DRIFT/gcloud" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
  *"compute resource-policies describe afdesk-data-daily-28d "*)
    printf '{"snapshotSchedulePolicy":{"retentionPolicy":{"maxRetentionDays":3,"onSourceDiskDelete":"KEEP_AUTO_SNAPSHOTS"},"schedule":{"dailySchedule":{"daysInCycle":1,"startTime":"18:00"}},"snapshotProperties":{"storageLocations":["asia-northeast3"]}}}\n'
    ;;
  *)
    exit 0
    ;;
esac
EOF
chmod +x "$MOCK_BIN_DRIFT/gcloud"

if ! env PATH="$MOCK_BIN_DRIFT:$PATH" bash "$GCP_DIR/snapshot-schedule.sh" --project test-proj >/dev/null 2>&1; then
  pass "mocked gcloud: snapshot-schedule.sh rejects drifted existing policy retention (3d != 28d)"
else
  fail "mocked gcloud: snapshot-schedule.sh rejects drifted existing policy retention"
fi

DRY_CLOUD_UP=$(bash "$GCP_DIR/cloud-host.sh" up --project test-proj --dry-run)
if printf '%s\n' "$DRY_CLOUD_UP" | grep -q 'create-vm.sh --project test-proj --zone asia-northeast3-a' && \
   printf '%s\n' "$DRY_CLOUD_UP" | grep -q 'firewall-zero-ingress.sh --project test-proj' && \
   printf '%s\n' "$DRY_CLOUD_UP" | grep -q '35.235.240.0/20'; then
  pass "cloud-host.sh up --dry-run prints Seoul zero-ingress + IAP bootstrap plan"
else
  fail "cloud-host.sh up --dry-run"
fi

DRY_DEPLOY=$(bash "$GCP_DIR/cloud-host.sh" deploy --project test-proj --dry-run)
if grep -q 'afdesk-hostctl deploy --release' <<< "$DRY_DEPLOY" && \
   grep -q '35.235.240.0/20' <<< "$DRY_DEPLOY" && \
   grep -q 'firewall-zero-ingress.sh --check --project test-proj' <<< "$DRY_DEPLOY"; then
  pass "cloud-host.sh deploy --dry-run prints the IAP window and the hostctl command"
else
  fail "cloud-host.sh deploy --dry-run"
fi

DEPLOY_REPO="$TMP_DIR/deploy-repo"
DEPLOY_CONFIG="server-rs/crates/af-desk-server/src/config.rs"
mkdir -p "$DEPLOY_REPO/deploy" "$DEPLOY_REPO/skills" "$DEPLOY_REPO/.cargo" "$DEPLOY_REPO/design/tokens" "$DEPLOY_REPO/$(dirname "$DEPLOY_CONFIG")"
cp -R "$SCRIPT_DIR" "$DEPLOY_REPO/deploy/vm"
cp "$SCRIPT_DIR/../../.cargo/config.toml" "$DEPLOY_REPO/.cargo/config.toml"
cp "$SCRIPT_DIR/../../$DEPLOY_CONFIG" "$DEPLOY_REPO/$DEPLOY_CONFIG"
cp "$SCRIPT_DIR/../../design/tokens/colors.json" "$DEPLOY_REPO/design/tokens/colors.json"
cp "$SCRIPT_DIR/../../design/tokens/primitives.json" "$DEPLOY_REPO/design/tokens/primitives.json"
cp "$SCRIPT_DIR/../../design/tokens/spacing.json" "$DEPLOY_REPO/design/tokens/spacing.json"
printf 'x\n' > "$DEPLOY_REPO/skills/x"
deploy_git() {
  git -C "$DEPLOY_REPO" -c user.name=t -c user.email=t@example.invalid -c commit.gpgsign=false -c core.hooksPath=/dev/null "$@"
}
deploy_git init -q
deploy_git add -A
deploy_git commit -q -m one
deploy_git commit -q --allow-empty -m two
deploy_git update-ref refs/remotes/origin/main HEAD
DEPLOY_SHA=$(deploy_git rev-parse HEAD)

MOCK_BIN_DEPLOY="$TMP_DIR/bin-deploy"
mkdir -p "$MOCK_BIN_DEPLOY"
cat > "$MOCK_BIN_DEPLOY/gcloud" <<EOF
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "\$*" >> "$MOCK_LOG"
case "\$*" in
  *"compute firewall-rules list "*) [ "\${FAKE_FIREWALL:-}" != audit ] || exit 9; cat "\${FAKE_FW_JSON:-$TMP_DIR/fw-good-v6.json}" ;;
  *"compute firewall-rules delete "*) [ "\${FAKE_FIREWALL:-}" != delete ] || exit 9 ;;
  *"compute scp "*) tar -tzf "\$3" > "$TMP_DIR/deploy-files.txt" ;;
  *"compute ssh "*"sudo -n true"*) ;;
  *"compute ssh "*) cat > "$TMP_DIR/deploy-remote.sh"; exit "\${FAKE_DEPLOY_CODE:-0}" ;;
esac
EOF
chmod +x "$MOCK_BIN_DEPLOY/gcloud"

run_cloud_deploy() {
  : > "$MOCK_LOG"
  env PATH="$MOCK_BIN_DEPLOY:$PATH" FAKE_DEPLOY_CODE="$1" FAKE_FIREWALL="${2:-}" bash "$DEPLOY_REPO/deploy/vm/gcp/cloud-host.sh" \
    deploy --project test-proj --desk-home "$TMP_DIR/desk-home-deploy"
}

for code in 0 1 3 4; do
  rc=0
  run_cloud_deploy "$code" >/dev/null 2>&1 || rc=$?
  opened=$(grep -n 'firewall-rules create afdesk-bootstrap-iap-ssh .*--source-ranges=35.235.240.0/20' "$MOCK_LOG" | cut -d: -f1)
  handed=$(grep -n 'compute ssh .*BUILD_NUMBER=2 ' "$MOCK_LOG" | cut -d: -f1)
  closed=$(grep -n 'firewall-rules delete afdesk-bootstrap-iap-ssh' "$MOCK_LOG" | cut -d: -f1)
  audited=$(grep -n 'firewall-rules list ' "$MOCK_LOG" | cut -d: -f1)
  if [ "$rc" -eq "$code" ] && [ "${opened:-0}" -gt 0 ] && [ "${opened:-0}" -lt "${handed:-0}" ] && \
     [ "${handed:-0}" -lt "${closed:-0}" ] && [ "${closed:-0}" -lt "${audited:-0}" ]; then
    pass "mocked gcloud: cloud-host.sh deploy returns $code and closes the IAP rule"
  else
    fail "mocked gcloud: cloud-host.sh deploy returns $code and closes the IAP rule (rc=$rc open=$opened ssh=$handed delete=$closed audit=$audited)"
  fi
done
for case in 0:audit:5 0:delete:5 3:audit:3 4:delete:4; do
  IFS=: read -r code broken wanted <<< "$case"
  rc=0
  run_cloud_deploy "$code" "$broken" > "$TMP_DIR/deploy-out.txt" 2>&1 || rc=$?
  if [ "$rc" -eq "$wanted" ] && grep -q "^afdesk-hostctl deploy exit code: $code$" "$TMP_DIR/deploy-out.txt" && \
     grep -q '^FAIL: .*afdesk-bootstrap-iap-ssh' "$TMP_DIR/deploy-out.txt" && grep -q 'firewall-rules list ' "$MOCK_LOG"; then
    pass "mocked gcloud: a failed firewall $broken does not hide deploy result $code"
  else
    fail "mocked gcloud: a failed firewall $broken does not hide deploy result $code (rc=$rc)"
  fi
done
if bash -n "$TMP_DIR/deploy-remote.sh" && \
   grep -q "^/usr/local/sbin/afdesk-hostctl deploy --release " "$TMP_DIR/deploy-remote.sh" && \
   grep -q "RELEASE_SHA='$DEPLOY_SHA'" "$MOCK_LOG" && \
   grep -q '^./vm/afdesk-release.py$' "$TMP_DIR/deploy-files.txt" && \
   grep -q '^./desk/.cargo/config.toml$' "$TMP_DIR/deploy-files.txt" && \
   grep -q '^./desk/design/tokens/colors.json$' "$TMP_DIR/deploy-files.txt" && \
   grep -q '^./desk/design/tokens/primitives.json$' "$TMP_DIR/deploy-files.txt" && \
   grep -q '^./desk/design/tokens/spacing.json$' "$TMP_DIR/deploy-files.txt" && \
   grep -Fq '(cd "$WORK/desk" && cargo +"$RUST_VERSION" build ' "$TMP_DIR/deploy-remote.sh" && \
   ! grep -q 'install .*/usr/local/bin' "$TMP_DIR/deploy-remote.sh"; then
  pass "mocked gcloud: cloud-host.sh deploy builds the main commit and hands the bundle to hostctl"
else
  fail "mocked gcloud: cloud-host.sh deploy builds the main commit and hands the bundle to hostctl"
fi

sed 's/"afdesk-vm"/"staging-vm"/g' "$TMP_DIR/fw-good-v6.json" > "$TMP_DIR/fw-staging-v6.json"
: > "$MOCK_LOG"
if env PATH="$MOCK_BIN_DEPLOY:$PATH" FAKE_FW_JSON="$TMP_DIR/fw-staging-v6.json" bash "$DEPLOY_REPO/deploy/vm/gcp/cloud-host.sh" \
    deploy --init-layout --instance staging-vm --project test-proj --desk-home "$TMP_DIR/desk-home-deploy" >/dev/null 2>&1 && \
   grep -Eq 'firewall-rules create afdesk-iap-staging-vm-[0-9a-f]{8} .*--target-tags=staging-vm' "$MOCK_LOG" && \
   grep -Eq 'firewall-rules delete afdesk-iap-staging-vm-[0-9a-f]{8} ' "$MOCK_LOG" && \
   grep -Eq 'firewall-rules list --project=test-proj' "$MOCK_LOG" && \
   grep -Fq 'bash "$WORK/vm/provision.sh" --gcp-iap-ssh' "$TMP_DIR/deploy-remote.sh"; then
  pass "cloud-host.sh deploy --init-layout --instance uses hashed IAP rule, instance tag, and --gcp-iap-ssh"
else
  fail "cloud-host.sh deploy --init-layout --instance uses hashed IAP rule, instance tag, and --gcp-iap-ssh"
fi

LONG_INSTANCE="my-very-long-instance-name-with-many-characters-0123456789abcde"
DRY_CLOUD_LONG=$(bash "$GCP_DIR/cloud-host.sh" up --project test-proj --instance "$LONG_INSTANCE" --dry-run)
LONG_RULE=$(printf '%s\n' "$DRY_CLOUD_LONG" | sed -nE 's/.*\((afdesk-iap-[a-z0-9-]+-[0-9a-f]{8}),.*/\1/p' | head -n 1)
if [ -n "$LONG_RULE" ] && [ "${#LONG_RULE}" -le 63 ] && \
   grep -q -- "--tag ${LONG_INSTANCE}" <<< "$DRY_CLOUD_LONG"; then
  pass "cloud-host.sh caps custom IAP_RULE_NAME within 63 chars and isolates --tag"
else
  fail "cloud-host.sh caps custom IAP_RULE_NAME within 63 chars and isolates --tag (rule='$LONG_RULE')"
fi

DRY_FW_CUSTOM=$(env -u GCP_PROJECT PATH=/usr/bin:/bin bash "$GCP_DIR/firewall-zero-ingress.sh" --dry-run --include-ipv6 --tag "$LONG_INSTANCE")
if printf '%s\n' "$DRY_FW_CUSTOM" | grep -Eq 'firewall-rules create afdesk-deny-[a-z0-9-]+-[0-9a-f]{8} ' && \
   printf '%s\n' "$DRY_FW_CUSTOM" | grep -Eq 'firewall-rules create afdesk-deny-[a-z0-9-]+-[0-9a-f]{8}-v6 ' && \
   ! printf '%s\n' "$DRY_FW_CUSTOM" | grep -q 'afdesk-deny-all-ingress'; then
  pass "firewall-zero-ingress.sh isolates deny rule names for custom --tag"
else
  fail "firewall-zero-ingress.sh isolates deny rule names for custom --tag"
fi

if ! grep -Eq -- '--data-disk-size|--boot-disk-size' <<< "$DRY_CLOUD_UP" && \
   DRY_CLOUD_SIZED=$(bash "$GCP_DIR/cloud-host.sh" up --project test-proj --instance staging-vm --data-disk-size 200GB --boot-disk-size 50GB --dry-run) && \
   grep -q -- '--data-disk-size 200GB' <<< "$DRY_CLOUD_SIZED" && \
   grep -q -- '--boot-disk-size 50GB' <<< "$DRY_CLOUD_SIZED" && \
   grep -Eq 'afdesk-iap-staging-vm-[0-9a-f]{8}' <<< "$DRY_CLOUD_SIZED"; then
  pass "cloud-host.sh up --dry-run forwards optional disk sizes and hashed IAP rule"
else
  fail "cloud-host.sh up --dry-run forwards optional disk sizes and hashed IAP rule"
fi

DISK_SIZE_VALID=1
: > "$MOCK_LOG"
for bad_size_args in \
  "--data-disk-size --dry-run" \
  "--data-disk-size 0GB" \
  "--boot-disk-size 50GiB" \
  "--data-disk-size 100MB"; do
  rc=0
  env PATH="$MOCK_BIN_DEPLOY:$PATH" bash "$GCP_DIR/cloud-host.sh" up \
    --project test-proj --desk-home "$TMP_DIR/desk-home-bad-size" $bad_size_args >/dev/null 2>&1 || rc=$?
  if [ "$rc" -ne 2 ]; then
    DISK_SIZE_VALID=0
  fi
done
if [ "$DISK_SIZE_VALID" -eq 1 ] && [ ! -s "$MOCK_LOG" ]; then
  pass "cloud-host.sh rejects invalid disk size values with exit 2 and zero gcloud calls"
else
  fail "cloud-host.sh rejects invalid disk size values with exit 2 and zero gcloud calls"
fi

assert_grep "afdesk-server.service sets AF_BIN=/usr/local/bin/af" '^Environment=AF_BIN=/usr/local/bin/af$' "$SCRIPT_DIR/systemd/user/afdesk-server.service"
assert_not_grep "nftables-afdesk.conf remains vendor-neutral without GCP IAP CIDR" '35\.235\.240\.0/20' "$SCRIPT_DIR/firewall/nftables-afdesk.conf"

RENDER_FN="$TMP_DIR/render-nft.sh"
sed -n '/^render_nftables_rules() {$/,/^}$/p' "$SCRIPT_DIR/provision.sh" > "$RENDER_FN"
NFT_DEFAULT=$(bash -c "SCRIPT_DIR='$SCRIPT_DIR' LIMA_REHEARSAL=0 GCP_IAP_SSH=0; . '$RENDER_FN'; render_nftables_rules")
NFT_GCP=$(bash -c "SCRIPT_DIR='$SCRIPT_DIR' LIMA_REHEARSAL=0 GCP_IAP_SSH=1; . '$RENDER_FN'; render_nftables_rules")
if ! grep -q '35\.235\.240\.0/20' <<< "$NFT_DEFAULT" && \
   grep -Fq 'add rule inet afdesk_filter input ip saddr 35.235.240.0/20 tcp dport 22 accept' <<< "$NFT_GCP"; then
  pass "provision.sh --gcp-iap-ssh conditionally appends GCP IAP SSH nftables rule"
else
  fail "provision.sh --gcp-iap-ssh conditionally appends GCP IAP SSH nftables rule"
fi

QUAR_SNIPPET="$TMP_DIR/quar-snippet.sh"
sed -n '/^BOOT_MODE=/,/^systemctl start "user@/p' "$SCRIPT_DIR/provision.sh" > "$QUAR_SNIPPET"
QUAR_OUT=$(bash -c "set -euo pipefail; cat() { printf 'quarantine\n'; }; . '$QUAR_SNIPPET'")
ADOPT_OUT=$(bash -c "set -euo pipefail; cat() { printf 'adopting\n'; }; . '$QUAR_SNIPPET'")
if grep -q 'quarantine' <<< "$QUAR_OUT" && ! grep -q 'user@' <<< "$QUAR_OUT" && \
   grep -q 'adopting' <<< "$ADOPT_OUT" && ! grep -q 'user@' <<< "$ADOPT_OUT"; then
  pass "provision.sh skips af scope init and user start in quarantine and adopting"
else
  fail "provision.sh skips af scope init and user start in quarantine and adopting"
fi

EARLY_PENDING_SNIPPET="$TMP_DIR/early-pending.sh"
sed -n '/^DATA_DEV="\/dev\/disk\/by-id\/google-\${DEVICE_NAME}"$/,/^export DEBIAN_FRONTEND=noninteractive$/p' "$GCP_DIR/cloud-host.sh" |
  sed -e 's|/var/lib/afdesk/init-binding-pending|'"$TMP_DIR"'/var-lib/init-binding-pending|g' \
      -e 's|/var/lib/afdesk/binding\.json|'"$TMP_DIR"'/var-lib/binding.json|g' \
      -e 's|/var/lib/afdesk|'"$TMP_DIR"'/var-lib|g' \
      -e 's|"/dev/disk/by-id/google-\${DEVICE_NAME}"|"$DATA_DEV"|g' \
      -e 's|! -b "\$DATA_DEV"|! -e "$DATA_DEV"|g' \
      -e '$d' > "$EARLY_PENDING_SNIPPET"

DISK_SNIPPET="$TMP_DIR/disk-snippet.sh"
{
  cat "$EARLY_PENDING_SNIPPET"
  sed -n '/^if \[ ! -b "\$DATA_DEV" \]; then$/,/^if \[ "\$HOST_MODE" = "boot-hold" \]; then$/p' "$GCP_DIR/cloud-host.sh" |
    sed -e 's|/var/lib/afdesk/init-binding-pending|'"$TMP_DIR"'/var-lib/init-binding-pending|g' \
        -e 's|/var/lib/afdesk/binding\.json|'"$TMP_DIR"'/var-lib/binding.json|g' \
        -e 's|/var/lib/afdesk|'"$TMP_DIR"'/var-lib|g' \
        -e 's|/usr/local/sbin/afdesk-hostctl|'"$TMP_DIR"'/disk-stub/afdesk-hostctl|g' \
        -e 's|! -b "\$DATA_DEV"|! -e "$DATA_DEV"|g' \
        -e '$d'
} > "$DISK_SNIPPET"
DISK_STUB="$TMP_DIR/disk-stub"
mkdir -p "$DISK_STUB" "$TMP_DIR/work/vm" "$TMP_DIR/var-lib"
cat > "$DISK_STUB/lsblk" <<'EOF'
#!/usr/bin/env bash
[ -n "${FAKE_SERIAL:-}" ] && printf '%s\n' "$FAKE_SERIAL"
exit 0
EOF
cat > "$DISK_STUB/mkfs.ext4" <<'EOF'
#!/usr/bin/env bash
printf 'MKFS %s\n' "$*" >> "$DISK_LOG"
prev=""
for arg in "$@"; do
  if [ "$prev" = "-U" ]; then
    printf '%s' "$arg" > "$MKFS_UUID_FILE"
    break
  fi
  prev="$arg"
done
EOF
cat > "$DISK_STUB/blkid" <<'EOF'
#!/usr/bin/env bash
case "$*" in
  *"-s TYPE"*)
    [ -n "${FAKE_BLKID_TYPE_RC:-}" ] && [ "$FAKE_BLKID_TYPE_RC" -ne 0 ] && exit "$FAKE_BLKID_TYPE_RC"
    [ -n "${FAKE_BLKID_TYPE:-}" ] && printf '%s\n' "$FAKE_BLKID_TYPE"
    exit 0
    ;;
  *"-s UUID"*)
    if [ -n "${FAKE_UUID:-}" ]; then
      printf '%s\n' "$FAKE_UUID"
    elif [ -f "${MKFS_UUID_FILE:-}" ]; then
      printf '%s\n' "$(cat "$MKFS_UUID_FILE")"
    fi
    exit 0
    ;;
esac
exit 1
EOF
cat > "$DISK_STUB/install" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
cat > "$DISK_STUB/afdesk-hostctl" <<'EOF'
#!/usr/bin/env bash
printf 'mode=%s\n' "${FAKE_HOST_MODE:-boot-hold}"
EOF
cat > "$TMP_DIR/work/vm/provision.sh" <<'EOF'
#!/usr/bin/env bash
printf 'PROV %s\n' "$*" >> "$DISK_LOG"
if [ "${FAKE_PROV_FAIL:-0}" -eq 1 ]; then
  exit 1
fi
if [ "${FAKE_WRITE_BINDING:-1}" -eq 1 ]; then
  printf '{}\n' > "$BINDING_DST"
fi
EOF
chmod +x "$DISK_STUB/lsblk" "$DISK_STUB/blkid" "$DISK_STUB/mkfs.ext4" "$DISK_STUB/install" "$DISK_STUB/afdesk-hostctl" "$TMP_DIR/work/vm/provision.sh"
BLANK_DEV="$TMP_DIR/blank.img"
dd if=/dev/zero of="$BLANK_DEV" bs=1024 count=4 status=none

run_disk_case() {
  : > "$TMP_DIR/disk.log"
  env PATH="$DISK_STUB:$PATH" DISK_LOG="$TMP_DIR/disk.log" WORK="$TMP_DIR/work" \
    MKFS_UUID_FILE="$TMP_DIR/mkfs.uuid" \
    BINDING_DST="$TMP_DIR/var-lib/binding.json" \
    NEW_DATA_DISK="$1" DATA_DEV="$2" \
    FAKE_BLKID_TYPE="${3:-}" FAKE_BLKID_TYPE_RC="${4:-2}" \
    FAKE_PROV_FAIL="${5:-0}" FAKE_WRITE_BINDING="${6:-1}" \
    FAKE_HOST_MODE="${7:-boot-hold}" \
    FAKE_SERIAL="${8:-serial-a}" FAKE_UUID="${9:-}" \
    bash -c "set -euo pipefail; . '$DISK_SNIPPET'"
}

rm -f "$TMP_DIR/var-lib/init-binding-pending" "$TMP_DIR/var-lib/binding.json" "$TMP_DIR/mkfs.uuid"
if ! run_disk_case 1 "$BLANK_DEV" "" 2 1 0 boot-hold serial-a "" >/dev/null 2>&1 && \
   [ -f "$TMP_DIR/var-lib/init-binding-pending" ] && \
   [ -f "$TMP_DIR/mkfs.uuid" ] && \
   PENDING_SAVED_UUID=$(cat "$TMP_DIR/mkfs.uuid") && \
   [ -n "$PENDING_SAVED_UUID" ] && \
   [ "$(stat -f '%Lp' "$TMP_DIR/var-lib/init-binding-pending" 2>/dev/null || stat -c '%a' "$TMP_DIR/var-lib/init-binding-pending")" = "600" ] && \
   grep -qx 'serial=serial-a' "$TMP_DIR/var-lib/init-binding-pending" && \
   grep -qx "uuid=${PENDING_SAVED_UUID}" "$TMP_DIR/var-lib/init-binding-pending" && \
   grep -q "^MKFS -L afdesk-data -U ${PENDING_SAVED_UUID} " "$TMP_DIR/disk.log" && \
   run_disk_case 0 "$BLANK_DEV" "ext4" 0 0 1 boot-hold serial-a "$PENDING_SAVED_UUID" >/dev/null 2>&1 && \
   ! grep -q '^MKFS ' "$TMP_DIR/disk.log" && \
   grep -q '^PROV --gcp-iap-ssh ' "$TMP_DIR/disk.log" && \
   grep -q -- '--init-binding' "$TMP_DIR/disk.log" && \
   [ -f "$TMP_DIR/var-lib/binding.json" ] && \
   [ ! -e "$TMP_DIR/var-lib/init-binding-pending" ]; then
  pass "cloud-host.sh pre-generates UUID, formats with mkfs.ext4 -U, and recovers strictly matching retries"
else
  fail "cloud-host.sh pre-generates UUID, formats with mkfs.ext4 -U, and recovers strictly matching retries"
fi

MISMATCH_OK=1
for bad_disk in "serial-b:uuid-1" "serial-a:uuid-2"; do
  IFS=: read -r bser buuid <<< "$bad_disk"
  rm -f "$TMP_DIR/var-lib/binding.json"
  printf 'serial=serial-a\nuuid=uuid-1\n' > "$TMP_DIR/var-lib/init-binding-pending"
  chmod 0600 "$TMP_DIR/var-lib/init-binding-pending"
  if ! run_disk_case 0 "$BLANK_DEV" "ext4" 0 0 0 boot-hold "$bser" "$buuid" >/dev/null 2>&1 || \
     grep -q '^MKFS ' "$TMP_DIR/disk.log" || \
     grep -q -- '--init-binding' "$TMP_DIR/disk.log"; then
    MISMATCH_OK=0
  fi
done
if [ "$MISMATCH_OK" -eq 1 ]; then
  pass "cloud-host.sh refuses --init-binding when pending serial or uuid mismatches"
else
  fail "cloud-host.sh refuses --init-binding when pending serial or uuid mismatches"
fi

rm -f "$TMP_DIR/var-lib/binding.json"
printf 'serial=serial-a\n' > "$TMP_DIR/var-lib/init-binding-pending"
chmod 0600 "$TMP_DIR/var-lib/init-binding-pending"
if run_disk_case 0 "$BLANK_DEV" "ext4" 0 0 0 boot-hold serial-a uuid-9 >/dev/null 2>&1 && \
   ! grep -q '^MKFS ' "$TMP_DIR/disk.log" && \
   ! grep -q -- '--init-binding' "$TMP_DIR/disk.log" && \
   [ -f "$TMP_DIR/var-lib/init-binding-pending" ]; then
  pass "cloud-host.sh refuses --init-binding when pending marker lacks uuid"
else
  fail "cloud-host.sh refuses --init-binding when pending marker lacks uuid"
fi

QUAR_MODES_OK=1
for hmode in quarantine adopting; do
  rm -f "$TMP_DIR/var-lib/init-binding-pending" "$TMP_DIR/var-lib/binding.json"
  QUAR_UP_ERR="$TMP_DIR/quar-up-${hmode}.err"
  if run_disk_case 0 "$BLANK_DEV" "ext4" 0 0 0 "$hmode" serial-a uuid-1 >/dev/null 2>"$QUAR_UP_ERR" || \
     grep -q '^MKFS ' "$TMP_DIR/disk.log" || \
     ! grep -q '^PROV --gcp-iap-ssh ' "$TMP_DIR/disk.log" || \
     grep -q -- '--init-binding' "$TMP_DIR/disk.log" || \
     ! grep -q "$hmode" "$QUAR_UP_ERR" || \
     ! grep -q 'af-desk-host host adopt --original-retired' "$QUAR_UP_ERR" || \
     ! grep -q 'af hold --global --pause' "$QUAR_UP_ERR" || \
     ! grep -q 'af status --all --board' "$QUAR_UP_ERR" || \
     ! grep -q 'af-desk-host host adopt --commit' "$QUAR_UP_ERR" || \
     ! grep -q 'af-desk-host host resume' "$QUAR_UP_ERR" || \
     ! grep -q 'cloud-host.sh up' "$QUAR_UP_ERR" || \
     grep -q 'check journalctl' "$QUAR_UP_ERR"; then
    QUAR_MODES_OK=0
  fi
done
if [ "$QUAR_MODES_OK" -eq 1 ]; then
  pass "cloud-host.sh skips --init-binding on existing ext4 and prints full adopt+rerun steps for quarantine/adopting"
else
  fail "cloud-host.sh skips --init-binding on existing ext4 and prints full adopt+rerun steps for quarantine/adopting"
fi

DISK_REFUSE_OK=1
for bad_case in \
  ":2" \
  "xfs:0" \
  ":1"; do
  IFS=: read -r ftype frc <<< "$bad_case"
  REFUSE_ERR="$TMP_DIR/refuse.err"
  if run_disk_case 0 "$BLANK_DEV" "$ftype" "$frc" 0 0 boot-hold serial-a uuid-1 >/dev/null 2>"$REFUSE_ERR" || \
     grep -q '^MKFS ' "$TMP_DIR/disk.log" || \
     { [ "$frc" -ne 1 ] && { ! grep -q 'init-binding-pending' "$REFUSE_ERR" || ! grep -q -- '-U <UUID>' "$REFUSE_ERR"; }; }; then
    DISK_REFUSE_OK=0
  fi
done
if [ "$DISK_REFUSE_OK" -eq 1 ]; then
  pass "cloud-host.sh refuses to format existing blank, non-ext4, and blkid-error disks with -U recovery hint"
else
  fail "cloud-host.sh refuses to format existing blank, non-ext4, and blkid-error disks with -U recovery hint"
fi

BASH32_BIN="$TMP_DIR/bin-bash32"
mkdir -p "$BASH32_BIN"
cat > "$BASH32_BIN/gcloud" <<EOF
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "\$*" >> "$MOCK_LOG"
case "\$*" in
  *"compute firewall-rules list "*) cat "$TMP_DIR/fw-good-v6.json" ;;
  *"compute instances describe "*--format=value\(status\)*) ;;
  *"compute disks describe "*--format=value\(name\)*) ;;
  *"compute instances describe "*--format=json*) printf '{}\n' ;;
esac
EOF
chmod +x "$BASH32_BIN/gcloud"
: > "$MOCK_LOG"
BASH32_ERR="$TMP_DIR/bash32.err"
env PATH="$BASH32_BIN:$PATH" /bin/bash "$GCP_DIR/cloud-host.sh" up \
  --project test-proj --desk-home "$TMP_DIR/desk-home-bash32" >/dev/null 2>"$BASH32_ERR" || true
if ! grep -q 'unbound variable' "$BASH32_ERR" && \
   grep -q 'compute disks create afdesk-vm-data ' "$MOCK_LOG" && \
   grep -q 'compute instances create afdesk-vm ' "$MOCK_LOG"; then
  pass "cloud-host.sh up handles empty CREATE_EXTRA under /bin/bash 3.2"
else
  fail "cloud-host.sh up handles empty CREATE_EXTRA under /bin/bash 3.2"
fi

: > "$MOCK_LOG"
env PATH="$BASH32_BIN:$PATH" bash "$GCP_DIR/cloud-host.sh" up \
  --project test-proj --data-disk-size 200GB --boot-disk-size 50GB \
  --desk-home "$TMP_DIR/desk-home-sized" >/dev/null 2>&1 || true
if grep -q 'compute disks create afdesk-vm-data .*--size=200GB' "$MOCK_LOG" && \
   grep -q 'compute instances create afdesk-vm .*--boot-disk-size=50GB' "$MOCK_LOG"; then
  pass "mocked gcloud: cloud-host.sh up passes --data-disk-size and --boot-disk-size to create-vm.sh"
else
  fail "mocked gcloud: cloud-host.sh up passes --data-disk-size and --boot-disk-size to create-vm.sh"
fi

deploy_git commit -q --allow-empty -m not-main
if ! run_cloud_deploy 0 >/dev/null 2>&1 && [ ! -s "$MOCK_LOG" ]; then
  pass "cloud-host.sh deploy refuses a commit that is not on main before opening the firewall"
else
  fail "cloud-host.sh deploy refuses a commit that is not on main before opening the firewall"
fi

if ! grep -Eq 'release/\{?af,?.*af-desk-(server|host).*/usr/local/bin' "$GCP_DIR/cloud-host.sh" && \
   grep -Fq -- '--first-release "$WORK/release"' "$GCP_DIR/cloud-host.sh"; then
  pass "cloud-host.sh up installs the server through the release layout"
else
  fail "cloud-host.sh up installs the server through the release layout"
fi

REG_HOME="$TMP_DIR/desk-home-reg"
if bash "$GCP_DIR/cloud-host.sh" register \
  --desk-home "$REG_HOME" \
  --id gcp-seoul \
  --label "서울 클라우드 (GCP)" \
  --destination "afdesk@100.64.10.20" \
  --ssh-key "$REG_HOME/id_ed25519_attach" \
  --project test-proj && \
  [ "$(jq -r '.activeTarget' "$REG_HOME/cloud-hosts.json")" = "local" ] && \
  [ "$(jq -r '.hosts[0].destination' "$REG_HOME/cloud-hosts.json")" = "afdesk@100.64.10.20" ] && \
  bash "$GCP_DIR/cloud-host.sh" use-cloud --desk-home "$REG_HOME" --id gcp-seoul && \
  [ "$(jq -r '.activeTarget' "$REG_HOME/cloud-hosts.json")" = "gcp-seoul" ] && \
  bash "$GCP_DIR/cloud-host.sh" use-local --desk-home "$REG_HOME" && \
  [ "$(jq -r '.activeTarget' "$REG_HOME/cloud-hosts.json")" = "local" ]; then
  pass "cloud-host.sh register + use-cloud + use-local updates cloud-hosts.json"
else
  fail "cloud-host.sh register + use-cloud + use-local"
fi

echo "Summary: passed=$PASS_COUNT failed=$FAIL_COUNT"
[ "$FAIL_COUNT" -eq 0 ]
