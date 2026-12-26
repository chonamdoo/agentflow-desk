#!/usr/bin/env bash
set -euo pipefail

repo_root=$(cd "$(dirname "$0")/.." && pwd -P)
script_src=$repo_root/tools/verify-guard-mutations.sh
work=$(mktemp -d "${TMPDIR:-/tmp}/af-vgm-smoke.XXXXXX")
cleanup() {
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

assert_eq() {
    local actual=$1 expected=$2 label=$3
    if [[ $actual != "$expected" ]]; then
        fail "$label: expected '$expected', got '$actual'"
    fi
}

assert_contains() {
    local file=$1 pattern=$2 label=$3
    if ! grep -Fq -- "$pattern" "$file"; then
        echo "--- $file ---" >&2
        cat "$file" >&2
        fail "$label: missing '$pattern'"
    fi
}

assert_not_contains() {
    local file=$1 pattern=$2 label=$3
    if grep -Fq -- "$pattern" "$file"; then
        echo "--- $file ---" >&2
        cat "$file" >&2
        fail "$label: unexpected '$pattern'"
    fi
}

fake_repo=$work/repo
mkdir -p "$fake_repo/tools" \
    "$fake_repo/server-rs/crates/af-desk-db-bots/src" \
    "$fake_repo/server-rs/crates/af-desk-db/src" \
    "$fake_repo/server-rs/crates/af-desk-db-base/src" \
    "$fake_repo/server-rs/crates/af-policy/src" \
    "$fake_repo/server-rs/crates/af-desk-server/src/routes_batch3" \
    "$fake_repo/server-rs/crates/af-desk-server/src/providers" \
    "$fake_repo/tests/journeys"

cp "$script_src" "$fake_repo/tools/verify-guard-mutations.sh"
chmod +x "$fake_repo/tools/verify-guard-mutations.sh"

cat > "$fake_repo/server-rs/crates/af-desk-db-bots/src/bot_workflows.rs" <<'EOF'
if let Some(reason) = af_protocol::policy::stop_decision(&stop) {
}
EOF

cat > "$fake_repo/server-rs/crates/af-desk-db-base/src/settings.rs" <<'EOF'
pub fn is_provider_disabled(id: &str, disabled: &[String]) -> bool {
    !disabled.is_empty()
}
EOF

cat > "$fake_repo/server-rs/crates/af-policy/src/lib.rs" <<'EOF'
const PROTECTED_DIR_SEGMENTS: &[&str] = &[".git", ".agent-flow", ".ssh", ".aws"];
fn eval() {
        input.estop,
&& entry.account.trim() == account
                if let Err(reason) =
                    provider_decision(&model_input.provider, &input.disabled_providers)
                {
                    return PolicyDecision::Deny(reason);
                }
                    Err(reason) => return PolicyDecision::Deny(reason),
    input.resolution_failed
        || input
policy_scalars::approval_advances(!approved)
}
EOF

cat > "$fake_repo/server-rs/crates/af-desk-server/src/main.rs" <<'EOF'
fn main() {
    let listener = match bind_listener { Ok(l) => l, Err(_) => return ExitCode::from(1) };
}
EOF

cat > "$fake_repo/server-rs/crates/af-desk-server/src/policy_shadow.rs" <<'EOF'
Ok((active, _, _)) => active,
        Err(_) => true,
EOF

cat > "$fake_repo/server-rs/crates/af-desk-server/src/room_runner.rs" <<'EOF'
if let Err(reason) = stop_res {
}
EOF

cat > "$fake_repo/server-rs/crates/af-desk-server/src/auth.rs" <<'EOF'
|| matches_path_prefix(path, "/api/network")
        || matches_path_prefix(path, "/api/secrets")
EOF

cat > "$fake_repo/server-rs/crates/af-desk-server/src/routes_batch3/mobile_parity.rs" <<'EOF'
if mobile_device_id.is_none() && is_owner_approval_actor(ctx.actor) {
        let res = run_db(ctx.db, move |db| db.set_estop(false))
EOF

cat > "$fake_repo/server-rs/crates/af-desk-server/src/providers/claude.rs" <<'EOF'
TurnPermissionPolicy::UnattendedReject => {
                    inner.push("--permission-mode".to_string());
                    inner.push("dontAsk".to_string());
EOF

for j in \
    r11-workflow-smoke.journey.json \
    r06-smoke.journey.json \
    r11-guard-smoke.journey.json \
    r11-pinned-smoke.journey.json \
    r11-room-smoke.journey.json \
    j07-smoke.journey.json \
    r11-account-smoke.journey.json \
    r09-smoke.journey.json \
    z99-extra-smoke.journey.json; do
    echo "{}" > "$fake_repo/tests/journeys/$j"
done

git -C "$fake_repo" init -q
git -C "$fake_repo" config user.email smoke@example.invalid
git -C "$fake_repo" config user.name smoke
git -C "$fake_repo" add .
git -C "$fake_repo" commit -q -m "smoke fixture"

stub_with_sccache=$work/stub-with-sccache
stub_no_sccache=$work/stub-no-sccache
mkdir -p "$stub_with_sccache" "$stub_no_sccache"

cat > "$stub_with_sccache/sccache" <<'EOF'
#!/usr/bin/env bash
echo "sccache 0.0.0-stub"
EOF
chmod +x "$stub_with_sccache/sccache"

cat > "$stub_with_sccache/cargo" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
w_set=0
[[ -n ${RUSTC_WRAPPER+x} ]] && w_set=1
cw_set=0
[[ -n ${CARGO_BUILD_RUSTC_WRAPPER+x} ]] && cw_set=1
{
    printf 'WRAPPER_SET=%s WRAPPER=%s CARGO_WRAPPER_SET=%s CARGO_WRAPPER=%s ALLOW_INC=%s IGNORE_IO=%s ARGS=%s\n' \
        "$w_set" "${RUSTC_WRAPPER-__UNSET__}" \
        "$cw_set" "${CARGO_BUILD_RUSTC_WRAPPER-__UNSET__}" \
        "${SCCACHE_ALLOW_INCREMENTAL-__UNSET__}" \
        "${SCCACHE_IGNORE_SERVER_IO_ERROR-__UNSET__}" \
        "$*"
} >> "$STUB_LOG_DIR/cargo.log"

if [[ ${STUB_SCCACHE_FAIL:-0} == 1 && ${RUSTC_WRAPPER-} == sccache ]]; then
    echo "error: could not execute process 'sccache rustc'" >&2
    exit 101
fi

mkdir -p "$CARGO_TARGET_DIR/debug"
detect_mutant() {
    if grep -Fq 'if false && af_protocol::policy::stop_decision' server-rs/crates/af-desk-db-bots/src/bot_workflows.rs; then echo estop; return; fi
    if grep -Fq '        false,' server-rs/crates/af-policy/src/lib.rs; then echo policy-estop; return; fi
    if grep -Fq 'Ok((_, _, _)) => false,' server-rs/crates/af-desk-server/src/policy_shadow.rs; then echo session-estop; return; fi
    if grep -Fq 'PROTECTED_DIR_SEGMENTS: &[&str] = &[];' server-rs/crates/af-policy/src/lib.rs; then echo config-directory; return; fi
    if grep -Fq 'stop_res.or_else' server-rs/crates/af-desk-server/src/room_runner.rs; then echo room-estop; return; fi
    if ! grep -Fq '/api/secrets' server-rs/crates/af-desk-server/src/auth.rs; then echo mobile-scope; return; fi
    if grep -Fq 'return false;' server-rs/crates/af-desk-db-base/src/settings.rs; then echo disabled-provider; return; fi
    if grep -Fq 'mobile_device_id.is_some()' server-rs/crates/af-desk-server/src/routes_batch3/mobile_parity.rs; then echo mobile-release; return; fi
    if grep -Fq 'dangerously-skip-permissions' server-rs/crates/af-desk-server/src/providers/claude.rs; then echo unattended-argv; return; fi
    if grep -Fq '&& !account.is_empty()' server-rs/crates/af-policy/src/lib.rs; then echo account-allowlist; return; fi
    if grep -Fq 'let _ = provider_decision' server-rs/crates/af-policy/src/lib.rs; then echo pinned-model-provider; return; fi
    if grep -Fq 'Err(_) => None,' server-rs/crates/af-policy/src/lib.rs; then echo pinned-model; return; fi
    if grep -Fq '    false' server-rs/crates/af-policy/src/lib.rs; then echo resolution-failed; return; fi
    if grep -Fq 'approved && !approved' server-rs/crates/af-policy/src/lib.rs; then echo approval; return; fi
    echo base
}
detect_mutant > "$CARGO_TARGET_DIR/active-mutant"

if [[ ! -x "$CARGO_TARGET_DIR/debug/af-journey-runner" ]]; then
    cat > "$CARGO_TARGET_DIR/debug/af-journey-runner" <<'RUNNER'
#!/usr/bin/env bash
set -euo pipefail
only=""
while (( $# > 0 )); do
    if [[ $1 == --only ]]; then
        only=$2
        shift 2
    else
        shift
    fi
done
mutant=$(cat "$(dirname "$0")/../active-mutant")
echo "$mutant ${only##*/}" >> "$STUB_LOG_DIR/runner.log"
rw_set=0
[[ -n ${RUSTC_WRAPPER+x} ]] && rw_set=1
printf 'WRAPPER_SET=%s WRAPPER=%s ALLOW_INC=%s IGNORE_IO=%s\n' \
    "$rw_set" "${RUSTC_WRAPPER-__UNSET__}" \
    "${SCCACHE_ALLOW_INCREMENTAL-__UNSET__}" \
    "${SCCACHE_IGNORE_SERVER_IO_ERROR-__UNSET__}" >> "$STUB_LOG_DIR/runner-env.log"
if [[ $mutant == base ]]; then
    exit 0
fi
in_list() {
    case ",${1:-}," in
        *,"$2",*) return 0 ;;
        *) return 1 ;;
    esac
}
if in_list "${STUB_CRASH:-}" "$mutant"; then
    echo "ERROR: simulated crash"
    exit 2
fi
if in_list "${STUB_SURVIVE:-}" "$mutant"; then
    exit 0
fi
if in_list "${STUB_UNATTRIBUTED:-}" "$mutant"; then
    echo "ERROR: unexpected failure"
    exit 1
fi
witness_match() {
    case "$1" in
        estop) [[ $2 == r11-workflow-* ]] && echo "ERROR: r11-workflow-create-estop: status 201 != 403" ;;
        policy-estop) [[ $2 == r06-* ]] && echo "ERROR: r6-automation-blocked-by-estop: status 200 != 403" ;;
        session-estop) [[ $2 == r11-guard-* ]] && echo "ERROR: r11-session-estop: status 201 != 403" ;;
        mobile-scope) [[ $2 == r11-guard-* ]] && echo "ERROR: r11-mobile-secrets: status 200 != 403" ;;
        config-directory) [[ $2 == r11-guard-* ]] && echo "ERROR: r11-config-write: status 200 != 403" ;;
        disabled-provider) [[ $2 == r11-pinned-* ]] && echo "ERROR: r11-provider-disabled-status: json '/disabled' got false" ;;
        room-estop) [[ $2 == r11-room-* ]] && echo "ERROR: r11-room-start: room terminal status 'COMPLETED' != 'ESTOPPED'" ;;
        mobile-release) [[ $2 == r11-guard-* ]] && echo "ERROR: r11-mobile-release: status 200 != 403" ;;
        unattended-argv) [[ $2 == j07-* ]] && echo "ERROR: j7-dc2-1sub-manual-triangulate: missing flag dontAsk" ;;
        account-allowlist) [[ $2 == r11-account-* ]] && echo "ERROR: r11-account-denied: json '/allowed' got true" ;;
        resolution-failed) [[ $2 == r11-guard-* ]] && echo "ERROR: r11-protected-resolution-failed: json '/allowed' got true" ;;
        pinned-model-provider) [[ $2 == r11-pinned-* ]] && echo "ERROR: r11-pinned-disabled: status 200 != 409" ;;
        pinned-model) [[ $2 == r11-pinned-* ]] && echo "ERROR: r11-pinned-model: status 200 != 409" ;;
        approval) [[ $2 == r09-* ]] && echo "ERROR: r9-reject-run-1: json '/workflowRun/status' got pending" ;;
        *) return 1 ;;
    esac
}
if msg=$(witness_match "$mutant" "${only##*/}"); then
    echo "$msg"
    exit 1
fi
exit 0
RUNNER
    chmod +x "$CARGO_TARGET_DIR/debug/af-journey-runner"
fi
touch "$CARGO_TARGET_DIR/debug/af-desk-server"
chmod +x "$CARGO_TARGET_DIR/debug/af-desk-server"
EOF
chmod +x "$stub_with_sccache/cargo"
cp "$stub_with_sccache/cargo" "$stub_no_sccache/cargo"

run_case() {
    local name=$1
    shift
    case_dir=$work/cases/$name
    mkdir -p "$case_dir/logs" "$case_dir/target"
    out=$case_dir/stdout.log
    err=$case_dir/stderr.log
    rc=0
    (
        cd "$fake_repo"
        unset RUSTC_WRAPPER CARGO_BUILD_RUSTC_WRAPPER SCCACHE_ALLOW_INCREMENTAL SCCACHE_IGNORE_SERVER_IO_ERROR AF_SCCACHE_OFF AFDESK_B_OFF AF_B_OFF STUB_SCCACHE_FAIL STUB_SURVIVE STUB_UNATTRIBUTED STUB_CRASH
        export STUB_LOG_DIR="$case_dir/logs"
        export CARGO_TARGET_DIR="$case_dir/target"
        export PATH="$stub_with_sccache:/usr/bin:/bin"
        "$@"
    ) > "$out" 2> "$err" || rc=$?
}

run_case help ./tools/verify-guard-mutations.sh --help
assert_eq "$rc" "0" "help exit"
assert_contains "$out" "--full" "help mentions --full"
assert_contains "$out" "--fast" "help mentions --fast"
assert_contains "$out" "run only each mutant's witness journey, skip remaining" "help describes --fast accurately"
assert_contains "$out" "--fail-fast" "help mentions --fail-fast"
assert_contains "$out" "AF_SCCACHE_OFF" "help mentions AF_SCCACHE_OFF"
assert_contains "$out" "CARGO_BUILD_RUSTC_WRAPPER" "help mentions CARGO_BUILD_RUSTC_WRAPPER"

run_case unknown_flag ./tools/verify-guard-mutations.sh --bogus
assert_eq "$rc" "2" "unknown flag exit"
assert_contains "$err" "Unknown option: --bogus" "unknown flag message"

run_case b_off env AFDESK_B_OFF=1 ./tools/verify-guard-mutations.sh
assert_eq "$rc" "0" "AFDESK_B_OFF exit"
assert_contains "$out" "SKIP guard mutations" "AFDESK_B_OFF skip"
[[ ! -e $case_dir/logs/cargo.log ]] || fail "AFDESK_B_OFF must not invoke cargo"

run_case af_b_off env AF_B_OFF=1 ./tools/verify-guard-mutations.sh
assert_eq "$rc" "0" "AF_B_OFF exit"
assert_contains "$out" "SKIP guard mutations" "AF_B_OFF skip"
[[ ! -e $case_dir/logs/cargo.log ]] || fail "AF_B_OFF must not invoke cargo"

run_case sccache_auto ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "0" "sccache auto exit"
assert_contains "$out" "SCCACHE enabled" "sccache auto enabled"
assert_contains "$case_dir/logs/cargo.log" "WRAPPER_SET=1 WRAPPER=sccache CARGO_WRAPPER_SET=0 CARGO_WRAPPER=__UNSET__ ALLOW_INC=1 IGNORE_IO=1" "sccache env set"
assert_contains "$out" "DISTINCT MUTATIONS 0/14 survived, 0 unattributed" "fast all killed summary"
assert_eq "$(wc -l < "$case_dir/logs/runner.log" | tr -d ' ')" "23" "fast runner call count"

run_case sccache_no_leak ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "0" "sccache no leak exit"
assert_contains "$out" "SCCACHE enabled" "sccache no leak enabled"
assert_contains "$case_dir/logs/cargo.log" "WRAPPER_SET=1 WRAPPER=sccache CARGO_WRAPPER_SET=0 CARGO_WRAPPER=__UNSET__ ALLOW_INC=1 IGNORE_IO=1" "cargo receives scoped sccache env"
assert_eq "$(wc -l < "$case_dir/logs/runner-env.log" | tr -d ' ')" "23" "runner env log count"
assert_not_contains "$case_dir/logs/runner-env.log" "WRAPPER_SET=1" "runner does not inherit RUSTC_WRAPPER"
assert_not_contains "$case_dir/logs/runner-env.log" "ALLOW_INC=1" "runner does not inherit SCCACHE_ALLOW_INCREMENTAL"
assert_not_contains "$case_dir/logs/runner-env.log" "IGNORE_IO=1" "runner does not inherit SCCACHE_IGNORE_SERVER_IO_ERROR"

run_case sccache_off env AF_SCCACHE_OFF=1 ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "0" "AF_SCCACHE_OFF exit"
assert_contains "$out" "SCCACHE disabled" "AF_SCCACHE_OFF message"
assert_contains "$case_dir/logs/cargo.log" "WRAPPER_SET=0 WRAPPER=__UNSET__ CARGO_WRAPPER_SET=0 CARGO_WRAPPER=__UNSET__ ALLOW_INC=__UNSET__ IGNORE_IO=__UNSET__" "AF_SCCACHE_OFF env unset"

run_case caller_wrapper env RUSTC_WRAPPER=custom-wrapper ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "0" "caller RUSTC_WRAPPER exit"
assert_contains "$out" "SCCACHE skipped (caller wrapper preserved)" "caller wrapper message"
assert_contains "$case_dir/logs/cargo.log" "WRAPPER_SET=1 WRAPPER=custom-wrapper CARGO_WRAPPER_SET=0 CARGO_WRAPPER=__UNSET__ ALLOW_INC=__UNSET__ IGNORE_IO=__UNSET__" "caller wrapper preserved"

run_case caller_empty_wrapper env RUSTC_WRAPPER= ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "0" "caller empty RUSTC_WRAPPER exit"
assert_contains "$case_dir/logs/cargo.log" "WRAPPER_SET=1 WRAPPER= CARGO_WRAPPER_SET=0 CARGO_WRAPPER=__UNSET__ ALLOW_INC=__UNSET__ IGNORE_IO=__UNSET__" "caller empty wrapper preserved"

run_case caller_cargo_wrapper env CARGO_BUILD_RUSTC_WRAPPER=cargo-custom ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "0" "caller CARGO_BUILD_RUSTC_WRAPPER exit"
assert_contains "$case_dir/logs/cargo.log" "WRAPPER_SET=0 WRAPPER=__UNSET__ CARGO_WRAPPER_SET=1 CARGO_WRAPPER=cargo-custom ALLOW_INC=__UNSET__ IGNORE_IO=__UNSET__" "caller cargo wrapper preserved"

run_case no_sccache env PATH="$stub_no_sccache:/usr/bin:/bin" ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "0" "no sccache exit"
if ! command -v sccache >/dev/null 2>&1 || [[ ! -x /usr/bin/sccache && ! -x /bin/sccache ]]; then
    assert_contains "$out" "SCCACHE skipped (sccache not found in PATH)" "no sccache message"
    assert_contains "$case_dir/logs/cargo.log" "WRAPPER_SET=0 WRAPPER=__UNSET__" "no sccache wrapper unset"
fi

run_case sccache_fallback env STUB_SCCACHE_FAIL=1 ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "0" "sccache fallback exit"
assert_contains "$err" "WARN sccache build failed; retrying locally without RUSTC_WRAPPER" "sccache fallback warning"
assert_eq "$(grep -c 'WRAPPER=sccache' "$case_dir/logs/cargo.log")" "1" "sccache disabled after first failure"
assert_eq "$(wc -l < "$case_dir/logs/cargo.log" | tr -d ' ')" "16" "fallback cargo call count"

run_case full_all_killed ./tools/verify-guard-mutations.sh --full
assert_eq "$rc" "0" "full all killed exit"
assert_eq "$(wc -l < "$case_dir/logs/runner.log" | tr -d ' ')" "135" "full runner call count"
assert_contains "$out" "DISTINCT MUTATIONS 0/14 survived, 0 unattributed" "full summary"

run_case full_one_survive env STUB_SURVIVE=policy-estop ./tools/verify-guard-mutations.sh --full
assert_eq "$rc" "0" "full one non-G survive exit"
assert_contains "$out" "policy-estop         P    SURVIVED" "full logs survived"
assert_contains "$out" "DISTINCT MUTATIONS 1/14 survived, 0 unattributed" "full keeps running all mutants"

run_case default_matches_full env STUB_SURVIVE=policy-estop ./tools/verify-guard-mutations.sh
assert_eq "$rc" "0" "default matches full exit"
assert_contains "$out" "MODE full (fail_fast=0)" "default mode is full"
assert_contains "$out" "DISTINCT MUTATIONS 1/14 survived, 0 unattributed" "default keeps full threshold"

run_case fast_fail_survive env STUB_SURVIVE=estop ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "1" "fast fail on survive exit"
assert_contains "$out" "estop                G01  SURVIVED" "fast logs survive"
assert_contains "$err" "FAIL-FAST stopped at estop (SURVIVED)" "fast fail message"
assert_contains "$out" "DISTINCT MUTATIONS 1/1 survived, 0 unattributed" "fast stops at mutant 1"
assert_not_contains "$out" "policy-estop" "fast skips mutant 2"
assert_eq "$(wc -l < "$case_dir/logs/runner.log" | tr -d ' ')" "10" "fast fail runner count"

run_case fast_fail_unattributed env STUB_UNATTRIBUTED=policy-estop ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "1" "fast fail on unattributed exit"
assert_contains "$out" "estop                G01  KILLED" "fast killed mutant 1"
assert_contains "$out" "policy-estop         P    UNATTRIBUTED" "fast logs unattributed"
assert_contains "$err" "FAIL-FAST stopped at policy-estop (UNATTRIBUTED)" "fast fail unattributed msg"
assert_not_contains "$out" "session-estop" "fast skips mutant 3"

run_case fast_fail_crash env STUB_CRASH=policy-estop ./tools/verify-guard-mutations.sh --fast
assert_eq "$rc" "2" "fast fail on crash exit"
assert_contains "$err" "ERROR: simulated crash" "fast logs crash output"

run_case full_fail_fast env STUB_SURVIVE=estop ./tools/verify-guard-mutations.sh --full --fail-fast
assert_eq "$rc" "1" "full fail-fast exit"
assert_contains "$err" "FAIL-FAST stopped at estop (SURVIVED)" "full fail-fast message"
assert_eq "$(wc -l < "$case_dir/logs/runner.log" | tr -d ' ')" "18" "full fail-fast runs full suite for mutant 1 only"

echo "SMOKE PASS: 19/19 cases"
