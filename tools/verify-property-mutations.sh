#!/bin/sh
set -eu

selection=
expected=0
for id in "$@"; do
    case "$id" in
        M0[1-9]|M10) ;;
        *) echo "usage: $0 [M01 ... M10]; unknown mutation: $id" >&2; exit 2 ;;
    esac
    case " $selection " in *" $id "*) continue ;; esac
    selection="$selection $id"
    expected=$((expected + 1))
done
[ "$expected" -gt 0 ] || expected=10

root=$(git rev-parse --show-toplevel)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/af-property-mutations.XXXXXX")
tree=$tmp/tree
target=
cleanup() {
    if [ -e "$tree/.git" ]; then
        git -C "$root" worktree remove --force "$tree"
    fi
    if [ -n "$target" ]; then rm -rf "$target"; fi
    rm -rf "$tmp"
}
trap cleanup 0
trap 'exit 1' HUP INT TERM

git -C "$root" worktree add --quiet --detach "$tree" HEAD
git -C "$root" diff --binary HEAD > "$tmp/local.patch"
if [ -s "$tmp/local.patch" ]; then
    git -C "$tree" apply "$tmp/local.patch"
fi
git -C "$root" ls-files --others --exclude-standard -z > "$tmp/untracked"
rsync -a --from0 --files-from="$tmp/untracked" "$root/" "$tree/"
cd "$tree"
mkdir "$tmp/fixtures"
export TMPDIR="$tmp/fixtures"
target_parent=${CARGO_TARGET_DIR:-$tmp}
mkdir -p "$target_parent"
target=$(mktemp -d "$target_parent/mutations.XXXXXX")
export CARGO_TARGET_DIR="$target"
unset CARGO_BUILD_BUILD_DIR
export SEED="${SEED:-0x754}"

server=server-rs/Cargo.toml
client=experiments/desk-gpui/Cargo.toml
protocol=server-rs/crates/af-protocol/src
db=server-rs/crates/af-desk-db/src
db_base=server-rs/crates/af-desk-db-base/src
host=server-rs/crates/af-desk-server/src
desk=experiments/desk-gpui/crates/desk-protocol/src
gallery=experiments/desk-gpui/crates/desk-gpui/src/gallery
killed=0
survived=0

run_case() {
    case $package in
        af-desk-server) set -- --features test-support ;;
        *) set -- ;;
    esac
    cargo test --offline --locked --manifest-path "$manifest" -p "$package" "$@" --test "$test_target" -- "$test_name" --exact --nocapture
}

mutation() {
    id=$1 file=$2 anchor=$3 replacement=$4 manifest=$5 package=$6 test_target=$7 test_name=$8
    property=P-${id#M}
    control=${9:-}
    if [ -n "$selection" ]; then
        case " $selection " in *" $id "*) ;; *) return 0 ;; esac
    fi
    log=$tmp/$id.log
    if ! run_case > "$log" 2>&1 || ! grep -Fqx "test $test_name ... ok" "$log"; then
        cat "$log" >&2
        echo "$id baseline failed or test missing" >&2
        exit 1
    fi
    cp "$file" "$tmp/original"
    awk -v old="$anchor" -v new="$replacement" '
        $0 == old { print new; matches++; next }
        { print }
        END { if (matches != 1) exit 1 }
    ' "$tmp/original" > "$tmp/changed" || {
        echo "$id expected exactly one mutation site in $file" >&2
        exit 1
    }
    cp "$tmp/changed" "$file"
    if run_case > "$log" 2>&1; then
        if [ -n "$control" ]; then
            echo "$property negative control survived: $control" >&2
            exit 1
        fi
        survived=$((survived + 1))
        echo "$id $property SURVIVED"
    elif grep -Fqx "test $test_name ... FAILED" "$log" &&
         grep -q "^$property SEED=0x[0-9a-f]* original=.* smallest=" "$log"; then
        witness=$(grep "^$property SEED=.* smallest=" "$log" | head -n 1)
        case "$witness" in *"evaluation panicked:"*) cat "$log" >&2; exit 1 ;; esac
        if [ -n "$control" ]; then
            printf '%s negative control (%s): %s\n' "$property" "$control" "$witness"
        else
            killed=$((killed + 1))
            printf '%s KILLED  %s\n' "$id" "$witness"
        fi
    else
        cat "$log" >&2
        echo "$id failed without a property counterexample" >&2
        exit 1
    fi
    cp "$tmp/original" "$file"
    if [ -n "$selection" ] && { ! run_case > "$log" 2>&1 || ! grep -Fqx "test $test_name ... ok" "$log"; }; then
        cat "$log" >&2
        echo "$id restored original failed" >&2
        exit 1
    fi
}

mutation M01 "server-rs/crates/af-policy/src/policy_scalars.rs" \
    '        WORKSPACE_AUTO' \
    '        cap' \
    "$server" af-desk-server property_suite policy::property_p01_policy_matrix
mutation M02 "$protocol/policy.rs" \
    '    ".env",' \
    '' \
    "$server" af-protocol property_config_paths p02_credential_filenames
mutation M03 "$host/providers/claude.rs" \
    '        if qualified.len() > 64' \
    '        if qualified.len() > 128' \
    "$server" af-desk-server property_suite policy::property_p03_allowed_tools
mutation M03 "$db_base/write.rs" \
    '        .is_none_or(|classes| {' \
    '        .is_some_and(|classes| {' \
    "$server" af-desk-db all property_storage::p03_action_class_evidence "missing declaration"
mutation M03 "server-rs/crates/af-desk-db/migrations/20261212000000_reclassify_legacy_mcp_installs/migration.sql" \
    "WHERE risk_tier = 'read_only'" \
    "WHERE 0" \
    "$server" af-desk-db all property_storage::p03_legacy_install_tiers_after_reopen "legacy migration"
mutation M04 "$db/write.rs" \
    '                    disabled.retain(|x| x != &canonical);' \
    '                    disabled.clear();' \
    "$server" af-desk-server s8_bundle_4 provider_conformance::property_routes::property_p04_provider_commands
mutation M05 "$db/room_summary.rs" \
    '                    record_room_queue_flag_tx(tx, flags, &pair.0, now)?;' \
    '                    let _ = record_room_queue_flag_tx(tx, flags, &pair.0, now);' \
    "$server" af-desk-db all property_storage::p05_room_queue_rollback
mutation M06 "$db_base/projection_writer.rs" \
    '            && !is_existing_projection_db_intact(&self.db_path)' \
    '            && !has_valid_sqlite_header(&self.db_path)' \
    "$server" af-desk-db all property_storage::p06_projection_recovery
mutation M07 "$host/setup_status.rs" \
    '            guard.stale_providers.retain(|entry| !stale.contains(entry));' \
    '            guard.stale_providers.clear();' \
    "$server" af-desk-server property_suite cache::property_p07_cache_generations
mutation M08 "$host/capability/mod.rs" \
    '        .chain(github::ROWS)' \
    '        .chain(&github::ROWS[1..])' \
    "$server" af-desk-server property_suite wiring::property_p08_capability_routes
mutation M09 "$desk/realtime.rs" \
    '        "providers.updated" => vec![RealtimeNotice::ProvidersUpdated {' \
    '        "provider.updated" => vec![RealtimeNotice::ProvidersUpdated {' \
    "$client" desk-protocol property_client p09_realtime_reader
mutation M10 "$gallery/registry.rs" \
    '        entries: fixtures::composer::ENTRIES,' \
    '        entries: fixtures::thread_composer::ENTRIES,' \
    "$server" af-desk-server property_suite wiring::property_p10_repository_readers

printf '%s/%s KILLED (%s SURVIVORS)\n' "$killed" "$expected" "$survived"
[ "$killed" -eq "$expected" ]
