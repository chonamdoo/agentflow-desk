#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/../.." && pwd)
DEST=${1:-"$REPO_ROOT/target/gallery-spike/gpui-observe"}
PATCH=${GPUI_OBSERVE_PATCH:-"$SCRIPT_DIR/gpui-observe.patch"}
VERSION=0.2.2
LOCK=${GPUI_OBSERVE_LOCK:-"$REPO_ROOT/experiments/desk-gpui/Cargo.lock"}

LOCKED=$(awk '/^name = "gpui"$/ { getline; gsub(/version = |"/, ""); print; exit }' "$LOCK")
if [ "$LOCKED" != "$VERSION" ]; then
  echo "gpui-observe: product lock has gpui $LOCKED, patch targets $VERSION" >&2
  exit 2
fi

CARGO_HOME_DIR=${CARGO_HOME:-"$HOME/.cargo"}
SRC=""
for candidate in "$CARGO_HOME_DIR"/registry/src/*/gpui-$VERSION; do
  if [ -f "$candidate/Cargo.toml" ]; then
    SRC=$candidate
    break
  fi
done
if [ -z "$SRC" ]; then
  cargo fetch --locked --manifest-path "$REPO_ROOT/experiments/desk-gpui/Cargo.toml" >/dev/null
  for candidate in "$CARGO_HOME_DIR"/registry/src/*/gpui-$VERSION; do
    if [ -f "$candidate/Cargo.toml" ]; then
      SRC=$candidate
      break
    fi
  done
fi
if [ -z "$SRC" ]; then
  echo "gpui-observe: gpui-$VERSION source not found under $CARGO_HOME_DIR/registry/src" >&2
  exit 2
fi

SRC_ID=$(cd "$SRC" && find . -type f ! -name '.cargo-ok' | LC_ALL=C sort | xargs shasum -a 256 | shasum -a 256 | cut -d' ' -f1)
STAMP="$(shasum -a 256 "$PATCH" | cut -d' ' -f1) $SRC_ID"
if [ -f "$DEST/.observe-stamp" ] && [ "$(cat "$DEST/.observe-stamp")" = "$STAMP" ]; then
  echo "$DEST"
  exit 0
fi

rm -rf "$DEST"
mkdir -p "$(dirname -- "$DEST")"
cp -R "$SRC" "$DEST"
chmod -R u+w "$DEST"
patch -s -p2 -d "$DEST" < "$PATCH"
printf '%s\n' "$STAMP" > "$DEST/.observe-stamp"
echo "$DEST"
