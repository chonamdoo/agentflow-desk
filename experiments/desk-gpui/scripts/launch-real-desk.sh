#!/usr/bin/env sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT_DIR="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
MANIFEST="$ROOT_DIR/Cargo.toml"
BIN="$ROOT_DIR/target/release/desk-gpui"

if [ -n "${AFDESK_HOME:-}" ]; then
  DESK_HOME="$AFDESK_HOME"
elif [ -n "${CODEDEN_HOME:-}" ]; then
  DESK_HOME="$CODEDEN_HOME"
elif [ -d "$HOME/.agentflow-desk" ] || [ ! -d "$HOME/.codeden" ]; then
  DESK_HOME="$HOME/.agentflow-desk"
else
  DESK_HOME="$HOME/.codeden"
fi

if [ ! -f "$DESK_HOME/server.json" ]; then
  echo "No running Desk server lock found at $DESK_HOME/server.json" >&2
  exit 1
fi

if [ ! -x "$BIN" ]; then
  cargo build --release --manifest-path "$MANIFEST"
fi

exec "$BIN" "$@"
