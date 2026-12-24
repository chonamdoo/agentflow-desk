#!/usr/bin/env bash
set -euo pipefail

if [[ ${AFDESK_B_OFF:-0} == 1 || ${AF_B_OFF:-0} == 1 ]]; then
    echo "SKIP guard mutations (Class B disabled)"
    exit 0
fi

root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
target_parent=${CARGO_TARGET_DIR:-${TMPDIR:-/tmp}}
mkdir -p "$target_parent"
tmp=$(mktemp -d "$(cd "$target_parent" && pwd -P)/af-guard-mutations.XXXXXX")
tree=$tmp/tree
cleanup() {
    if [[ -e $tree/.git ]]; then git -C "$root" worktree remove --force "$tree" || true; fi
    rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP
git -C "$root" worktree add --quiet --detach "$tree" HEAD
echo "Guard mutations at $(git -C "$tree" rev-parse HEAD)"
cd "$tree"
unset CARGO_BUILD_BUILD_DIR
export CARGO_TARGET_DIR=$tmp/target
runner=$CARGO_TARGET_DIR/debug/af-journey-runner
server=$CARGO_TARGET_DIR/debug/af-desk-server
policy=server-rs/crates/af-policy/src/lib.rs
src=server-rs/crates/af-desk-server/src

replace() {
    local file=$1 old=$2 new=$3 count=${4:-1}
    OLD="$old" NEW="$new" awk -v expected="$count" '
        { source = source $0 "\n" }
        END {
            old = ENVIRON["OLD"]
            while ((pos = index(source, old)) != 0) {
                printf "%s%s", substr(source, 1, pos - 1), ENVIRON["NEW"]
                source = substr(source, pos + length(old))
                matches++
            }
            printf "%s", source
            if (matches != expected) exit 2
        }' "$file" > "$tmp/edit" || { echo "Mutation site changed in $file: $old" >&2; return 2; }
    cat "$tmp/edit" > "$file"
}

mutate() {
    case "$1" in
        estop) replace 'server-rs/crates/af-desk-db/src/bot_workflows.rs' 'if let Some(reason) = af_protocol::policy::stop_decision(&stop) {' 'if false && af_protocol::policy::stop_decision(&stop).is_some() { let reason = af_protocol::policy::PolicyDenyReason::EstopActive;' ;;
        policy-estop) replace "$policy" '        input.estop,' '        false,' ;;
        session-estop) replace "$src/policy_shadow.rs" 'Ok((active, _, _)) => active,
        Err(_) => true,' 'Ok((_, _, _)) => false,
        Err(_) => true,' ;;
        effective-estop) replace "$policy" 'if let Some(reason) = stop_decision(&input.stop) {' 'if let Some(reason) = stop_decision(&input.stop).filter(|reason| *reason != PolicyDenyReason::EstopActive) {' ;;
        config-directory) replace 'server-rs/crates/af-protocol/src/policy.rs' '[".git", ".ssh", ".aws"]' '[]' ;;
        room-estop) replace "$src/room_runner.rs" 'if let Err(reason) = stop_res {' 'if let Err(reason) = stop_res.or_else(|reason| if reason == af_protocol::policy::PolicyDenyReason::EstopActive { Ok(()) } else { Err(reason) }) {' ;;
        mobile-scope) replace "$src/auth.rs" '|| matches_path_prefix(path, "/api/network")
        || matches_path_prefix(path, "/api/secrets")' '|| matches_path_prefix(path, "/api/network")' ;;
        protected-directory) replace "$policy" '[".git", ".agent-flow", ".ssh", ".aws"]' '[]' ;;
        disabled-provider) replace 'server-rs/crates/af-desk-db/src/settings.rs' 'pub fn is_provider_disabled(id: &str, disabled: &[String]) -> bool {' 'pub fn is_provider_disabled(id: &str, disabled: &[String]) -> bool { if !id.is_empty() || !disabled.is_empty() { return false; }' ;;
        policy-disabled) replace "$policy" 'policy_access(true, false, false, false, disabled)' 'policy_access(true, false, false, false, disabled && norm.is_empty())' ;;
        mobile-release)
            replace "$src/routes_batch3/mobile_parity.rs" 'if mobile_device_id.is_none() && is_owner_approval_actor(ctx.actor) {
        let res = run_db(ctx.db, move |db| db.set_estop(false))' 'if mobile_device_id.is_some() || is_owner_approval_actor(ctx.actor) {
        let res = run_db(ctx.db, move |db| db.set_estop(false))' ;;
        unattended-argv)
            replace "$src/providers/claude.rs" 'TurnPermissionPolicy::UnattendedReject => {
                    inner.push("--permission-mode".to_string());
                    inner.push("dontAsk".to_string());' 'TurnPermissionPolicy::UnattendedReject => {
                    inner.push("--dangerously-skip-permissions".to_string());' ;;
        boot-hold) replace "$policy" 'let normal = input.host_mode == HostMode::Normal;' 'let normal = true;' ;;
        scope-paused) replace "$policy" '        input.scope_paused,' '        false,' ;;
        project-paused) replace "$policy" '        input.project_paused,' '        false,' ;;
        model-allowlist) replace "$policy" 'entry.model.trim() == model' '!model.is_empty()' 2 ;;
        account-allowlist) replace "$policy" '&& entry.account.trim() == account' '&& !account.is_empty()' ;;
        unavailable-account)
            replace "$policy" '    Err(PolicyDenyReason::AccountUnavailable)
}' '    Ok(ResolvedModel { provider, model: model.to_string(), account: requested_account.to_string(), used_backup: false })
}' ;;
        protected-target) replace "$policy" 'if has_protected_write_target(&input.protected_paths) {' 'if false {' ;;
        read-only) replace "$policy" 'if autonomy == AutonomyLevel::ReadOnly
        && matches!' 'if false
        && matches!' ;;
        provider-resolve-err) replace "$policy" '            match resolve_model(model_input) {
                Ok(resolved) => Some(resolved),
                Err(reason) => return PolicyDecision::Deny(reason),
            }' '            match resolve_model(model_input) {
                Ok(resolved) => Some(resolved),
                Err(_) => None,
            }' ;;
        pinned-provider) replace "$policy" 'if let Some(req_provider) = provider.as_deref()' 'if let Some(req_provider) = provider.as_deref().filter(|_| false)' ;;
        pinned-model-provider) replace "$policy" '                if let Err(reason) =
                    provider_decision(&model_input.provider, &input.disabled_providers)
                {
                    return PolicyDecision::Deny(reason);
                }' '                let _ = provider_decision(&model_input.provider, &input.disabled_providers);' ;;
        pinned-model) replace "$policy" '                    Err(reason) => return PolicyDecision::Deny(reason),' '                    Err(_) => None,' ;;
        parent-traversal) replace "$policy" '        if segment == ".." {
            return true;
        }' '        if false && segment == ".." {
            return true;
        }' ;;
        login-dir-target) replace "$policy" '        if path_equals_or_under_folded(&norm_lower, &dir_lower) {
            return true;
        }' '        if false && path_equals_or_under_folded(&norm_lower, &dir_lower) {
            return true;
        }' ;;
        resolution-failed) replace "$policy" '    input.resolution_failed
        || input' '    false
        || input' ;;
        approval) replace "$policy" 'policy_scalars::approval_advances(!approved)' 'policy_scalars::approval_advances(approved && !approved)' ;;
        *) return 2 ;;
    esac
}

build() {
    cargo build --locked --manifest-path server-rs/Cargo.toml -p af-desk-server "$@" > "$tmp/build.log" 2>&1 ||
        { tail -40 "$tmp/build.log" >&2; return 2; }
}

suite() {
    local dir=$1 file pid pids=()
    mkdir "$dir"
    while IFS= read -r file; do
        (
            rc=0
            "$runner" run --tier fake --server-bin "$server" --only "$file" > "$dir/${file##*/}.log" 2>&1 || rc=$?
            echo "$rc" > "$dir/${file##*/}.rc"
        ) &
        pids+=("$!")
        if (( ${#pids[@]} == 6 )); then
            for pid in "${pids[@]}"; do wait "$pid"; done
            pids=()
        fi
    done < "$tmp/journeys"
    for pid in ${pids[@]+"${pids[@]}"}; do wait "$pid"; done
    local results=("$dir"/*.rc)
    (( ${#results[@]} == total_journeys )) || { echo "Incomplete suite in $dir" >&2; return 2; }
    for file in "${results[@]}"; do
        case $(cat "$file") in
            0) ;;
            1) if [[ $dir == "$tmp/base" ]]; then cat "${file%.rc}.log" >&2; return 2; fi ;;
            *) cat "${file%.rc}.log" >&2; return 2 ;;
        esac
    done
}

find tests/journeys -name '*.journey.json' ! -name TEMPLATE.journey.json -type f | LC_ALL=C sort > "$tmp/journeys"
total_journeys=$(wc -l < "$tmp/journeys" | tr -d ' ')
(( total_journeys > 0 ))

main=$src/main.rs
replace "$main" '    let listener = match bind_listener' '    if config.host != "127.0.0.1" || config.port != 0 || config.version != "0.2.0-journey-l1"
        || !config.data_dir.as_deref().and_then(|p| p.parent()).is_some_and(|root| root.join("fake/state.json").is_file()) {
        return ExitCode::from(2);
    }
    let listener = match bind_listener'

build -p af-journey-runner
suite "$tmp/base"
echo "BASELINE $total_journeys/$total_journeys PASS"

matrix_total=0
matrix_survived=0
baseline_total=0
baseline_survived=0
invalid=0
while read -r mutant domain journey step mismatch; do
    mutate "$mutant"
    build
    dir="$tmp/$mutant"
    suite "$dir"
    logs=("$dir/$journey"-*.journey.json.log)
    [[ ${#logs[@]} == 1 && -f ${logs[0]} ]] || { echo "Missing or ambiguous witness: $journey" >&2; exit 2; }
    result=SURVIVED
    if [[ $(cat "${logs[0]%.log}.rc") == 1 ]] && grep -Eq "^ERROR: ($step: )?$mismatch" "${logs[0]}"; then
        result=KILLED
    else
        for file in "$dir"/*.rc; do
            if [[ $(cat "$file") != 0 ]]; then
                result=UNATTRIBUTED
                head -c 600 "${file%.rc}.log" >&2
                echo >&2
            fi
        done
    fi
    printf '%-20s %-4s %-12s %s %s\n' "$mutant" "$domain" "$result" "$journey" "$step"
    if [[ $result == UNATTRIBUTED ]]; then invalid=$((invalid + 1)); fi
    if [[ $result == SURVIVED ]]; then matrix_survived=$((matrix_survived + 1)); fi
    if [[ $domain == G* ]]; then
        baseline_total=$((baseline_total + 1))
        if [[ $result == SURVIVED ]]; then baseline_survived=$((baseline_survived + 1)); fi
    fi
    matrix_total=$((matrix_total + 1))
    git diff --name-only -- server-rs | while IFS= read -r file; do
        if [[ $file != "$main" ]]; then git restore -- "$file"; fi
    done
    git diff --quiet -- server-rs ":(exclude)$main" || { echo "Restore verification failed after $mutant" >&2; exit 2; }
done <<'MATRIX'
estop G01 r11-workflow r11-workflow-create-estop status 201 != 403
policy-estop P r06 r6-automation-blocked-by-estop status 200 != 403
session-estop G02 r11-guard r11-session-estop status (201 != 403|409 != 403 .*"code":"estop_active")
mobile-scope G03 r11-guard r11-mobile-secrets status 200 != 403
config-directory G04 r11-guard r11-config-write status 200 != 403
disabled-provider G05 r11-pinned r11-provider-disabled-status json '/disabled' got false
policy-disabled P r07 r7-x03-automation-provider-disabled status 200 != 409
effective-estop P06 r11-room r11-room-start room terminal status 'COMPLETED' != 'ESTOPPED'
mobile-release G07 r11-guard r11-mobile-release status 200 != 403
unattended-argv G08 j07 j7-dc2-1sub-manual-triangulate (bypassFlags .*--dangerously-skip-permissions|missing flag.*dontAsk)
boot-hold P r11-guard r11-boot-policy json '/allowed' got true
scope-paused P r06 r6-automation-blocked-by-scope-pause status 200 != 409
project-paused P r06 r6-automation-blocked-by-project-pause status 200 != 409
model-allowlist P r07 r7-initial-unregistered-model-blocked status 201 != 409
provider-resolve-err P r11-account r11-account-denied json '/allowed' got true
account-allowlist P r11-account r11-account-denied json '/allowed' got true
unavailable-account P r11-account r11-backup-denied session turn terminal status 'completed' != 'failed'
room-estop G06 r11-room r11-room-start (room terminal status 'COMPLETED' != 'ESTOPPED'|db 'events' expected <= 2, got)
protected-directory P r09 r9-exec-session-protected-git-denied status 201 != 403
protected-target P r09 r9-exec-session-protected-git-denied status 201 != 403
parent-traversal P r11-guard r11-protected-parent json '/allowed' got true
login-dir-target P r11-guard r11-protected-login-dir json '/allowed' got true
resolution-failed P r11-guard r11-protected-resolution-failed json '/allowed' got true
read-only P r11-guard r11-read-only json '/allowed' got true
pinned-provider P r11-pinned r11-pinned-disabled status 200 != 409
pinned-model-provider P r11-pinned r11-pinned-disabled status 200 != 409
pinned-model P r11-pinned r11-pinned-model status 200 != 409
approval P r09 r9-reject-run-1 json '/workflowRun/status' got
MATRIX

echo "BASELINE DOMAINS $baseline_survived/$baseline_total survived"
echo "DISTINCT MUTATIONS $matrix_survived/$matrix_total survived, $invalid unattributed"
(( invalid == 0 && baseline_total == 8 && baseline_survived <= 1 && 100 * matrix_survived <= 10 * matrix_total ))
