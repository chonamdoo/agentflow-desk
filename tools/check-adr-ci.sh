#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"

BASE_REF="main"
ALLOW_LEGACY_TS=0
ALLOW_POLICY_UPDATE=0
STRICT_MODE=0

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
    -h|--help)
      echo "Usage: bash tools/check-adr-ci.sh [--base <git-ref>] [--allow-legacy-ts] [--allow-policy-update] [--strict]"
      exit 0
      ;;
    *)
      echo "check-adr-ci.sh: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

echo "[stage 1/10] af-adr-lint Rust self-test suite"
cargo test --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint

echo "[stage 2/10] ADR diff + manifest lint (base=$BASE_REF)"
LINT_ARGS=(--base "$BASE_REF" --check-manifests --check-design-tokens)
if [ "$ALLOW_LEGACY_TS" -eq 1 ]; then
  LINT_ARGS+=(--allow-legacy-ts)
fi
sh "$REPO_ROOT/tools/lint-diff.sh" "${LINT_ARGS[@]}"

echo "[stage 3/10] rustfmt --edition 2024 --check on changed .rs files"
MERGE_BASE="$(git -C "$REPO_ROOT" -c core.quotepath=false merge-base "$BASE_REF" HEAD)"
if [ -z "$MERGE_BASE" ]; then
  echo "check-adr-ci.sh: git merge-base failed for $BASE_REF" >&2
  exit 2
fi
CHANGED_FILES_RAW="$(git -C "$REPO_ROOT" -c core.quotepath=false diff --name-only --diff-filter=ACMR "$MERGE_BASE")"
CHANGED_RS=()
while IFS= read -r rel_path; do
  case "$rel_path" in
    *.rs)
      if [ -f "$REPO_ROOT/$rel_path" ]; then
        CHANGED_RS+=("$REPO_ROOT/$rel_path")
      fi
      ;;
  esac
done <<EOF
$CHANGED_FILES_RAW
EOF

if [ "${#CHANGED_RS[@]}" -gt 0 ]; then
  RUSTFMT_FAILED=0
  for rs_file in "${CHANGED_RS[@]}"; do
    FMT_OUT="$(rustfmt --edition 2024 --check < "$rs_file")" || RUSTFMT_FAILED=1
    if [ -n "$FMT_OUT" ]; then
      echo "Diff in $rs_file:"
      printf '%s\n' "$FMT_OUT"
      RUSTFMT_FAILED=1
    fi
  done
  if [ "$RUSTFMT_FAILED" -ne 0 ]; then
    exit 1
  fi
else
  echo "[stage 3/10] no changed .rs files"
fi

echo "[stage 4/10] cargo clippy (server-rs workspace)"
cargo clippy --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" --workspace --tests -- -D warnings

echo "[stage 5/10] cargo clippy (desk-protocol)"
cargo clippy --manifest-path "$REPO_ROOT/experiments/desk-gpui/Cargo.toml" -p desk-protocol --tests -- -D warnings

echo "[stage 6/10] Gate G1: Rust release sizes, zero-deps, Rust < Bun/Node bench, and server/MCP budgets"
DEP_TREE="$(cargo tree --manifest-path "$REPO_ROOT/Cargo.toml" -p af-provider-exec --edges normal,build)"
DEP_LINES="$(printf '%s\n' "$DEP_TREE" | wc -l | tr -d ' ')"
if [ "$DEP_LINES" -ne 1 ]; then
  echo "check-adr-ci.sh: crates/af-provider-exec must have 0 external dependencies:" >&2
  printf '%s\n' "$DEP_TREE" >&2
  exit 1
fi

cargo build --locked --manifest-path "$REPO_ROOT/Cargo.toml" -p af-provider-exec --bins --release
cargo build --locked --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-desk-server -p af-leader-mcp -p af-desk-tools -p af-journey-runner --release
if [ -n "${CARGO_TARGET_DIR:-}" ]; then
  ROOT_TARGET_DIR="$CARGO_TARGET_DIR"
  SERVER_TARGET_DIR="$CARGO_TARGET_DIR"
else
  ROOT_TARGET_DIR="$REPO_ROOT/target"
  SERVER_TARGET_DIR="$REPO_ROOT/server-rs/target"
fi
PROVIDER_EXEC_BENCH_BIN="$ROOT_TARGET_DIR/release/af-provider-exec-bench"
DESK_TOOLS_BIN="$SERVER_TARGET_DIR/release/af-desk-tools"

cargo test --locked --manifest-path "$REPO_ROOT/Cargo.toml" -p af-provider-exec

BENCH_ARGS=(--iterations 1000 --strict-vs-js --repo-root "$REPO_ROOT")
GATE_ARGS=(size-speed-gate --repo-root "$REPO_ROOT" --root-target-dir "$ROOT_TARGET_DIR" --server-target-dir "$SERVER_TARGET_DIR")
if [ "$STRICT_MODE" -eq 1 ]; then
  GATE_ARGS+=(--strict)
else
  if ! command -v bun >/dev/null 2>&1; then
    BENCH_ARGS+=(--allow-missing-bun)
    GATE_ARGS+=(--allow-missing-bun)
  fi
  if ! command -v node >/dev/null 2>&1; then
    BENCH_ARGS+=(--allow-missing-node)
    GATE_ARGS+=(--allow-missing-node)
  fi
fi

"$PROVIDER_EXEC_BENCH_BIN" "${BENCH_ARGS[@]}"
"$DESK_TOOLS_BIN" "${GATE_ARGS[@]}"

echo "[stage 7/10] Rust repo guards & Node af boundary/single-core lints"
sh "$REPO_ROOT/tools/lint-diff.sh" --repo-root "$REPO_ROOT" --check-repo-guards --repo-guards-base "$BASE_REF"
STAGE7_SKIPPED=0
STAGE7_SKIP_REASON=""
if ! command -v node >/dev/null 2>&1; then
  if [ "$STRICT_MODE" -eq 1 ]; then
    echo "check-adr-ci.sh: Stage 7 failed (node unavailable under CI=true/--strict)" >&2
    exit 1
  fi
  STAGE7_SKIPPED=1
  STAGE7_SKIP_REASON="node unavailable"
  echo "[stage 7/10] SKIPPED (local only): node unavailable (CI=true/--strict fails closed)"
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
  echo "[stage 7/10] SKIPPED (local only): app/node_modules/vitest not installed (CI=true/--strict fails closed)"
else
  node "$REPO_ROOT/app/scripts/lint-af-boundaries.mjs"
  node "$REPO_ROOT/app/scripts/lint-single-core.mjs"
fi

echo "[stage 8/10] provider_conformance test suite"
cargo test --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-desk-server --test provider_conformance

echo "[stage 9/10] af-arch-lint architecture boundary & meta-policy gate (base=$BASE_REF)"
ARCH_LINT_ARGS=(check --repo-root "$REPO_ROOT" --config "$REPO_ROOT/.agent-flow/arch-rules.toml")
if [ -n "$BASE_REF" ] && git -C "$REPO_ROOT" rev-parse --verify "${BASE_REF}^{commit}" >/dev/null 2>&1; then
  ARCH_LINT_ARGS+=(--base "$BASE_REF")
fi
if [ "$ALLOW_POLICY_UPDATE" -eq 1 ]; then
  ARCH_LINT_ARGS+=(--allow-policy-update)
fi
cargo run --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-arch-lint --bin af-arch-lint -- "${ARCH_LINT_ARGS[@]}"

echo "[stage 10/10] af-desk-tools offline deterministic self-tests & zero-python gate"
ZERO_PY_FILES="$(git -C "$REPO_ROOT" ls-files '*.py')"
if [ -n "$ZERO_PY_FILES" ]; then
  echo "check-adr-ci.sh: Stage 10 failed (tracked Python files found; ADR-0019 requires zero Python):" >&2
  printf '%s\n' "$ZERO_PY_FILES" >&2
  exit 1
fi
cargo test --locked --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-desk-tools
cargo test --locked --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-journey-runner --lib --bins
if ! cargo run --locked --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" \
  -p af-desk-tools --bin af-desk-tools -- gen-ts-contracts \
  --out "$REPO_ROOT/app/apps/web/src/generated/contracts" --check; then
  echo "check-adr-ci.sh: Stage 10 failed (generated TS contracts drifted; run af-desk-tools gen-ts-contracts --out app/apps/web/src/generated/contracts)" >&2
  exit 1
fi
UNTRACKED_CONTRACTS="$(git -C "$REPO_ROOT" ls-files --others --exclude-standard -- app/apps/web/src/generated/contracts)"
if [ -n "$UNTRACKED_CONTRACTS" ]; then
  echo "check-adr-ci.sh: Stage 10 failed (untracked generated contract files detected):" >&2
  printf '%s\n' "$UNTRACKED_CONTRACTS" >&2
  exit 1
fi

if [ "$STAGE7_SKIPPED" -eq 1 ]; then
  echo "PASS (local): 9/10 stages ran; Stage 7 skipped (${STAGE7_SKIP_REASON}; CI=true fails closed)"
else
  echo "check-adr-ci.sh: all 10 stages passed"
fi
