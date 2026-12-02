#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

if [ -n "${CARGO_TARGET_DIR:-}" ]; then
  TARGET_DIR="$CARGO_TARGET_DIR"
else
  TARGET_DIR="$REPO_ROOT/server-rs/target"
fi

BIN="$TARGET_DIR/debug/af-adr-lint"

cargo build --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --bin af-adr-lint

HAS_REPO_ROOT=0
for arg in "$@"; do
  if [ "$arg" = "--repo-root" ]; then
    HAS_REPO_ROOT=1
    break
  fi
done

if [ "$HAS_REPO_ROOT" -eq 1 ]; then
  exec "$BIN" "$@"
fi
exec "$BIN" --repo-root "$REPO_ROOT" "$@"
