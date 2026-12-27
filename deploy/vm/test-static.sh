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

# 1. Syntax checks (bash -n on all scripts, shellcheck if installed).
for f in \
  "$SCRIPT_DIR/afdesk-hostctl" \
  "$SCRIPT_DIR/provision.sh" \
  "$SCRIPT_DIR/check-scope.sh" \
  "$SCRIPT_DIR/check-sockets.sh" \
  "$SCRIPT_DIR/check-state-root.sh" \
  "$SCRIPT_DIR/test-static.sh"; do
  if bash -n "$f"; then
    pass "bash -n $(basename "$f")"
  else
    fail "bash -n $(basename "$f")"
  fi
done

if command -v shellcheck >/dev/null 2>&1; then
  if shellcheck -x -P "$SCRIPT_DIR" \
    "$SCRIPT_DIR/afdesk-hostctl" \
    "$SCRIPT_DIR/provision.sh" \
    "$SCRIPT_DIR/check-scope.sh" \
    "$SCRIPT_DIR/check-sockets.sh" \
    "$SCRIPT_DIR/check-state-root.sh"; then
    pass "shellcheck all scripts"
  else
    fail "shellcheck all scripts"
  fi
else
  echo "INFO: shellcheck not installed; skipped optional lint"
fi

# 2. versions.env contract: exact commit pins, never 'latest'.
assert_grep "versions.env pins AF_CORE_SHA (40-char hex)" '^AF_CORE_SHA="[0-9a-f]{40}"$' "$SCRIPT_DIR/versions.env"
assert_grep "versions.env pins DESK_SHA (40-char hex)" '^DESK_SHA="[0-9a-f]{40}"$' "$SCRIPT_DIR/versions.env"
assert_grep "versions.env pins APP_QA_SHA (59af2f5...)" '^APP_QA_SHA="59af2f5[0-9a-f]{33}"$' "$SCRIPT_DIR/versions.env"
assert_not_grep "versions.env has no 'latest'" 'latest' "$SCRIPT_DIR/versions.env"

# 3. Systemd unit directives (§5.2, §6.3, §7.4, PF-0).
BOOT_UNIT="$SCRIPT_DIR/systemd/system/afdesk-boot-guard.service"
USER_DROPIN="$SCRIPT_DIR/systemd/system/user@.service.d/afdesk-boot-guard.conf"
SERVER_UNIT="$SCRIPT_DIR/systemd/user/afdesk-server.service"
RECON_SVC="$SCRIPT_DIR/systemd/user/afdesk-reconcile-all.service"
RECON_TMR="$SCRIPT_DIR/systemd/user/afdesk-reconcile-all.timer"

assert_grep "boot-guard Type=oneshot" '^Type=oneshot$' "$BOOT_UNIT"
assert_grep "boot-guard UMask=0022" '^UMask=0022$' "$BOOT_UNIT"
assert_grep "boot-guard ExecStart afdesk-hostctl boot-guard" '^ExecStart=/usr/local/sbin/afdesk-hostctl boot-guard$' "$BOOT_UNIT"
assert_grep "boot-guard Before=user@" '^Before=user@__AFDESK_UID__\.service$' "$BOOT_UNIT"

assert_grep "user@.service drop-in Requires=afdesk-boot-guard.service" '^Requires=afdesk-boot-guard\.service$' "$USER_DROPIN"
assert_grep "user@.service drop-in After=afdesk-boot-guard.service" '^After=afdesk-boot-guard\.service$' "$USER_DROPIN"

for u in "$SERVER_UNIT" "$RECON_SVC" "$RECON_TMR"; do
  name=$(basename "$u")
  assert_grep "$name ConditionUser=afdesk" '^ConditionUser=afdesk$' "$u"
  assert_grep "$name ConditionPathExists=/run/afdesk/start-ok" '^ConditionPathExists=/run/afdesk/start-ok$' "$u"
done

for u in "$SERVER_UNIT" "$RECON_SVC"; do
  name=$(basename "$u")
  assert_grep "$name UMask=0022" '^UMask=0022$' "$u"
  assert_not_grep "$name has no AGENT_FLOW_STATE_ROOT" 'AGENT_FLOW_STATE_ROOT' "$u"
  assert_not_grep "$name has no XDG_STATE_HOME" 'XDG_STATE_HOME' "$u"
done

assert_grep "server unit enables AFDESK_HEADLESS_HOST=1" '^Environment=AFDESK_HEADLESS_HOST=1$' "$SERVER_UNIT"
assert_grep "server unit enables AFDESK_TAILSCALE_MOBILE=1" '^Environment=AFDESK_TAILSCALE_MOBILE=1$' "$SERVER_UNIT"
assert_grep "server unit passes CODEDEN_GIT_CREDENTIAL_FILE path" '^Environment=CODEDEN_GIT_CREDENTIAL_FILE=/etc/afdesk/git-credential$' "$SERVER_UNIT"
assert_grep "server unit invokes pure-Rust af-desk-server" '^ExecStart=/opt/afdesk/current/af-desk-server ' "$SERVER_UNIT"
assert_grep "server unit reads the migrations of the selected release" '^ExecStart=.* --migrations-dir /opt/afdesk/current/drizzle$' "$SERVER_UNIT"
assert_grep "server unit stays off while server-hold exists" '^ConditionPathExists=!/var/lib/afdesk/deploy/server-hold$' "$SERVER_UNIT"
assert_not_grep "server unit does not invoke legacy codeden" '/usr/local/bin/codeden' "$SERVER_UNIT"
assert_not_grep "server unit does not pass legacy --no-open flag" '--no-open' "$SERVER_UNIT"
assert_not_grep "server unit does not pass legacy --tailscale-mobile flag" '--tailscale-mobile' "$SERVER_UNIT"
assert_grep "server unit Restart=always" '^Restart=always$' "$SERVER_UNIT"
refusal_exit=$(sed -n 's/^pub const EXIT_UNKNOWN_MIGRATIONS: u8 = \([0-9][0-9]*\);$/\1/p' "$SCRIPT_DIR/../../server-rs/crates/af-protocol/src/host_mode.rs")
assert_grep "server unit does not restart after the unknown migration refusal" "^RestartPreventExitStatus=${refusal_exit:?}\$" "$SERVER_UNIT"
assert_not_grep "server unit does not enable remoteAccess" 'AFDESK_REMOTE_ACCESS' "$SERVER_UNIT"
assert_not_grep "server unit has no plaintext AFDESK_VAULT_KEY fallback" 'AFDESK_VAULT_KEY' "$SERVER_UNIT"
if [ ! -e "$SCRIPT_DIR/systemd/user/afdesk-runner.service" ]; then
  pass "legacy afdesk-runner.service is removed"
else
  fail "legacy afdesk-runner.service must stay removed"
fi
assert_not_grep "server unit does not reference legacy afdesk-runner.service" 'afdesk-runner\.service' "$SERVER_UNIT"
assert_not_grep "provision.sh does not reference legacy afdesk-runner.service" 'afdesk-runner\.service' "$SCRIPT_DIR/provision.sh"
assert_not_grep "check-scope.sh does not reference legacy afdesk-runner.service" 'afdesk-runner\.service' "$SCRIPT_DIR/check-scope.sh"
assert_not_grep "check-state-root.sh does not reference legacy afdesk-runner.service" 'afdesk-runner\.service' "$SCRIPT_DIR/check-state-root.sh"

if python3 - "$SERVER_UNIT" "$SCRIPT_DIR/sudoers/afdesk-hostctl" <<'PY'
import re, shlex, sys
allowed_value_flags = {
    "--host", "--port", "--attach-port", "--token-file", "--version",
    "--host-mode", "--host-mode-file", "--instance-id", "--legacy-upstream",
    "--shadow-log", "--allowed-origin", "--resume-cmd", "--home",
    "--lock-home", "--legacy-home", "--data-dir", "--web-dir", "--migrations-dir",
}
allowed_bool_flags = {"--headless-host"}
with open(sys.argv[1], "r", encoding="utf-8") as fh:
    unit_text = fh.read()
exec_lines = [l.strip() for l in unit_text.splitlines() if l.strip().startswith("ExecStart=")]
assert len(exec_lines) == 1, f"expected 1 ExecStart line, got {len(exec_lines)}"
tokens = shlex.split(exec_lines[0].split("=", 1)[1])
assert tokens[0] == "/opt/afdesk/current/af-desk-server", f"unexpected binary: {tokens[0]}"
parsed = {}
idx = 1
while idx < len(tokens):
    flag = tokens[idx]
    if flag in allowed_bool_flags:
        parsed.setdefault(flag, []).append(True)
        idx += 1
    elif flag in allowed_value_flags:
        assert idx + 1 < len(tokens), f"missing value for {flag}"
        parsed.setdefault(flag, []).append(tokens[idx + 1])
        idx += 2
    else:
        raise AssertionError(f"unsupported af-desk-server flag: {flag}")
resume_cmds = parsed.get("--resume-cmd", [])
assert len(resume_cmds) == 1, f"expected exactly 1 --resume-cmd, got {len(resume_cmds)}"
assert "--legacy-upstream" not in parsed, "--resume-cmd cannot be combined with --legacy-upstream"
resume_cmd = resume_cmds[0]
assert resume_cmd, "--resume-cmd must not be empty"
assert not re.search(r"[;&|`$><()\r\n'\"]", resume_cmd), f"unexpected shell syntax in --resume-cmd: {resume_cmd}"
resume_tokens = shlex.split(resume_cmd)
assert resume_tokens == ["/usr/bin/sudo", "-n", "/usr/local/sbin/afdesk-hostctl", "resume"], (
    f"unexpected --resume-cmd tokens: {resume_tokens}"
)
target_cmd = " ".join(resume_tokens[2:])
with open(sys.argv[2], "r", encoding="utf-8") as fh:
    sudoers_lines = [l.strip() for l in fh if l.strip() and not l.strip().startswith("#")]
rule_lines = [l for l in sudoers_lines if not l.startswith("Defaults")]
assert len(rule_lines) == 1 and "NOPASSWD:" in rule_lines[0]
allowed_sudo_cmds = [c.strip() for c in rule_lines[0].split("NOPASSWD:", 1)[1].split(",")]
assert target_cmd in allowed_sudo_cmds, f"--resume-cmd target '{target_cmd}' not in sudoers: {allowed_sudo_cmds}"
assert not re.search(r"^(NoNewPrivileges|RestrictSUIDSGID|PrivateUsers)\s*=\s*(yes|true|1)\s*$", unit_text, re.M | re.I), (
    "sandbox directive blocks sudo in --resume-cmd"
)
PY
then
  pass "server unit ExecStart flags and --resume-cmd match config.rs and sudoers"
else
  fail "server unit ExecStart flags and --resume-cmd match config.rs and sudoers"
fi

assert_grep "reconcile timer AccuracySec=1s" '^AccuracySec=1s$' "$RECON_TMR"
assert_grep "reconcile timer OnBootSec=30s" '^OnBootSec=30s$' "$RECON_TMR"
assert_grep "reconcile timer OnUnitActiveSec=10s" '^OnUnitActiveSec=10s$' "$RECON_TMR"
assert_grep "reconcile service runs af reconcile --all --timeout 5" '^ExecStart=/usr/local/bin/af reconcile --all --timeout 5$' "$RECON_SVC"

# 4. SSHD config & authorized_keys templates (§3.3).
SSHD_CONF="$SCRIPT_DIR/ssh/99-afdesk.conf"
AUTH_TMPL="$SCRIPT_DIR/ssh/authorized_keys.template"

assert_grep "sshd AuthorizedKeysFile /etc/ssh/authorized_keys.d/%u" 'AuthorizedKeysFile /etc/ssh/authorized_keys\.d/%u' "$SSHD_CONF"
assert_not_grep "sshd does not reference ~/.ssh/authorized_keys" '\.ssh/authorized_keys' "$SSHD_CONF"
assert_grep "sshd disables PasswordAuthentication" '^PasswordAuthentication no$' "$SSHD_CONF"
assert_grep "sshd disables PermitRootLogin" '^PermitRootLogin no$' "$SSHD_CONF"
assert_grep "sshd disables PermitUserEnvironment" '^PermitUserEnvironment no$' "$SSHD_CONF"

assert_grep "authorized_keys template has restrict,port-forwarding,permitopen=127.0.0.1:4327" \
  'restrict,port-forwarding,permitopen="127\.0\.0\.1:4327"' "$AUTH_TMPL"
assert_grep "authorized_keys template has af-desk-host session issue forced command" \
  'command="/usr/local/bin/af-desk-host session issue --scope desktop:attach --json"' "$AUTH_TMPL"
assert_not_grep "authorized_keys template has no legacy codeden reference" '/usr/local/bin/codeden' "$AUTH_TMPL"
assert_grep "authorized_keys template has CLI key entry" 'no-port-forwarding.*afdesk-cli' "$AUTH_TMPL"
assert_not_grep "authorized_keys template has no permitopen to 4317" 'permitopen="127\.0\.0\.1:4317"' "$AUTH_TMPL"

# 5. Sudoers single-command allowlist (§7.4).
SUDOERS="$SCRIPT_DIR/sudoers/afdesk-hostctl"
assert_grep "sudoers resets env for afdesk-hostctl" '^Defaults!/usr/local/sbin/afdesk-hostctl env_reset' "$SUDOERS"
assert_grep "sudoers allows afdesk-hostctl" '^afdesk ALL=\(root\) NOPASSWD: /usr/local/sbin/afdesk-hostctl ' "$SUDOERS"
if python3 - "$SUDOERS" <<'PY'
import sys
with open(sys.argv[1], "r", encoding="utf-8") as fh:
    lines = [l.strip() for l in fh if l.strip() and not l.strip().startswith("#")]
rule_lines = [l for l in lines if not l.startswith("Defaults")]
assert len(rule_lines) == 1, f"expected 1 rule line, got {len(rule_lines)}"
rule = rule_lines[0]
assert "NOPASSWD:" in rule
cmds = [c.strip() for c in rule.split("NOPASSWD:", 1)[1].split(",")]
assert len(cmds) >= 4
for c in cmds:
    assert c.startswith("/usr/local/sbin/afdesk-hostctl "), f"disallowed sudo command: {c}"
    assert "boot-guard" not in c, "afdesk must not invoke boot-guard via sudo"
    assert c.split()[1] not in ("deploy", "rollback", "deploy-recover"), f"afdesk must not change the server release: {c}"
PY
then
  pass "sudoers strict single-binary allowlist verified"
else
  fail "sudoers strict single-binary allowlist verified"
fi

# 6. Firewall & tailnet ACL policy (§3.4, §3.6).
NFT_CONF="$SCRIPT_DIR/firewall/nftables-afdesk.conf"
assert_grep "nftables input policy drop" 'type filter hook input priority 0; policy drop;' "$NFT_CONF"
assert_grep "nftables allows lo" 'iifname "lo" accept' "$NFT_CONF"
assert_grep "nftables allows tailscale0 tcp 22" 'iifname "tailscale0" tcp dport 22 accept' "$NFT_CONF"
assert_grep "nftables allows tailscale0 tcp 443" 'iifname "tailscale0" tcp dport 443 accept' "$NFT_CONF"
assert_not_grep "nftables has no unrestricted tcp dport 22 accept" '^[[:space:]]*tcp dport 22 accept' "$NFT_CONF"

if python3 - "$SCRIPT_DIR/tailnet-acl.hujson" <<'PY'
import json, re, sys
with open(sys.argv[1], "r", encoding="utf-8") as fh:
    raw = fh.read()
no_comments = re.sub(r"//.*", "", raw)
data = json.loads(no_comments)
acls = data["acls"]
for rule in acls:
    assert "tag:afdesk-vm" not in rule.get("src", []), "tag:afdesk-vm must have zero outbound ACL rules"
qa_rules = [r for r in acls if "tag:qa-node" in r.get("src", [])]
assert len(qa_rules) == 1
assert qa_rules[0]["dst"] == ["tag:afdesk-vm:443"], f"qa-node dst mismatch: {qa_rules[0]['dst']}"
owner_rules = [r for r in acls if "group:afdesk-owner" in r.get("src", [])]
assert len(owner_rules) == 1
assert set(owner_rules[0]["dst"]) == {"tag:afdesk-vm:22", "tag:afdesk-vm:443"}
assert len(data.get("tests", [])) == 3
PY
then
  pass "tailnet-acl.hujson valid HuJSON and matches §3.4 matrix"
else
  fail "tailnet-acl.hujson valid HuJSON and matches §3.4 matrix"
fi

# 7. lima.yaml checks.
assert_grep "lima.yaml uses vmType: qemu for non-empty lsblk SERIAL" '^vmType: qemu$' "$SCRIPT_DIR/lima.yaml"
assert_grep "lima.yaml uses arch: aarch64" '^arch: aarch64$' "$SCRIPT_DIR/lima.yaml"
assert_grep "lima.yaml defines local additionalDisks" 'afdesk-reh-data' "$SCRIPT_DIR/lima.yaml"

# 8. Functional tests of afdesk-hostctl (§7.4 state machine & strict empty-serial quarantine).
TMP_DIR=$(mktemp -d)
trap 'chmod -R u+w "$TMP_DIR" 2>/dev/null || true; rm -rf "$TMP_DIR"' EXIT

run_hostctl() {
  local root="$1"
  shift
  AFDESK_HOSTCTL_TEST_MODE=1 AFDESK_HOSTCTL_TEST_ROOT="$root" bash "$SCRIPT_DIR/afdesk-hostctl" "$@"
}

setup_mock_host() {
  local root="$1"
  local mid="$2"
  local serial="$3"
  local bound_mid="${4:-}"
  local bound_serial="${5:-}"
  mkdir -p "$root/etc" "$root/var/lib/afdesk" "$root/data/af-state" "$root/data/desk-home" "$root/home/afdesk/.local/state"
  printf '%s\n' "$mid" > "$root/etc/machine-id"
  printf '%s' "$serial" > "$root/mock-serial"
  if [ -n "$bound_mid" ] || [ -n "$bound_serial" ]; then
    python3 - "$bound_mid" "$bound_serial" "$root/var/lib/afdesk/binding.json" <<'PY'
import json, sys
with open(sys.argv[3], "w", encoding="utf-8") as fh:
    json.dump({"machineId": sys.argv[1], "dataVolumeSerial": sys.argv[2]}, fh)
PY
  fi
}

# 8a. Empty serial -> quarantine (PF-0 strictness, must NEVER pass boot-hold!).
H1="$TMP_DIR/h1-empty-serial"
setup_mock_host "$H1" "mid-1" "" "mid-1" "vol-123"
run_hostctl "$H1" boot-guard 2>/dev/null
if [ "$(cat "$H1/run/afdesk/mode")" = "quarantine" ] && [ ! -e "$H1/run/afdesk/start-ok" ] && [ "$(cat "$H1/mock-mount-state")" = "ro" ]; then
  pass "hostctl boot-guard: empty serial -> quarantine + ro + no start-ok (§7.4)"
else
  fail "hostctl boot-guard: empty serial -> quarantine"
fi

# 8b. Serial mismatch (same-host snapshot rollback) -> quarantine.
H2="$TMP_DIR/h2-mismatch-serial"
setup_mock_host "$H2" "mid-1" "vol-snapshot-999" "mid-1" "vol-orig-123"
run_hostctl "$H2" boot-guard 2>/dev/null
if [ "$(cat "$H2/run/afdesk/mode")" = "quarantine" ] && [ ! -e "$H2/run/afdesk/start-ok" ] && [ -f "$H2/mock-tailscale-reset" ]; then
  pass "hostctl boot-guard: serial mismatch -> quarantine + tailscale serve reset"
else
  fail "hostctl boot-guard: serial mismatch -> quarantine"
fi

# 8c. resume refused in quarantine.
if ! run_hostctl "$H2" resume 2>/dev/null && [ "$(cat "$H2/run/afdesk/mode")" = "quarantine" ]; then
  pass "hostctl resume: refused in quarantine"
else
  fail "hostctl resume: refused in quarantine"
fi

# 8d. Matching machineId + serial -> boot-hold (never normal!) + start-ok + rw.
H3="$TMP_DIR/h3-match"
setup_mock_host "$H3" "mid-1" "vol-orig-123" "mid-1" "vol-orig-123"
run_hostctl "$H3" boot-guard
if [ "$(cat "$H3/run/afdesk/mode")" = "boot-hold" ] && [ -f "$H3/run/afdesk/start-ok" ] && [ "$(cat "$H3/mock-mount-state")" = "rw" ]; then
  pass "hostctl boot-guard: matching binding -> boot-hold + start-ok + rw"
else
  fail "hostctl boot-guard: matching binding -> boot-hold"
fi

if python3 - "$H3" <<'PY'
import os, stat, sys
root = sys.argv[1]
profiles_root = os.path.join(root, "var/lib/afdesk/profiles")
profiles_target = os.path.join(root, "home/afdesk/.agentflow-desk/profiles")
assert os.path.isdir(profiles_root), "missing profiles root dir"
assert os.path.isdir(profiles_target), "missing profiles bind target dir"
assert stat.S_IMODE(os.stat(profiles_root).st_mode) == 0o700, oct(os.stat(profiles_root).st_mode)
assert stat.S_IMODE(os.stat(profiles_target).st_mode) == 0o700, oct(os.stat(profiles_target).st_mode)
binds = open(os.path.join(root, "mock-binds.log"), encoding="utf-8").read().splitlines()
desk_line = f"{root}/data/desk-home -> {root}/home/afdesk/.agentflow-desk (rw)"
prof_line = f"{profiles_root} -> {profiles_target} (rw)"
assert desk_line in binds and prof_line in binds, binds
assert binds.index(desk_line) < binds.index(prof_line), binds
PY
then
  pass "hostctl boot-guard: binds profiles root (0700) after desk-home (rw)"
else
  fail "hostctl boot-guard: binds profiles root (0700) after desk-home (rw)"
fi

# 8e. status --json reports accurate mode and startOk; resume succeeds in boot-hold -> normal.
STATUS_QUAR=$(run_hostctl "$H2" status --json)
STATUS_HOLD=$(run_hostctl "$H3" status --json)
if python3 - "$STATUS_QUAR" "$STATUS_HOLD" <<'PY'
import json, sys
q = json.loads(sys.argv[1])
h = json.loads(sys.argv[2])
assert q["mode"] == "quarantine" and q["startOk"] is False
assert h["mode"] == "boot-hold" and h["startOk"] is True
PY
then
  pass "hostctl status --json: reports quarantine(startOk=false) and boot-hold(startOk=true)"
else
  fail "hostctl status --json"
fi

run_hostctl "$H3" resume
if [ "$(cat "$H3/run/afdesk/mode")" = "normal" ]; then
  pass "hostctl resume: boot-hold -> normal"
else
  fail "hostctl resume: boot-hold -> normal"
fi

# 8f. adopt-begin requires --original-retired, transitions quarantine -> adopting; resume refused in adopting; adopt-commit -> boot-hold (not normal).
if ! run_hostctl "$H2" adopt-begin 2>/dev/null; then
  pass "hostctl adopt-begin: rejects missing --original-retired"
else
  fail "hostctl adopt-begin: rejects missing --original-retired"
fi

run_hostctl "$H2" adopt-begin --original-retired i-0deadbeef12345
if [ "$(cat "$H2/run/afdesk/mode")" = "adopting" ] && [ ! -e "$H2/run/afdesk/start-ok" ] && [ "$(cat "$H2/mock-mount-state")" = "rw" ]; then
  pass "hostctl adopt-begin: quarantine -> adopting + rw + no start-ok"
else
  fail "hostctl adopt-begin: quarantine -> adopting"
fi

if ! run_hostctl "$H2" resume 2>/dev/null && [ "$(cat "$H2/run/afdesk/mode")" = "adopting" ]; then
  pass "hostctl resume: refused in adopting"
else
  fail "hostctl resume: refused in adopting"
fi

run_hostctl "$H2" adopt-commit
if [ "$(cat "$H2/run/afdesk/mode")" = "boot-hold" ] && [ -f "$H2/run/afdesk/start-ok" ] && grep -q 'vol-snapshot-999' "$H2/var/lib/afdesk/binding.json"; then
  pass "hostctl adopt-commit: adopting -> boot-hold (never normal) + updated binding.json"
else
  fail "hostctl adopt-commit: adopting -> boot-hold"
fi

# 8g. adopt-commit refuses empty serial.
H4="$TMP_DIR/h4-adopt-empty-serial"
setup_mock_host "$H4" "mid-2" "" "mid-1" "vol-1"
run_hostctl "$H4" boot-guard 2>/dev/null
run_hostctl "$H4" adopt-begin --original-retired i-old
if ! run_hostctl "$H4" adopt-commit 2>/dev/null && [ "$(cat "$H4/run/afdesk/mode")" = "adopting" ]; then
  pass "hostctl adopt-commit: refuses empty serial"
else
  fail "hostctl adopt-commit: refuses empty serial"
fi

H5="$TMP_DIR/h5-quarantine-ro-existing-profiles"
setup_mock_host "$H5" "mid-1" "vol-snap-5" "mid-1" "vol-orig-5"
mkdir -p "$H5/var/lib/afdesk/profiles" "$H5/home/afdesk/.agentflow-desk/profiles"
chmod 0555 "$H5/home/afdesk/.agentflow-desk"
run_hostctl "$H5" boot-guard 2>/dev/null
chmod 0755 "$H5/home/afdesk/.agentflow-desk"
if [ "$(cat "$H5/run/afdesk/mode")" = "quarantine" ] && \
   [ ! -e "$H5/run/afdesk/start-ok" ] && \
   [ -f "$H5/mock-tailscale-reset" ] && \
   python3 - "$H5" <<'PY'
import os, sys
root = sys.argv[1]
binds = open(os.path.join(root, "mock-binds.log"), encoding="utf-8").read().splitlines()
desk_line = f"{root}/data/desk-home -> {root}/home/afdesk/.agentflow-desk (ro)"
prof_line = f"{root}/var/lib/afdesk/profiles -> {root}/home/afdesk/.agentflow-desk/profiles (ro)"
assert desk_line in binds and prof_line in binds, binds
assert binds.index(desk_line) < binds.index(prof_line), binds
PY
then
  pass "hostctl quarantine: binds profiles (ro) over read-only desk-home"
else
  fail "hostctl quarantine: binds profiles (ro) over read-only desk-home"
fi

H6="$TMP_DIR/h6-quarantine-ro-missing-profiles"
setup_mock_host "$H6" "mid-1" "vol-snap-6" "mid-1" "vol-orig-6"
mkdir -p "$H6/var/lib/afdesk/profiles" "$H6/home/afdesk/.agentflow-desk"
chmod 0555 "$H6/home/afdesk/.agentflow-desk"
run_hostctl "$H6" boot-guard 2>/dev/null
chmod 0755 "$H6/home/afdesk/.agentflow-desk"
if [ "$(cat "$H6/run/afdesk/mode")" = "quarantine" ] && \
   [ ! -e "$H6/run/afdesk/start-ok" ] && \
   [ -f "$H6/mock-tailscale-reset" ] && \
   ! grep -Fq "$H6/var/lib/afdesk/profiles ->" "$H6/mock-binds.log"; then
  pass "hostctl quarantine: skips missing profiles mountpoint on read-only desk-home without failing"
else
  fail "hostctl quarantine: skips missing profiles mountpoint on read-only desk-home without failing"
fi

run_hostctl "$H6" adopt-begin --original-retired i-0old6
if [ "$(cat "$H6/run/afdesk/mode")" = "adopting" ] && \
   python3 - "$H6" <<'PY'
import os, stat, sys
root = sys.argv[1]
profiles_root = os.path.join(root, "var/lib/afdesk/profiles")
profiles_target = os.path.join(root, "home/afdesk/.agentflow-desk/profiles")
assert stat.S_IMODE(os.stat(profiles_root).st_mode) == 0o700, oct(os.stat(profiles_root).st_mode)
assert stat.S_IMODE(os.stat(profiles_target).st_mode) == 0o700, oct(os.stat(profiles_target).st_mode)
binds = open(os.path.join(root, "mock-binds.log"), encoding="utf-8").read().splitlines()
desk_rw = f"{root}/data/desk-home -> {root}/home/afdesk/.agentflow-desk (rw)"
prof_rw = f"{profiles_root} -> {profiles_target} (rw)"
assert desk_rw in binds and prof_rw in binds, binds
assert binds.index(desk_rw) < binds.index(prof_rw), binds
PY
then
  pass "hostctl adopt-begin: creates and binds profiles (rw, 0700) after quarantine"
else
  fail "hostctl adopt-begin: creates and binds profiles (rw, 0700) after quarantine"
fi

PROV_CHECK_FNS="$TMP_DIR/provision-profiles-check.sh"
sed -n '/^check_profiles_root_dir() {$/,/^}$/p; /^check_profiles_off_data_mount() {$/,/^}$/p' \
  "$SCRIPT_DIR/provision.sh" > "$PROV_CHECK_FNS"
PROV_ROOT_MOCK="$TMP_DIR/prov-profiles-root"
mkdir -p "$PROV_ROOT_MOCK"
if bash -euo pipefail -c '
  . "$1"
  PROFILES_ROOT_DIR="$2"
  PROFILES_BIND_TARGET="/home/afdesk/.agentflow-desk/profiles"
  AFDESK_DATA_MOUNT="/data"
  findmnt() {
    case "$*" in
      *"$PROFILES_BIND_TARGET"*) printf "%s\n" "$MOCK_PROFILES_SRC" ;;
      *"$AFDESK_DATA_MOUNT"*) printf "%s\n" "$MOCK_DATA_SRC" ;;
      *) return 1 ;;
    esac
  }
  stat() {
    printf "%s\n" "$MOCK_STAT_OUT"
  }
  MOCK_PROFILES_SRC="/dev/nvme0n1p1[/var/lib/afdesk/profiles]" MOCK_DATA_SRC="/dev/nvme1n1" check_profiles_off_data_mount
  MOCK_PROFILES_SRC="/dev/sda1" MOCK_DATA_SRC="/dev/sdb" check_profiles_off_data_mount
  ! MOCK_PROFILES_SRC="/dev/nvme1n1[/desk-home/profiles]" MOCK_DATA_SRC="/dev/nvme1n1" check_profiles_off_data_mount
  ! MOCK_PROFILES_SRC="/dev/nvme1n1" MOCK_DATA_SRC="/dev/nvme1n1" check_profiles_off_data_mount
  ! MOCK_PROFILES_SRC="" MOCK_DATA_SRC="/dev/nvme1n1" check_profiles_off_data_mount
  ! MOCK_PROFILES_SRC="/dev/nvme0n1p1" MOCK_DATA_SRC="" check_profiles_off_data_mount
  MOCK_STAT_OUT="1001:1001 700" check_profiles_root_dir 1001 1001
  ! MOCK_STAT_OUT="1001:1001 755" check_profiles_root_dir 1001 1001
  ! MOCK_STAT_OUT="0:0 700" check_profiles_root_dir 1001 1001
  PROFILES_ROOT_DIR="$2/missing"
  ! MOCK_STAT_OUT="1001:1001 700" check_profiles_root_dir 1001 1001
' _ "$PROV_CHECK_FNS" "$PROV_ROOT_MOCK" && \
   python3 - "$SCRIPT_DIR/provision.sh" <<'PY'
import sys
text = open(sys.argv[1], encoding="utf-8").read()
check_block = text[text.index("run_check() {"):text.index('if [ "$CHECK_ONLY" -eq 1 ]; then')]
assert 'check_profiles_root_dir "$uid" "$gid"' in check_block
assert 'mountpoint -q "$PROFILES_BIND_TARGET"' in check_block
assert 'check_profiles_off_data_mount' in check_block
PY
then
  pass "provision.sh --check: verifies profiles root mode/owner and off-/data backing device"
else
  fail "provision.sh --check: verifies profiles root mode/owner and off-/data backing device"
fi

while IFS= read -r line; do
  case "$line" in
    "PASS: "*) pass "${line#PASS: }" ;;
    "FAIL: "*) fail "${line#FAIL: }" ;;
    "Release summary: "*) RELEASE_SUMMARY="$line" ;;
  esac
done < <(python3 "$SCRIPT_DIR/test-release.py" 2>&1)
if [ -n "${RELEASE_SUMMARY:-}" ]; then
  pass "test-release.py finished (${RELEASE_SUMMARY#Release summary: })"
else
  fail "test-release.py finished"
fi

if python3 - "$SCRIPT_DIR/provision.sh" <<'PY'
import sys
text = open(sys.argv[1], encoding="utf-8").read()
steps = [
    "run_check\n  exit 0\nfi",
    "flock -n 9",
    'cp -a "$SCRIPT_DIR/." /opt/afdesk/',
    "init-layout",
    '"$RELEASE_TOOL_DST"\ninstall',
    'systemd/user/$unit" "/etc/systemd/user/$unit"',
    "exec 9>&-",
    "systemctl start afdesk-boot-guard.service",
]
places = [text.index(step) for step in steps]
assert places == sorted(places), dict(zip(steps, places))
assert "/usr/local/drizzle" not in text
PY
then
  pass "provision.sh locks first, builds the release layout before the units and unlocks for boot-guard"
else
  fail "provision.sh locks first, builds the release layout before the units and unlocks for boot-guard"
fi

# 9. Functional + disable-to-fail tests of check-sockets.sh (§3.6).
GOOD_SS="$TMP_DIR/good.ss"
cat > "$GOOD_SS" <<'EOF'
tcp   LISTEN 0 511 127.0.0.1:4317 0.0.0.0:* users:(("af-desk-server",pid=1001,fd=20))
tcp   LISTEN 0 511 127.0.0.1:4327 0.0.0.0:* users:(("af-desk-server",pid=1001,fd=21))
tcp   LISTEN 0 511 127.0.0.1:41021 0.0.0.0:* users:(("af-desk-server",pid=1001,fd=22))
tcp   LISTEN 0 511 127.0.0.1:41022 0.0.0.0:* users:(("af-desk-server",pid=1002,fd=18))
tcp   LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:(("sshd",pid=500,fd=3))
tcp   LISTEN 0 128 [::]:22 [::]:* users:(("sshd",pid=500,fd=4))
tcp   LISTEN 0 4096 100.64.10.5:443 0.0.0.0:* users:(("tailscaled",pid=600,fd=15))
udp   UNCONN 0 0 0.0.0.0:41641 0.0.0.0:* users:(("tailscaled",pid=600,fd=12))
udp   UNCONN 0 0 [::]:41641 [::]:* users:(("tailscaled",pid=600,fd=13))
tcp   LISTEN 0 4096 127.0.0.53:53 0.0.0.0:* users:(("systemd-resolve",pid=300,fd=14))
udp   UNCONN 0 0 127.0.0.53:53 0.0.0.0:* users:(("systemd-resolve",pid=300,fd=13))
EOF

if bash "$SCRIPT_DIR/check-sockets.sh" --ss-file "$GOOD_SS" --nft-file "$NFT_CONF" >/dev/null; then
  pass "check-sockets.sh: valid §3.6 snapshot + nftables -> exit 0"
else
  fail "check-sockets.sh: valid §3.6 snapshot + nftables -> exit 0"
fi

# Disable-to-fail 1: server bound to 0.0.0.0:4317 -> exit 1.
BAD_SS_BIND="$TMP_DIR/bad-bind.ss"
sed 's/127\.0\.0\.1:4317/0.0.0.0:4317/' "$GOOD_SS" > "$BAD_SS_BIND"
if ! bash "$SCRIPT_DIR/check-sockets.sh" --ss-file "$BAD_SS_BIND" --nft-file "$NFT_CONF" >/dev/null 2>&1; then
  pass "check-sockets.sh disable-to-fail: server on 0.0.0.0:4317 -> exit 1"
else
  fail "check-sockets.sh disable-to-fail: server on 0.0.0.0:4317 -> exit 1"
fi

# Disable-to-fail 2: firewall deleted (empty nft) -> exit 1.
EMPTY_NFT="$TMP_DIR/empty.nft"
: > "$EMPTY_NFT"
if ! bash "$SCRIPT_DIR/check-sockets.sh" --ss-file "$GOOD_SS" --nft-file "$EMPTY_NFT" >/dev/null 2>&1; then
  pass "check-sockets.sh disable-to-fail: deleted firewall table -> exit 1"
else
  fail "check-sockets.sh disable-to-fail: deleted firewall table -> exit 1"
fi

# Disable-to-fail 3: unrestricted tcp/22 in firewall -> exit 1.
OPEN_SSH_NFT="$TMP_DIR/open-ssh.nft"
sed 's/iifname "tailscale0" tcp dport 22 accept/tcp dport 22 accept/' "$NFT_CONF" > "$OPEN_SSH_NFT"
if ! bash "$SCRIPT_DIR/check-sockets.sh" --ss-file "$GOOD_SS" --nft-file "$OPEN_SSH_NFT" >/dev/null 2>&1; then
  pass "check-sockets.sh disable-to-fail: unrestricted tcp/22 rule -> exit 1"
else
  fail "check-sockets.sh disable-to-fail: unrestricted tcp/22 rule -> exit 1"
fi

# Disable-to-fail 4: rogue listener on 0.0.0.0:8080 -> exit 1.
ROGUE_SS="$TMP_DIR/rogue.ss"
cp "$GOOD_SS" "$ROGUE_SS"
echo 'tcp   LISTEN 0 128 0.0.0.0:8080 0.0.0.0:* users:(("python3",pid=9999,fd=3))' >> "$ROGUE_SS"
if ! bash "$SCRIPT_DIR/check-sockets.sh" --ss-file "$ROGUE_SS" --nft-file "$NFT_CONF" >/dev/null 2>&1; then
  pass "check-sockets.sh disable-to-fail: rogue 0.0.0.0:8080 listener -> exit 1"
else
  fail "check-sockets.sh disable-to-fail: rogue 0.0.0.0:8080 listener -> exit 1"
fi

PEER_SS="$TMP_DIR/rogue-peer.ss"
for addr in '100.64.10.5' '[fd7a:115c:a1e0::1]'; do
  cp "$GOOD_SS" "$PEER_SS"
  printf 'tcp LISTEN 0 4096 %s%%tailscale0:52321 *:* users:(("tailscaled",pid=600,fd=31))\n' "$addr" >> "$PEER_SS"
  if bash "$SCRIPT_DIR/check-sockets.sh" --ss-file "$PEER_SS" --nft-file "$NFT_CONF" >/dev/null 2>&1; then
    fail "check-sockets.sh: unverified PeerAPI listener $addr"
  else
    pass "check-sockets.sh: rejects unverified PeerAPI listener $addr"
  fi
done

# 10. PA19 (#2017) dedicated server operations documentation contract.
VM_README="$SCRIPT_DIR/README.md"
assert_grep "README.md covers PA19 deployment prerequisites" 'Deployment Prerequisites' "$VM_README"
assert_grep "README.md covers PA19 always-on cost items" 'Always-On Cost Items' "$VM_README"
assert_grep "README.md covers PA19 status observability" '/api/personal-connections/host/status' "$VM_README"
assert_grep "README.md covers PA19 single active host switch" 'Single Active Host Switch' "$VM_README"
assert_grep "README.md covers PA19 missed-run policy" 'Missed-Run Policy' "$VM_README"
assert_grep "README.md covers PA19 estop, rollback & data deletion" 'Emergency Stop.*Data Deletion' "$VM_README"
assert_grep "README.md distinguishes static checks vs live restore measurements" 'Static Checks vs Live Restore Measurements' "$VM_README"
assert_grep "README.md forbids plaintext AFDESK_VAULT_KEY fallback" 'plaintext_env_fallback_forbidden' "$VM_README"

echo "Summary: passed=$PASS_COUNT failed=$FAIL_COUNT"
[ "$FAIL_COUNT" -eq 0 ]
