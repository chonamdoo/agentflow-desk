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

assert_grep "create-vm.sh defaults to asia-northeast3-a" 'ZONE="asia-northeast3-a"' "$GCP_DIR/create-vm.sh"
assert_grep "create-vm.sh uses ubuntu-2404-lts image family" 'ubuntu-2404-lts-' "$GCP_DIR/create-vm.sh"
assert_grep "create-vm.sh sets device-name=afdesk-data" 'DEVICE_NAME="afdesk-data"' "$GCP_DIR/create-vm.sh"
assert_grep "create-vm.sh detaches service account and scopes" '--no-service-account' "$GCP_DIR/create-vm.sh"
assert_grep "create-vm.sh passes --no-scopes" '--no-scopes' "$GCP_DIR/create-vm.sh"
assert_grep "create-vm.sh keeps /data disk on VM delete" 'auto-delete=no' "$GCP_DIR/create-vm.sh"

assert_grep "snapshot-schedule.sh defaults to asia-northeast3" 'REGION="asia-northeast3"' "$GCP_DIR/snapshot-schedule.sh"
assert_grep "snapshot-schedule.sh retains daily snapshots for four weeks" '--max-retention-days=28' "$GCP_DIR/snapshot-schedule.sh"
assert_grep "snapshot-schedule.sh preserves auto snapshots on disk delete" 'keep-auto-snapshots' "$GCP_DIR/snapshot-schedule.sh"

assert_grep "firewall-zero-ingress.sh enforces DENY INGRESS all" '--action=DENY' "$GCP_DIR/firewall-zero-ingress.sh"
assert_grep "firewall-zero-ingress.sh targets afdesk-vm tag" 'NETWORK_TAG="afdesk-vm"' "$GCP_DIR/firewall-zero-ingress.sh"

assert_grep "restore-volume.sh uses af-desk-host adopt" 'af-desk-host host adopt --original-retired' "$GCP_DIR/restore-volume.sh"
assert_grep "restore-volume.sh uses af-desk-host resume" 'af-desk-host host resume' "$GCP_DIR/restore-volume.sh"
assert_not_grep "gcp scripts have no legacy codeden binary refs" 'codeden' "$GCP_DIR/restore-volume.sh"

if ! grep -EIn 'GOOGLE_APPLICATION_CREDENTIALS|CLOUDSDK_AUTH_|gcloud[[:space:]]+compute[[:space:]]+snapshots[[:space:]]+create' \
  "$SCRIPT_DIR/provision.sh" "$SCRIPT_DIR/afdesk-hostctl" "$SCRIPT_DIR/systemd/user/"* "$SCRIPT_DIR/systemd/system/afdesk-boot-guard.service"; then
  pass "VM provisioning and systemd units contain zero GCP credentials or snapshot calls"
else
  fail "VM provisioning and systemd units contain zero GCP credentials or snapshot calls"
fi

assert_grep "gcp/README.md documents asia-northeast3 Seoul" 'asia-northeast3' "$GCP_DIR/README.md"
assert_grep "gcp/README.md documents Developer Program credit guidance" 'Developer Program' "$GCP_DIR/README.md"
assert_grep "gcp/README.md documents UD2 API-key checklist" 'ANTHROPIC_API_KEY' "$GCP_DIR/README.md"
assert_grep "deploy/vm/README.md includes GCP Seoul section" 'asia-northeast3' "$SCRIPT_DIR/README.md"
assert_grep "deploy/vm/README.md includes UD2 API-key checklist" 'UD2 API-key' "$SCRIPT_DIR/README.md"

DRY_VM=$(env -u GCP_PROJECT PATH=/usr/bin:/bin bash "$GCP_DIR/create-vm.sh" --dry-run)
if printf '%s\n' "$DRY_VM" | grep -q 'asia-northeast3-a' && \
   printf '%s\n' "$DRY_VM" | grep -q 'ubuntu-2404-lts-amd64' && \
   printf '%s\n' "$DRY_VM" | grep -q 'device-name=afdesk-data' && \
   printf '%s\n' "$DRY_VM" | grep -q -- '--no-service-account' && \
   printf '%s\n' "$DRY_VM" | grep -q -- '--no-scopes' && \
   printf '%s\n' "$DRY_VM" | grep -q 'agentflow-desk-role=data-volume'; then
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
if printf '%s\n' "$DRY_DEPLOY" | grep -q 'afdesk-hostctl deploy --release' && \
   printf '%s\n' "$DRY_DEPLOY" | grep -q '35.235.240.0/20' && \
   printf '%s\n' "$DRY_DEPLOY" | grep -q 'firewall-zero-ingress.sh --check --project test-proj'; then
  pass "cloud-host.sh deploy --dry-run prints the IAP window and the hostctl command"
else
  fail "cloud-host.sh deploy --dry-run"
fi

DEPLOY_REPO="$TMP_DIR/deploy-repo"
DEPLOY_CONFIG="server-rs/crates/af-desk-server/src/config.rs"
mkdir -p "$DEPLOY_REPO/deploy" "$DEPLOY_REPO/skills" "$DEPLOY_REPO/$(dirname "$DEPLOY_CONFIG")"
cp -R "$SCRIPT_DIR" "$DEPLOY_REPO/deploy/vm"
cp "$SCRIPT_DIR/../../$DEPLOY_CONFIG" "$DEPLOY_REPO/$DEPLOY_CONFIG"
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
  *"compute firewall-rules list "*) [ "\${FAKE_FIREWALL:-}" != audit ] || exit 9; cat "$TMP_DIR/fw-good-v6.json" ;;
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
   ! grep -q 'install .*/usr/local/bin' "$TMP_DIR/deploy-remote.sh"; then
  pass "mocked gcloud: cloud-host.sh deploy builds the main commit and hands the bundle to hostctl"
else
  fail "mocked gcloud: cloud-host.sh deploy builds the main commit and hands the bundle to hostctl"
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
