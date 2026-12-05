#!/bin/sh
set -u

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
PRODUCT="$ROOT/experiments/desk-gpui"
LOCK="$PRODUCT/Cargo.lock"
TARGET=${CARGO_TARGET_DIR:-"$PRODUCT/target/gallery"}
BIN="$TARGET/debug/desk-gpui"
OUT="$TARGET/gallery-gate"

usage() {
  echo "usage: sh tools/gallery-gate.sh [--only '<pattern>'] [--viewport <W>x<H>] [--theme dark|light]" >&2
  exit 2
}

ONLY='*'
VIEWPORT=""
THEME=""
while [ "$#" -gt 0 ]; do
  [ "$#" -ge 2 ] || usage
  case "$1" in
    --only) ONLY=$2 ;;
    --viewport) VIEWPORT=$2 ;;
    --theme) THEME=$2 ;;
    *) usage ;;
  esac
  shift 2
done

case "$THEME" in
  "" | dark | light) ;;
  *)
    echo "gallery-gate: --theme must be dark or light, got '$THEME'" >&2
    exit 2
    ;;
esac
if [ -n "$VIEWPORT" ] && ! printf '%s\n' "$VIEWPORT" | grep -Eqx '[0-9]+(\.[0-9]+)?x[0-9]+(\.[0-9]+)?'; then
  echo "gallery-gate: --viewport must be <W>x<H>, got '$VIEWPORT'" >&2
  exit 2
fi

set -- --gallery check --only "$ONLY"
if [ -n "$VIEWPORT" ]; then
  set -- "$@" --viewport "$VIEWPORT"
fi
if [ -n "$THEME" ]; then
  set -- "$@" --theme "$THEME"
fi

if [ "$(uname -s)" != "Darwin" ]; then
  echo "gallery-gate: unavailable (needs macOS with a window session)" >&2
  exit 3
fi

mkdir -p "$OUT"
lock_sha() { shasum -a 256 "$LOCK" | cut -d' ' -f1; }
LOCK_BEFORE=$(lock_sha)

BUILD_START=$(date +%s)
if ! cargo build --locked --manifest-path "$PRODUCT/Cargo.toml" -p desk-gpui --features gallery \
  --target-dir "$TARGET" > "$OUT/build.log" 2>&1; then
  tail -n 20 "$OUT/build.log" >&2
  echo "gallery-gate: FAIL gallery build (see $OUT/build.log)" >&2
  exit 1
fi
BUILD_S=$(($(date +%s) - BUILD_START))

"$BIN" --gallery static > "$OUT/static.log" 2>&1
STATIC_RC=$?

RUN_START=$(date +%s)
"$BIN" "$@" > "$OUT/check.log" 2>&1
CHECK_RC=$?
RUN_S=$(($(date +%s) - RUN_START))

LOCK_AFTER=$(lock_sha)
LOCK_RC=0
if [ "$LOCK_BEFORE" != "$LOCK_AFTER" ]; then
  echo "gallery-gate: FAIL product Cargo.lock changed during the gate" >&2
  LOCK_RC=1
fi

cat "$OUT/static.log" "$OUT/check.log" | grep '^FAIL ' | head -n 40 >&2
cat "$OUT/static.log" "$OUT/check.log" | grep '^gallery '
ITEMS=$(sed -n 's/^gallery check: items=\([0-9]*\).*/\1/p' "$OUT/check.log")
echo "gallery-gate: only='$ONLY' items=${ITEMS:-0} build_s=$BUILD_S run_s=$RUN_S static_rc=$STATIC_RC check_rc=$CHECK_RC lock_unchanged=$([ "$LOCK_RC" -eq 0 ] && echo yes || echo no) macOS=$(sw_vers -productVersion)"
echo "logs: $OUT"

if [ "$CHECK_RC" -eq 2 ]; then
  sed -n '1,2p' "$OUT/check.log" >&2
  echo "gallery-gate: FAIL invalid gallery arguments" >&2
  exit 2
fi
if [ "$CHECK_RC" -eq 3 ] || { [ -z "$ITEMS" ] && ! grep -q '^FAIL ' "$OUT/check.log"; }; then
  echo "gallery-gate: unavailable (the check ended without a result line, rc=$CHECK_RC). Not run is not pass." >&2
  exit 3
fi
[ "$STATIC_RC" -eq 0 ] && [ "$CHECK_RC" -eq 0 ] && [ "$LOCK_RC" -eq 0 ] && [ "${ITEMS:-0}" -gt 0 ]
