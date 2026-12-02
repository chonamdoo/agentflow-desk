#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"

BASE_REF="main"
ALLOW_LEGACY_TS=0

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
    -h|--help)
      echo "Usage: bash tools/check-adr-ci.sh [--base <git-ref>] [--allow-legacy-ts]"
      exit 0
      ;;
    *)
      echo "check-adr-ci.sh: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

echo "[stage 1/8] af-adr-lint Rust self-test suite"
cargo test --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint

echo "[stage 2/8] ADR diff + manifest lint (base=$BASE_REF)"
LINT_ARGS=(--base "$BASE_REF" --check-manifests)
if [ "$ALLOW_LEGACY_TS" -eq 1 ]; then
  LINT_ARGS+=(--allow-legacy-ts)
fi
sh "$REPO_ROOT/tools/lint-diff.sh" "${LINT_ARGS[@]}"

echo "[stage 3/8] rustfmt --edition 2024 --check on changed .rs files"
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
  rustfmt --edition 2024 --check "${CHANGED_RS[@]}"
else
  echo "[stage 3/8] no changed .rs files"
fi

echo "[stage 4/8] cargo clippy (server-rs workspace)"
cargo clippy --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" --workspace --tests -- -D warnings

echo "[stage 5/8] cargo clippy (desk-protocol)"
cargo clippy --manifest-path "$REPO_ROOT/experiments/desk-gpui/Cargo.toml" -p desk-protocol --tests -- -D warnings

echo "[stage 6/8] af-provider-exec zero-deps, < 512 KiB release binary, and tests"
DEP_TREE="$(cargo tree --manifest-path "$REPO_ROOT/Cargo.toml" -p af-provider-exec --edges normal,build)"
DEP_LINES="$(printf '%s\n' "$DEP_TREE" | wc -l | tr -d ' ')"
if [ "$DEP_LINES" -ne 1 ]; then
  echo "check-adr-ci.sh: crates/af-provider-exec must have 0 external dependencies:" >&2
  printf '%s\n' "$DEP_TREE" >&2
  exit 1
fi

cargo build --manifest-path "$REPO_ROOT/Cargo.toml" -p af-provider-exec --release
if [ -n "${CARGO_TARGET_DIR:-}" ]; then
  ROOT_TARGET_DIR="$CARGO_TARGET_DIR"
else
  ROOT_TARGET_DIR="$REPO_ROOT/target"
fi
PROVIDER_EXEC_BIN="$ROOT_TARGET_DIR/release/af-provider-exec"
if [ ! -f "$PROVIDER_EXEC_BIN" ]; then
  echo "check-adr-ci.sh: missing release binary $PROVIDER_EXEC_BIN" >&2
  exit 1
fi
BIN_SIZE="$(wc -c < "$PROVIDER_EXEC_BIN" | tr -d ' ')"
echo "[stage 6/8] af-provider-exec release binary size: ${BIN_SIZE} bytes (limit: 524288 bytes)"
if [ "$BIN_SIZE" -ge 524288 ]; then
  echo "check-adr-ci.sh: af-provider-exec binary size ${BIN_SIZE} bytes >= 524288 bytes (512 KiB)" >&2
  exit 1
fi

if [ -z "${AF_PROVIDERS_DIST:-}" ] && [ ! -f "$REPO_ROOT/app/packages/providers/dist/index.js" ]; then
  COMMON_GIT_DIR="$(git -C "$REPO_ROOT" rev-parse --git-common-dir 2>/dev/null || true)"
  if [ -n "$COMMON_GIT_DIR" ]; then
    COMMON_ROOT="$(cd "$REPO_ROOT" && cd "$COMMON_GIT_DIR/.." && pwd)"
    if [ -f "$COMMON_ROOT/app/packages/providers/dist/index.js" ]; then
      export AF_PROVIDERS_DIST="$COMMON_ROOT/app/packages/providers/dist/index.js"
    fi
  fi
fi

if [ -z "${AF_PROVIDERS_DIST:-}" ] && [ ! -f "$REPO_ROOT/app/packages/providers/dist/index.js" ] && [ "${CI:-}" = "true" ]; then
  if command -v pnpm >/dev/null 2>&1; then
    pnpm --dir "$REPO_ROOT/app" install --frozen-lockfile
    pnpm --dir "$REPO_ROOT/app" --filter @codeden/providers build
  elif command -v corepack >/dev/null 2>&1; then
    corepack enable
    pnpm --dir "$REPO_ROOT/app" install --frozen-lockfile
    pnpm --dir "$REPO_ROOT/app" --filter @codeden/providers build
  fi
fi

cargo test --manifest-path "$REPO_ROOT/Cargo.toml" -p af-provider-exec

echo "[stage 7/8] Node af boundary & single-core lints"
if command -v node >/dev/null 2>&1; then
  if [ -d "$REPO_ROOT/app/node_modules/vitest" ]; then
    node "$REPO_ROOT/app/scripts/lint-af-boundaries.mjs"
    node "$REPO_ROOT/app/scripts/lint-single-core.mjs"
  else
    echo "[stage 7/8] skipping node boundary lints (app/node_modules/vitest not installed)"
  fi
else
  echo "[stage 7/8] skipping node boundary lints (node unavailable)"
fi

echo "[stage 8/8] provider_conformance test suite"
cargo test --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-desk-server --test provider_conformance

echo "check-adr-ci.sh: all 8 stages passed"
