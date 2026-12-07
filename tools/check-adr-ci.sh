#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"

BASE_REF="main"
ALLOW_LEGACY_TS=0
ALLOW_POLICY_UPDATE=0
STRICT_MODE=0
PRINT_SSOT=0

if [ "${CI:-}" = "true" ]; then
  STRICT_MODE=1
fi

while [ "$#" -gt 0 ]; do
  case "$1" in
    --base)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "check-adr-ci.sh: --base requires a git ref" >&2
        exit 2
      fi
      BASE_REF="$2"
      shift 2
      ;;
    --allow-legacy-ts)
      ALLOW_LEGACY_TS=1
      shift
      ;;
    --allow-policy-update)
      ALLOW_POLICY_UPDATE=1
      shift
      ;;
    --strict)
      STRICT_MODE=1
      shift
      ;;
    --print-ssot)
      PRINT_SSOT=1
      shift
      ;;
    -h|--help)
      echo "Usage: bash tools/check-adr-ci.sh [--base <git-ref>] [--allow-legacy-ts] [--allow-policy-update] [--strict] [--print-ssot]"
      exit 0
      ;;
    *)
      echo "check-adr-ci.sh: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

join_by() {
  local sep="$1"
  shift
  local out=""
  local item
  for item in "$@"; do
    if [ -z "$out" ]; then
      out="$item"
    else
      out="${out}${sep}${item}"
    fi
  done
  printf '%s' "$out"
}

join_stage10_pkgs() {
  local out=""
  local spec pkg extra_flags extra
  for spec in "$@"; do
    extra=""
    IFS='|' read -r pkg extra_flags extra <<< "$spec"
    if [ -z "$out" ]; then
      out="$pkg"
    else
      out="${out}+${pkg}"
    fi
  done
  printf '%s' "$out"
}

ROOT_MANIFEST_REL="Cargo.toml"
SERVER_MANIFEST_REL="server-rs/Cargo.toml"
GPUI_MANIFEST_REL="experiments/desk-gpui/Cargo.toml"
LINT_DIFF_REL="tools/lint-diff.sh"
ARCH_RULES_REL=".agent-flow/arch-rules.toml"
GENERATED_CONTRACTS_REL="app/apps/web/src/generated/contracts"

ROOT_MANIFEST="$REPO_ROOT/$ROOT_MANIFEST_REL"
SERVER_MANIFEST="$REPO_ROOT/$SERVER_MANIFEST_REL"
GPUI_MANIFEST="$REPO_ROOT/$GPUI_MANIFEST_REL"
LINT_DIFF_SCRIPT="$REPO_ROOT/$LINT_DIFF_REL"
ARCH_RULES_CONFIG="$REPO_ROOT/$ARCH_RULES_REL"
GENERATED_CONTRACTS_DIR="$REPO_ROOT/$GENERATED_CONTRACTS_REL"

ADR_LINT_PKG="af-adr-lint"
DESK_PROTOCOL_PKG="desk-protocol"
PROVIDER_EXEC_PKG="af-provider-exec"
PROVIDER_EXEC_BENCH_BIN_NAME="af-provider-exec-bench"
DESK_SERVER_PKG="af-desk-server"
CONFORMANCE_TEST_TARGET="provider_conformance"
ARCH_LINT_PKG="af-arch-lint"
DESK_TOOLS_PKG="af-desk-tools"
JOURNEY_RUNNER_PKG="af-journey-runner"
LEADER_MCP_PKG="af-leader-mcp"

G1_SERVER_PKGS=(
  "$DESK_SERVER_PKG"
  "$LEADER_MCP_PKG"
  "$DESK_TOOLS_PKG"
  "$JOURNEY_RUNNER_PKG"
)

STAGE7_NODE_SCRIPTS=(
  "app/scripts/lint-af-boundaries.mjs"
  "app/scripts/lint-single-core.mjs"
)

STAGE10_CARGO_TEST_SPECS=(
  "$DESK_TOOLS_PKG|"
  "$JOURNEY_RUNNER_PKG|--lib --bins"
)

G1_SERVER_PKGS_SUMMARY="$(join_by '+' ${G1_SERVER_PKGS[@]+"${G1_SERVER_PKGS[@]}"})"
STAGE7_NODE_SCRIPTS_SUMMARY="$(join_by ',' ${STAGE7_NODE_SCRIPTS[@]+"${STAGE7_NODE_SCRIPTS[@]}"})"
STAGE10_PKGS_SUMMARY="$(join_stage10_pkgs ${STAGE10_CARGO_TEST_SPECS[@]+"${STAGE10_CARGO_TEST_SPECS[@]}"})"

CI_STAGE_INVENTORY=(
  "1|af_adr_lint|run_stage_1|af-adr-lint Rust self-test suite|${SERVER_MANIFEST_REL}:${ADR_LINT_PKG}"
  "2|adr_diff_lint|run_stage_2|ADR diff + manifest lint|${LINT_DIFF_REL}"
  "3|rustfmt_changed|run_stage_3|rustfmt --edition 2024 --check on changed .rs files|rustfmt"
  "4|clippy_server_rs|run_stage_4|cargo clippy (server-rs workspace)|${SERVER_MANIFEST_REL}:--workspace"
  "5|clippy_desk_protocol|run_stage_5|cargo clippy (desk-protocol)|${GPUI_MANIFEST_REL}:${DESK_PROTOCOL_PKG}"
  "6|gate_g1|run_stage_6|Gate G1: Rust release sizes, zero-deps, Rust < Bun/Node bench, and server/MCP budgets|${ROOT_MANIFEST_REL}:${PROVIDER_EXEC_PKG}+${PROVIDER_EXEC_BENCH_BIN_NAME},${SERVER_MANIFEST_REL}:${G1_SERVER_PKGS_SUMMARY}"
  "7|repo_guards_and_node_lints|run_stage_7|Rust repo guards & Node af boundary/single-core lints|${LINT_DIFF_REL},${STAGE7_NODE_SCRIPTS_SUMMARY}"
  "8|provider_conformance|run_stage_8|provider_conformance test suite|${SERVER_MANIFEST_REL}:${DESK_SERVER_PKG}::${CONFORMANCE_TEST_TARGET}"
  "9|af_arch_lint|run_stage_9|af-arch-lint architecture boundary & meta-policy gate|${SERVER_MANIFEST_REL}:${ARCH_LINT_PKG},${ARCH_RULES_REL}"
  "10|desk_tools_and_zero_python|run_stage_10|af-desk-tools offline deterministic self-tests & zero-python gate|git:zero-python,${SERVER_MANIFEST_REL}:${STAGE10_PKGS_SUMMARY},${GENERATED_CONTRACTS_REL}"
)

TOTAL_STAGES="${#CI_STAGE_INVENTORY[@]}"
STAGE7_SKIPPED=0
STAGE7_SKIP_REASON=""

require_nonempty_unique_list() {
  local label="$1"
  shift
  if [ "$#" -eq 0 ]; then
    echo "check-adr-ci.sh: SSOT validation failed (empty list: $label)" >&2
    exit 1
  fi
  local seen=$'\n'
  local item
  for item in "$@"; do
    if [ -z "$item" ]; then
      echo "check-adr-ci.sh: SSOT validation failed (empty item in $label)" >&2
      exit 1
    fi
    case "$seen" in
      *$'\n'"$item"$'\n'*)
        echo "check-adr-ci.sh: SSOT validation failed (duplicate '$item' in $label)" >&2
        exit 1
        ;;
    esac
    seen="${seen}${item}"$'\n'
  done
}

run_stage_1() {
  cargo test --manifest-path "$SERVER_MANIFEST" -p "$ADR_LINT_PKG"
}

run_stage_2() {
  if [ ! -f "$LINT_DIFF_SCRIPT" ]; then
    echo "check-adr-ci.sh: Stage 2 failed (missing $LINT_DIFF_SCRIPT)" >&2
    exit 1
  fi
  local -a lint_args
  lint_args=(--base "$BASE_REF" --check-manifests --check-design-tokens)
  if [ "$ALLOW_LEGACY_TS" -eq 1 ]; then
    lint_args+=(--allow-legacy-ts)
  fi
  sh "$LINT_DIFF_SCRIPT" "${lint_args[@]}"
}

run_stage_3() {
  local merge_base
  merge_base="$(git -C "$REPO_ROOT" -c core.quotepath=false merge-base "$BASE_REF" HEAD)"
  if [ -z "$merge_base" ]; then
    echo "check-adr-ci.sh: git merge-base failed for $BASE_REF" >&2
    exit 2
  fi
  local changed_files_raw
  changed_files_raw="$(git -C "$REPO_ROOT" -c core.quotepath=false diff --name-only --diff-filter=ACMR "$merge_base")"
  local -a changed_rs=()
  local rel_path
  while IFS= read -r rel_path; do
    case "$rel_path" in
      *.rs)
        if [ -f "$REPO_ROOT/$rel_path" ]; then
          changed_rs+=("$REPO_ROOT/$rel_path")
        fi
        ;;
    esac
  done <<EOF
$changed_files_raw
EOF

  if [ "${#changed_rs[@]}" -gt 0 ]; then
    local rustfmt_failed=0
    local rs_file
    local fmt_out
    for rs_file in "${changed_rs[@]}"; do
      fmt_out=""
      if ! fmt_out="$(rustfmt --edition 2024 --check < "$rs_file")"; then
        rustfmt_failed=1
      fi
      if [ -n "$fmt_out" ]; then
        echo "Diff in $rs_file:"
        printf '%s\n' "$fmt_out"
        rustfmt_failed=1
      fi
    done
    if [ "$rustfmt_failed" -ne 0 ]; then
      exit 1
    fi
  else
    echo "[stage 3/${TOTAL_STAGES}] no changed .rs files"
  fi
}

run_stage_4() {
  cargo clippy --manifest-path "$SERVER_MANIFEST" --workspace --tests -- -D warnings
}

run_stage_5() {
  cargo clippy --manifest-path "$GPUI_MANIFEST" -p "$DESK_PROTOCOL_PKG" --tests -- -D warnings
}

run_stage_6() {
  local dep_tree
  dep_tree="$(cargo tree --manifest-path "$ROOT_MANIFEST" -p "$PROVIDER_EXEC_PKG" --edges normal,build)"
  if [ -z "$dep_tree" ]; then
    echo "check-adr-ci.sh: Stage 6 failed (empty cargo tree output for $PROVIDER_EXEC_PKG)" >&2
    exit 1
  fi
  local dep_lines
  dep_lines="$(printf '%s\n' "$dep_tree" | wc -l | tr -d ' ')"
  if [ "$dep_lines" -ne 1 ]; then
    echo "check-adr-ci.sh: crates/$PROVIDER_EXEC_PKG must have 0 external dependencies:" >&2
    printf '%s\n' "$dep_tree" >&2
    exit 1
  fi

  cargo build --locked --manifest-path "$ROOT_MANIFEST" -p "$PROVIDER_EXEC_PKG" --bins --release

  local -a server_pkg_args=()
  local pkg
  for pkg in "${G1_SERVER_PKGS[@]}"; do
    server_pkg_args+=(-p "$pkg")
  done
  cargo build --locked --manifest-path "$SERVER_MANIFEST" "${server_pkg_args[@]}" --release

  local root_target_dir server_target_dir
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    root_target_dir="$CARGO_TARGET_DIR"
    server_target_dir="$CARGO_TARGET_DIR"
  else
    root_target_dir="$REPO_ROOT/target"
    server_target_dir="$REPO_ROOT/server-rs/target"
  fi
  local provider_exec_bench_bin="$root_target_dir/release/$PROVIDER_EXEC_BENCH_BIN_NAME"
  local desk_tools_bin="$server_target_dir/release/$DESK_TOOLS_PKG"

  cargo test --locked --manifest-path "$ROOT_MANIFEST" -p "$PROVIDER_EXEC_PKG"

  local -a bench_args=(--iterations 1000 --strict-vs-js --repo-root "$REPO_ROOT")
  local -a gate_args=(size-speed-gate --repo-root "$REPO_ROOT" --root-target-dir "$root_target_dir" --server-target-dir "$server_target_dir")
  if [ "$STRICT_MODE" -eq 1 ]; then
    gate_args+=(--strict)
  else
    if ! command -v bun >/dev/null 2>&1; then
      bench_args+=(--allow-missing-bun)
      gate_args+=(--allow-missing-bun)
    fi
    if ! command -v node >/dev/null 2>&1; then
      bench_args+=(--allow-missing-node)
      gate_args+=(--allow-missing-node)
    fi
  fi

  if [ ! -x "$provider_exec_bench_bin" ]; then
    echo "check-adr-ci.sh: Stage 6 failed (missing executable $provider_exec_bench_bin)" >&2
    exit 1
  fi
  if [ ! -x "$desk_tools_bin" ]; then
    echo "check-adr-ci.sh: Stage 6 failed (missing executable $desk_tools_bin)" >&2
    exit 1
  fi

  "$provider_exec_bench_bin" "${bench_args[@]}"
  "$desk_tools_bin" "${gate_args[@]}"
}

run_stage_7() {
  if [ ! -f "$LINT_DIFF_SCRIPT" ]; then
    echo "check-adr-ci.sh: Stage 7 failed (missing $LINT_DIFF_SCRIPT)" >&2
    exit 1
  fi
  sh "$LINT_DIFF_SCRIPT" --repo-root "$REPO_ROOT" --check-repo-guards --repo-guards-base "$BASE_REF"

  if ! command -v node >/dev/null 2>&1; then
    if [ "$STRICT_MODE" -eq 1 ]; then
      echo "check-adr-ci.sh: Stage 7 failed (node unavailable under CI=true/--strict)" >&2
      exit 1
    fi
    STAGE7_SKIPPED=1
    STAGE7_SKIP_REASON="node unavailable"
    echo "[stage 7/${TOTAL_STAGES}] SKIPPED (local only): node unavailable (CI=true/--strict fails closed)"
  elif [ "$STRICT_MODE" -eq 1 ] && ! command -v pnpm >/dev/null 2>&1; then
    echo "check-adr-ci.sh: Stage 7 failed (pnpm unavailable under CI=true/--strict)" >&2
    exit 1
  elif [ ! -d "$REPO_ROOT/app/node_modules/vitest" ]; then
    if [ "$STRICT_MODE" -eq 1 ]; then
      echo "check-adr-ci.sh: Stage 7 failed (app/node_modules/vitest missing under CI=true/--strict; run 'pnpm --dir app install --frozen-lockfile')" >&2
      exit 1
    fi
    STAGE7_SKIPPED=1
    STAGE7_SKIP_REASON="app/node_modules/vitest not installed"
    echo "[stage 7/${TOTAL_STAGES}] SKIPPED (local only): app/node_modules/vitest not installed (CI=true/--strict fails closed)"
  else
    local node_script
    for node_script in "${STAGE7_NODE_SCRIPTS[@]}"; do
      if [ ! -f "$REPO_ROOT/$node_script" ]; then
        echo "check-adr-ci.sh: Stage 7 failed (missing $REPO_ROOT/$node_script)" >&2
        exit 1
      fi
      node "$REPO_ROOT/$node_script"
    done
  fi
}

run_stage_8() {
  cargo test --manifest-path "$SERVER_MANIFEST" -p "$DESK_SERVER_PKG" --test "$CONFORMANCE_TEST_TARGET"
}

run_stage_9() {
  local -a arch_lint_args=(check --repo-root "$REPO_ROOT" --config "$ARCH_RULES_CONFIG")
  if [ -n "$BASE_REF" ]; then
    if ! git -C "$REPO_ROOT" rev-parse --verify "${BASE_REF}^{commit}" >/dev/null 2>&1; then
      echo "check-adr-ci.sh: Stage 9 failed (invalid --base ref: $BASE_REF)" >&2
      exit 2
    fi
    arch_lint_args+=(--base "$BASE_REF")
  fi
  if [ "$ALLOW_POLICY_UPDATE" -eq 1 ]; then
    arch_lint_args+=(--allow-policy-update)
  fi
  cargo run --quiet --manifest-path "$SERVER_MANIFEST" -p "$ARCH_LINT_PKG" --bin "$ARCH_LINT_PKG" -- "${arch_lint_args[@]}"
}

run_stage_10() {
  local zero_py_files
  zero_py_files="$(git -C "$REPO_ROOT" ls-files '*.py')"
  if [ -n "$zero_py_files" ]; then
    echo "check-adr-ci.sh: Stage 10 failed (tracked Python files found; ADR-0019 requires zero Python):" >&2
    printf '%s\n' "$zero_py_files" >&2
    exit 1
  fi

  local spec pkg extra_flags
  local -a flag_arr
  for spec in "${STAGE10_CARGO_TEST_SPECS[@]}"; do
    IFS='|' read -r pkg extra_flags <<< "$spec"
    if [ -z "$pkg" ]; then
      echo "check-adr-ci.sh: Stage 10 failed (empty cargo test package spec)" >&2
      exit 1
    fi
    if [ -n "$extra_flags" ]; then
      flag_arr=()
      read -r -a flag_arr <<< "$extra_flags"
      if [ "${#flag_arr[@]}" -gt 0 ]; then
        cargo test --locked --manifest-path "$SERVER_MANIFEST" -p "$pkg" "${flag_arr[@]}"
      else
        cargo test --locked --manifest-path "$SERVER_MANIFEST" -p "$pkg"
      fi
    else
      cargo test --locked --manifest-path "$SERVER_MANIFEST" -p "$pkg"
    fi
  done

  if ! cargo run --locked --manifest-path "$SERVER_MANIFEST" \
    -p "$DESK_TOOLS_PKG" --bin "$DESK_TOOLS_PKG" -- gen-ts-contracts \
    --out "$GENERATED_CONTRACTS_DIR" --check; then
    echo "check-adr-ci.sh: Stage 10 failed (generated TS contracts drifted; run af-desk-tools gen-ts-contracts --out $GENERATED_CONTRACTS_REL)" >&2
    exit 1
  fi

  local untracked_contracts
  untracked_contracts="$(git -C "$REPO_ROOT" ls-files --others --exclude-standard -- "$GENERATED_CONTRACTS_REL")"
  if [ -n "$untracked_contracts" ]; then
    echo "check-adr-ci.sh: Stage 10 failed (untracked generated contract files detected):" >&2
    printf '%s\n' "$untracked_contracts" >&2
    exit 1
  fi
}

validate_ssot_inventory() {
  if [ "$TOTAL_STAGES" -eq 0 ]; then
    echo "check-adr-ci.sh: SSOT validation failed (CI_STAGE_INVENTORY is empty)" >&2
    exit 1
  fi
  require_nonempty_unique_list "G1_SERVER_PKGS" ${G1_SERVER_PKGS[@]+"${G1_SERVER_PKGS[@]}"}
  require_nonempty_unique_list "STAGE7_NODE_SCRIPTS" ${STAGE7_NODE_SCRIPTS[@]+"${STAGE7_NODE_SCRIPTS[@]}"}
  require_nonempty_unique_list "STAGE10_CARGO_TEST_SPECS" ${STAGE10_CARGO_TEST_SPECS[@]+"${STAGE10_CARGO_TEST_SPECS[@]}"}

  local seen_stage10_pkgs=" "
  local spec pkg extra_flags spec_extra
  local -a parsed_flags
  for spec in "${STAGE10_CARGO_TEST_SPECS[@]}"; do
    spec_extra=""
    IFS='|' read -r pkg extra_flags spec_extra <<< "$spec"
    if [ -n "$spec_extra" ]; then
      echo "check-adr-ci.sh: SSOT validation failed (malformed STAGE10_CARGO_TEST_SPECS entry: $spec)" >&2
      exit 1
    fi
    case "$pkg" in
      ""|*[[:space:]]*)
        echo "check-adr-ci.sh: SSOT validation failed (invalid Stage 10 package in '$spec')" >&2
        exit 1
        ;;
    esac
    case "$seen_stage10_pkgs" in
      *" $pkg "*)
        echo "check-adr-ci.sh: SSOT validation failed (duplicate Stage 10 package: $pkg)" >&2
        exit 1
        ;;
    esac
    seen_stage10_pkgs="${seen_stage10_pkgs}${pkg} "
    if [ -n "$extra_flags" ]; then
      parsed_flags=()
      read -r -a parsed_flags <<< "$extra_flags" || true
      if [ "${#parsed_flags[@]}" -eq 0 ]; then
        echo "check-adr-ci.sh: SSOT validation failed (whitespace-only flags in '$spec')" >&2
        exit 1
      fi
    fi
  done

  local expected_num=1
  local seen_ids=" "
  local seen_runners=" "
  local entry stage_num stage_id runner_fn stage_title stage_targets extra
  for entry in "${CI_STAGE_INVENTORY[@]}"; do
    extra=""
    IFS='|' read -r stage_num stage_id runner_fn stage_title stage_targets extra <<< "$entry"
    if [ -n "$extra" ] || [ -z "$stage_num" ] || [ -z "$stage_id" ] || [ -z "$runner_fn" ] || [ -z "$stage_title" ] || [ -z "$stage_targets" ]; then
      echo "check-adr-ci.sh: SSOT validation failed (malformed entry: $entry)" >&2
      exit 1
    fi
    if [ "$stage_num" != "$expected_num" ]; then
      echo "check-adr-ci.sh: SSOT validation failed (expected stage $expected_num, got $stage_num)" >&2
      exit 1
    fi
    case "$runner_fn" in
      run_stage_*) ;;
      *)
        echo "check-adr-ci.sh: SSOT validation failed (runner_fn must start with run_stage_: $runner_fn)" >&2
        exit 1
        ;;
    esac
    case "$seen_ids" in
      *" $stage_id "*)
        echo "check-adr-ci.sh: SSOT validation failed (duplicate stage_id: $stage_id)" >&2
        exit 1
        ;;
    esac
    case "$seen_runners" in
      *" $runner_fn "*)
        echo "check-adr-ci.sh: SSOT validation failed (duplicate runner_fn: $runner_fn)" >&2
        exit 1
        ;;
    esac
    if ! declare -F "$runner_fn" >/dev/null 2>&1; then
      echo "check-adr-ci.sh: SSOT validation failed (missing runner function: $runner_fn)" >&2
      exit 1
    fi
    seen_ids="${seen_ids}${stage_id} "
    seen_runners="${seen_runners}${runner_fn} "
    expected_num=$((expected_num + 1))
  done

  local declared_raw
  declared_raw="$(declare -F)"
  local decl_line _decl_kw _flag_kw declared_fn
  while IFS= read -r decl_line; do
    [ -n "$decl_line" ] || continue
    _decl_kw=""
    _flag_kw=""
    declared_fn=""
    read -r _decl_kw _flag_kw declared_fn <<< "$decl_line"
    case "$declared_fn" in
      run_stage_*)
        case "$seen_runners" in
          *" $declared_fn "*) ;;
          *)
            echo "check-adr-ci.sh: SSOT validation failed (orphan stage function not in CI_STAGE_INVENTORY: $declared_fn)" >&2
            exit 1
            ;;
        esac
        ;;
    esac
  done <<EOF
$declared_raw
EOF
}

main() {
  validate_ssot_inventory

  if [ "$PRINT_SSOT" -eq 1 ]; then
    echo "SSOT_TOTAL_STAGES=${TOTAL_STAGES}"
    local entry
    for entry in "${CI_STAGE_INVENTORY[@]}"; do
      echo "STAGE|${entry}"
    done
    exit 0
  fi

  local executed_stages=0
  local entry stage_num stage_id runner_fn stage_title stage_targets rendered_title
  for entry in "${CI_STAGE_INVENTORY[@]}"; do
    IFS='|' read -r stage_num stage_id runner_fn stage_title stage_targets <<< "$entry"
    rendered_title="$stage_title"
    case "$stage_id" in
      adr_diff_lint|af_arch_lint)
        rendered_title="${stage_title} (base=${BASE_REF})"
        ;;
    esac
    echo "[stage ${stage_num}/${TOTAL_STAGES}] ${rendered_title}"
    "$runner_fn"
    executed_stages=$((executed_stages + 1))
  done

  if [ "$executed_stages" -ne "$TOTAL_STAGES" ]; then
    echo "check-adr-ci.sh: stage execution mismatch (executed=${executed_stages}, expected=${TOTAL_STAGES})" >&2
    exit 1
  fi

  if [ "$STAGE7_SKIPPED" -eq 1 ]; then
    if [ "$STRICT_MODE" -eq 1 ]; then
      echo "check-adr-ci.sh: Stage 7 skipped under STRICT_MODE=1" >&2
      exit 1
    fi
    echo "PASS (local): $((TOTAL_STAGES - 1))/${TOTAL_STAGES} stages ran; Stage 7 skipped (${STAGE7_SKIP_REASON}; CI=true fails closed)"
  else
    echo "check-adr-ci.sh: all ${TOTAL_STAGES} stages passed"
  fi
}

main "$@"
