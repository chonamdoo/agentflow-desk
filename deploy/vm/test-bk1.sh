#!/usr/bin/env bash
set -euo pipefail
umask 0022

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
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

for f in \
  "$SCRIPT_DIR/backup-status.sh" \
  "$SCRIPT_DIR/restore-volume.sh" \
  "$SCRIPT_DIR/test-bk1.sh"; do
  if [ -f "$f" ] && bash -n "$f"; then
    pass "bash -n $(basename "$f")"
  else
    fail "bash -n $(basename "$f") (missing or syntax error)"
  fi
done

if python3 - "$SCRIPT_DIR/aws/dlm-snapshot-policy.json" "$SCRIPT_DIR/aws/dlm-iam-policy.json" <<'PY'
import json, sys
with open(sys.argv[1], "r", encoding="utf-8") as fh:
    dlm = json.load(fh)
with open(sys.argv[2], "r", encoding="utf-8") as fh:
    iam = json.load(fh)

assert dlm["PolicyType"] == "EBS_SNAPSHOT_MANAGEMENT"
assert dlm["ResourceTypes"] == ["VOLUME"]
tags = dlm["TargetTags"]
assert {"Key": "AgentFlowDeskRole", "Value": "data-volume"} in tags
schedules = {s["Name"]: s for s in dlm["Schedules"]}
assert "daily-7d" in schedules and "weekly-4w" in schedules
assert schedules["daily-7d"]["CreateRule"]["Interval"] == 24
assert schedules["daily-7d"]["CreateRule"]["IntervalUnit"] == "HOURS"
assert schedules["daily-7d"]["RetainRule"]["Count"] == 7
assert schedules["weekly-4w"]["CreateRule"]["Interval"] == 168
assert schedules["weekly-4w"]["CreateRule"]["IntervalUnit"] == "HOURS"
assert schedules["weekly-4w"]["RetainRule"]["Count"] == 4

assert iam["TrustPolicy"]["Statement"][0]["Principal"]["Service"] == "dlm.amazonaws.com"
actions = []
for stmt in iam["PermissionsPolicy"]["Statement"]:
    act = stmt["Action"]
    actions.extend(act if isinstance(act, list) else [act])
assert "ec2:CreateSnapshot" in actions
assert "ec2:DeleteSnapshot" in actions
assert "*" not in actions and "iam:*" not in actions
PY
then
  pass "aws DLM snapshot policy (daily 7 + weekly 4, data-volume tag) & least-privilege IAM policy"
else
  fail "aws DLM snapshot policy & IAM policy"
fi

TMP_DIR=$(mktemp -d)
trap 'rm -rf "$TMP_DIR"' EXIT

NOW="2026-11-27T12:00:00Z"

cat > "$TMP_DIR/snaps-fresh.json" <<'EOF'
{
  "Snapshots": [
    {
      "SnapshotId": "snap-0aaa1111222233334",
      "State": "completed",
      "Encrypted": true,
      "StartTime": "2026-11-27T10:00:00Z"
    }
  ]
}
EOF

cat > "$TMP_DIR/snaps-boundary-24h.json" <<'EOF'
{
  "Snapshots": [
    {
      "SnapshotId": "snap-0bbb1111222233334",
      "State": "completed",
      "Encrypted": true,
      "StartTime": "2026-11-26T12:00:00Z"
    }
  ]
}
EOF

cat > "$TMP_DIR/snaps-stale-25h.json" <<'EOF'
{
  "Snapshots": [
    {
      "SnapshotId": "snap-0ccc1111222233334",
      "State": "completed",
      "Encrypted": true,
      "StartTime": "2026-11-26T11:00:00Z"
    }
  ]
}
EOF

cat > "$TMP_DIR/snaps-empty.json" <<'EOF'
{
  "Snapshots": []
}
EOF

cat > "$TMP_DIR/snaps-error-only.json" <<'EOF'
{
  "Snapshots": [
    {
      "SnapshotId": "snap-0ddd1111222233334",
      "State": "error",
      "Encrypted": true,
      "StartTime": "2026-11-27T11:30:00Z"
    }
  ]
}
EOF

cat > "$TMP_DIR/snaps-unencrypted.json" <<'EOF'
{
  "Snapshots": [
    {
      "SnapshotId": "snap-0eee1111222233334",
      "State": "completed",
      "Encrypted": false,
      "StartTime": "2026-11-27T11:30:00Z"
    }
  ]
}
EOF

cat > "$TMP_DIR/snaps-stale-completed-plus-fresh-error.json" <<'EOF'
{
  "Snapshots": [
    {
      "SnapshotId": "snap-0fff1111222233334",
      "State": "completed",
      "Encrypted": true,
      "StartTime": "2026-11-26T08:00:00Z"
    },
    {
      "SnapshotId": "snap-0fff2222333344445",
      "State": "error",
      "Encrypted": true,
      "StartTime": "2026-11-27T11:00:00Z"
    }
  ]
}
EOF

if [ -x "$SCRIPT_DIR/backup-status.sh" ]; then
  FRESH_OUT=$(bash "$SCRIPT_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/snaps-fresh.json" --now "$NOW" --json || true)
  if bash "$SCRIPT_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/snaps-fresh.json" --now "$NOW" >/dev/null && \
     python3 -c 'import json,sys; d=json.loads(sys.argv[1]); assert d["ok"] is True and d["latestSnapshotId"]=="snap-0aaa1111222233334"' "$FRESH_OUT"; then
    pass "backup-status.sh: fresh encrypted snapshot (2h old) -> exit 0"
  else
    fail "backup-status.sh: fresh encrypted snapshot (2h old) -> exit 0"
  fi

  if bash "$SCRIPT_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/snaps-boundary-24h.json" --now "$NOW" >/dev/null; then
    pass "backup-status.sh: boundary snapshot (exact 24h old) -> exit 0"
  else
    fail "backup-status.sh: boundary snapshot (exact 24h old) -> exit 0"
  fi

  if ! bash "$SCRIPT_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/snaps-stale-25h.json" --now "$NOW" >/dev/null 2>&1; then
    pass "backup-status.sh: stale snapshot (25h old > 24h) -> exit 1"
  else
    fail "backup-status.sh: stale snapshot (25h old > 24h) -> exit 1"
  fi

  if ! bash "$SCRIPT_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/snaps-empty.json" --now "$NOW" >/dev/null 2>&1; then
    pass "backup-status.sh: empty snapshot list -> exit 1"
  else
    fail "backup-status.sh: empty snapshot list -> exit 1"
  fi

  if ! bash "$SCRIPT_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/snaps-error-only.json" --now "$NOW" >/dev/null 2>&1; then
    pass "backup-status.sh: error-only snapshot -> exit 1"
  else
    fail "backup-status.sh: error-only snapshot -> exit 1"
  fi

  if ! bash "$SCRIPT_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/snaps-unencrypted.json" --now "$NOW" >/dev/null 2>&1; then
    pass "backup-status.sh: unencrypted completed snapshot -> exit 1"
  else
    fail "backup-status.sh: unencrypted completed snapshot -> exit 1"
  fi

  if ! bash "$SCRIPT_DIR/backup-status.sh" --snapshots-json "$TMP_DIR/snaps-stale-completed-plus-fresh-error.json" --now "$NOW" >/dev/null 2>&1; then
    pass "backup-status.sh: stale completed + fresh error -> exit 1"
  else
    fail "backup-status.sh: stale completed + fresh error -> exit 1"
  fi

  CLEAN_VM="$TMP_DIR/clean-vm"
  mkdir -p "$CLEAN_VM/home/afdesk" "$CLEAN_VM/root" "$CLEAN_VM/etc/systemd/user" "$CLEAN_VM/etc/systemd/system"
  cp "$SCRIPT_DIR/systemd/user/"* "$CLEAN_VM/etc/systemd/user/"
  cp "$SCRIPT_DIR/systemd/system/afdesk-boot-guard.service" "$CLEAN_VM/etc/systemd/system/"
  if env -u AWS_ACCESS_KEY_ID -u AWS_SECRET_ACCESS_KEY -u AWS_SESSION_TOKEN -u AWS_PROFILE -u AWS_SHARED_CREDENTIALS_FILE \
     bash "$SCRIPT_DIR/backup-status.sh" --check-vm-no-aws-creds --vm-root "$CLEAN_VM" >/dev/null; then
    pass "backup-status.sh --check-vm-no-aws-creds: clean VM root + deploy units -> exit 0"
  else
    fail "backup-status.sh --check-vm-no-aws-creds: clean VM root + deploy units -> exit 0"
  fi

  DIRTY_VM="$TMP_DIR/dirty-vm"
  cp -a "$CLEAN_VM" "$DIRTY_VM"
  mkdir -p "$DIRTY_VM/home/afdesk/.aws"
  printf '[default]\naws_access_key_id = FAKE\n' > "$DIRTY_VM/home/afdesk/.aws/credentials"
  if ! env -u AWS_ACCESS_KEY_ID -u AWS_SECRET_ACCESS_KEY -u AWS_SESSION_TOKEN -u AWS_PROFILE -u AWS_SHARED_CREDENTIALS_FILE \
     bash "$SCRIPT_DIR/backup-status.sh" --check-vm-no-aws-creds --vm-root "$DIRTY_VM" >/dev/null 2>&1; then
    pass "backup-status.sh --check-vm-no-aws-creds: rejects ~/.aws/credentials on VM -> exit 1"
  else
    fail "backup-status.sh --check-vm-no-aws-creds: rejects ~/.aws/credentials on VM -> exit 1"
  fi

  if ! env AWS_ACCESS_KEY_ID=AKIAFAKEEXAMPLE \
     bash "$SCRIPT_DIR/backup-status.sh" --check-vm-no-aws-creds --vm-root "$CLEAN_VM" >/dev/null 2>&1; then
    pass "backup-status.sh --check-vm-no-aws-creds: rejects AWS_ACCESS_KEY_ID env -> exit 1"
  else
    fail "backup-status.sh --check-vm-no-aws-creds: rejects AWS_ACCESS_KEY_ID env -> exit 1"
  fi
else
  fail "backup-status.sh missing or not executable"
fi

if ! grep -EIn 'AWS_ACCESS_KEY_ID|AWS_SECRET_ACCESS_KEY|aws[[:space:]]+ec2[[:space:]]+create-snapshot' \
  "$SCRIPT_DIR/provision.sh" "$SCRIPT_DIR/afdesk-hostctl" "$SCRIPT_DIR/systemd/user/"* "$SCRIPT_DIR/systemd/system/afdesk-boot-guard.service"; then
  pass "VM provisioning and units contain zero AWS credentials or snapshot calls"
else
  fail "VM provisioning and units contain zero AWS credentials or snapshot calls"
fi

if [ -x "$SCRIPT_DIR/restore-volume.sh" ]; then
  DRY_NEW=$(bash "$SCRIPT_DIR/restore-volume.sh" \
    --dry-run \
    --mode new-instance \
    --snapshot-id snap-0123456789abcdef0 \
    --availability-zone ap-northeast-2a \
    --kms-key-id alias/afdesk-data)
  if printf '%s\n' "$DRY_NEW" | grep -q -- '--encrypted' && \
     printf '%s\n' "$DRY_NEW" | grep -q -- '--volume-type gp3' && \
     printf '%s\n' "$DRY_NEW" | grep -q 'alias/afdesk-data' && \
     printf '%s\n' "$DRY_NEW" | grep -q 'quarantine'; then
    pass "restore-volume.sh: new-instance dry-run enforces encrypted gp3 + KMS + quarantine reminder"
  else
    fail "restore-volume.sh: new-instance dry-run"
  fi

  DRY_ROLLBACK=$(bash "$SCRIPT_DIR/restore-volume.sh" \
    --dry-run \
    --mode same-instance-rollback \
    --snapshot-id snap-0123456789abcdef0 \
    --availability-zone ap-northeast-2a \
    --instance-id i-0123456789abcdef0)
  if printf '%s\n' "$DRY_ROLLBACK" | grep -q 'detach-volume' && \
     printf '%s\n' "$DRY_ROLLBACK" | grep -q 'attach-volume' && \
     printf '%s\n' "$DRY_ROLLBACK" | grep -q 'i-0123456789abcdef0'; then
    pass "restore-volume.sh: same-instance-rollback dry-run plans stop/detach/attach"
  else
    fail "restore-volume.sh: same-instance-rollback dry-run"
  fi

  if ! bash "$SCRIPT_DIR/restore-volume.sh" --dry-run --mode new-instance --snapshot-id bad-snap --availability-zone ap-northeast-2a >/dev/null 2>&1; then
    pass "restore-volume.sh: rejects malformed snapshot-id"
  else
    fail "restore-volume.sh: rejects malformed snapshot-id"
  fi

  if ! bash "$SCRIPT_DIR/restore-volume.sh" --dry-run --mode same-instance-rollback --snapshot-id snap-0123456789abcdef0 --availability-zone ap-northeast-2a >/dev/null 2>&1; then
    pass "restore-volume.sh: requires --instance-id for same-instance-rollback"
  else
    fail "restore-volume.sh: requires --instance-id for same-instance-rollback"
  fi
else
  fail "restore-volume.sh missing or not executable"
fi

DRILL_DOC="$SCRIPT_DIR/RESTORE-DRILL.md"
if [ -f "$DRILL_DOC" ] && \
   grep -q 'quarantine' "$DRILL_DOC" && \
   grep -q 'af-desk-host host adopt --original-retired' "$DRILL_DOC" && \
   grep -q 'af hold --global --pause' "$DRILL_DOC" && \
   grep -q 'af-desk-host host adopt --commit' "$DRILL_DOC" && \
   grep -q 'af-desk-host host resume' "$DRILL_DOC" && \
   ! grep -q 'codeden host ' "$DRILL_DOC" && \
   ! grep -q 'codeden host ' "$SCRIPT_DIR/restore-volume.sh" && \
   grep -q 'boot-hold' "$DRILL_DOC" && \
   grep -q 'ENOSPC' "$DRILL_DOC" && \
   grep -q 'cmp' "$DRILL_DOC" && \
   grep -q 'restore_paused' "$DRILL_DOC" && \
   grep -q 'personal_web_sessions' "$DRILL_DOC" && \
   grep -q 'personal_action_approvals' "$DRILL_DOC" && \
   grep -q 'resume-after-restore' "$DRILL_DOC" && \
   grep -q 'Static / offline contract checks' "$DRILL_DOC" && \
   grep -q 'Live restore drill elapsed timings' "$DRILL_DOC"; then
  pass "RESTORE-DRILL.md covers full EV-3 restore, rollback, ENOSPC, adopt, and PA19 post-restore safety procedure"
else
  fail "RESTORE-DRILL.md missing required EV-3 or PA19 post-restore sections"
fi

echo "Summary: passed=$PASS_COUNT failed=$FAIL_COUNT"
[ "$FAIL_COUNT" -eq 0 ]
