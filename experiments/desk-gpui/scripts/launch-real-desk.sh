#!/usr/bin/env sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT_DIR="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$ROOT_DIR/../.." && pwd)"
MANIFEST="$ROOT_DIR/Cargo.toml"
SERVER_MANIFEST="$REPO_ROOT/server-rs/Cargo.toml"
BIN="$ROOT_DIR/target/release/desk-gpui"
SERVER_RELEASE_BIN="$REPO_ROOT/server-rs/target/release/af-desk-server"
SERVER_DEBUG_BIN="$REPO_ROOT/server-rs/target/debug/af-desk-server"

if [ ! -x "$BIN" ]; then
  cargo build --release --manifest-path "$MANIFEST"
fi

if [ -z "${AFDESK_SERVER_BIN:-}" ] && [ -z "${AFDESK_RUST_SERVER_BIN:-}" ] && [ ! -x "$SERVER_RELEASE_BIN" ] && [ ! -x "$SERVER_DEBUG_BIN" ]; then
  cargo build --release --manifest-path "$SERVER_MANIFEST" --offline --locked
fi

exec "$BIN" "$@"
