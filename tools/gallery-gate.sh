#!/bin/sh
set -u

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
PRODUCT="$ROOT/experiments/desk-gpui"
LOCK="$PRODUCT/Cargo.lock"
TARGET=${CARGO_TARGET_DIR:-"$PRODUCT/target/gallery"}
COPY="$TARGET/gallery-copy"
PATCHED_DIR="$TARGET/gpui-observe"
BUILD_DIR="$TARGET/observe-target"
BIN="$BUILD_DIR/debug/desk-gpui"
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
if ! PATCHED=$(sh "$ROOT/tools/gallery/apply-gpui-observe.sh" "$PATCHED_DIR" 2> "$OUT/apply.log"); then
  cat "$OUT/apply.log" >&2
  echo "gallery-gate: FAIL the gpui observe patch did not apply (see $OUT/apply.log)" >&2
  exit 1
fi
mkdir -p "$COPY"
if ! rsync -a --delete --exclude 'target/' "$PRODUCT/" "$COPY/" > "$OUT/copy.log" 2>&1; then
  cat "$OUT/copy.log" >&2
  echo "gallery-gate: FAIL could not copy $PRODUCT to $COPY" >&2
  exit 1
fi
if ! cargo build --manifest-path "$COPY/Cargo.toml" -p desk-gpui --features gallery-observe \
  --config "patch.crates-io.gpui.path=\"$PATCHED\"" --target-dir "$BUILD_DIR" > "$OUT/build.log" 2>&1; then
  tail -n 20 "$OUT/build.log" >&2
  echo "gallery-gate: FAIL gallery build (see $OUT/build.log)" >&2
  exit 1
fi
BUILD_S=$(($(date +%s) - BUILD_START))

diff "$LOCK" "$COPY/Cargo.lock" > "$OUT/copy-lock.diff"
COPY_LOCK_RC=0
LOCK_HUNK=$(sed -n 's/^\([0-9][0-9]*\),\([0-9][0-9]*\)d[0-9][0-9]*$/\1 \2/p' "$OUT/copy-lock.diff")
LOCK_FIRST=${LOCK_HUNK%% *}
if [ "$(grep -c '^[0-9]' "$OUT/copy-lock.diff")" -ne 1 ] || [ "$(grep -c '^[<>]' "$OUT/copy-lock.diff")" -ne 2 ] \
  || [ "$(grep -c '^< source = "registry+' "$OUT/copy-lock.diff")" -ne 1 ] \
  || [ "$(grep -c '^< checksum = ' "$OUT/copy-lock.diff")" -ne 1 ] || [ -z "$LOCK_HUNK" ] \
  || [ "$(awk -v first="${LOCK_FIRST:-0}" '/^name = / { name = $0; version = "" } /^version = / { version = $0 } NR == first { print name "|" version; exit }' "$LOCK")" != 'name = "gpui"|version = "0.2.2"' ]; then
  echo "gallery-gate: FAIL the patched copy's Cargo.lock differs beyond the gpui 0.2.2 source and checksum lines (see $OUT/copy-lock.diff)" >&2
  COPY_LOCK_RC=1
fi

"$BIN" --gallery static > "$OUT/static.log" 2>&1
STATIC_RC=$?

"$BIN" --gallery selftest > "$OUT/selftest.log" 2>&1
SELFTEST_RC=$?

rm -f "$OUT/tree-1.json" "$OUT/tree-2.json" "$OUT/check.log" "$OUT/check-2.log"
RUN_START=$(date +%s)
"$BIN" "$@" --json "$OUT/tree-1.json" > "$OUT/check.log" 2>&1
CHECK_RC=$?
RUN_S=$(($(date +%s) - RUN_START))
"$BIN" "$@" --json "$OUT/tree-2.json" > "$OUT/check-2.log" 2>&1
CHECK2_RC=$?

LOCK_AFTER=$(lock_sha)
LOCK_RC=0
if [ "$LOCK_BEFORE" != "$LOCK_AFTER" ]; then
  echo "gallery-gate: FAIL product Cargo.lock changed during the gate" >&2
  LOCK_RC=1
fi

tree_sha() { [ -s "$1" ] && shasum -a 256 "$1" | cut -d' ' -f1 || echo none; }
SHA1=$(tree_sha "$OUT/tree-1.json")
SHA2=$(tree_sha "$OUT/tree-2.json")
SAME_RC=0
if [ "$SHA1" = none ] || [ "$SHA1" != "$SHA2" ]; then
  echo "gallery-gate: FAIL tree-nondeterministic two runs of the same commit wrote different tree JSON ($SHA1 vs $SHA2)" >&2
  SAME_RC=1
fi

cat "$OUT/static.log" "$OUT/selftest.log" "$OUT/check.log" "$OUT/check-2.log" | grep '^FAIL ' | head -n 40 >&2
cat "$OUT/static.log" "$OUT/selftest.log" "$OUT/check.log" | grep '^gallery '
ITEMS=$(sed -n 's/^gallery check: items=\([0-9]*\).*/\1/p' "$OUT/check.log")
ITEMS2=$(sed -n 's/^gallery check: items=\([0-9]*\).*/\1/p' "$OUT/check-2.log")
echo "gallery-gate: tree sha256 run1=$SHA1 run2=$SHA2 bytes=$(wc -c < "$OUT/tree-1.json" 2> /dev/null | tr -d ' ')"
echo "gallery-gate: only='$ONLY' items=${ITEMS:-0} build_s=$BUILD_S run_s=$RUN_S static_rc=$STATIC_RC selftest_rc=$SELFTEST_RC check_rc=$CHECK_RC/$CHECK2_RC lock_unchanged=$([ "$LOCK_RC" -eq 0 ] && echo yes || echo no) copy_lock_gpui_only=$([ "$COPY_LOCK_RC" -eq 0 ] && echo yes || echo no) macOS=$(sw_vers -productVersion)"
echo "logs: $OUT"

if [ "$CHECK_RC" -eq 2 ]; then
  sed -n '1,2p' "$OUT/check.log" >&2
  echo "gallery-gate: FAIL invalid gallery arguments" >&2
  exit 2
fi
if [ "$CHECK_RC" -eq 3 ] || [ "$CHECK2_RC" -eq 3 ] || [ "$SELFTEST_RC" -eq 3 ] \
  || { [ -z "$ITEMS" ] && ! grep -q '^FAIL ' "$OUT/check.log"; } \
  || { [ -z "$ITEMS2" ] && ! grep -q '^FAIL ' "$OUT/check-2.log"; } \
  || ! grep -q '^gallery selftest: ' "$OUT/selftest.log"; then
  echo "gallery-gate: unavailable (a gallery run ended without a result line, check_rc=$CHECK_RC/$CHECK2_RC selftest_rc=$SELFTEST_RC). Not run is not pass." >&2
  exit 3
fi
[ "$STATIC_RC" -eq 0 ] && [ "$SELFTEST_RC" -eq 0 ] && [ "$CHECK_RC" -eq 0 ] && [ "$CHECK2_RC" -eq 0 ] \
  && [ "$LOCK_RC" -eq 0 ] && [ "$COPY_LOCK_RC" -eq 0 ] && [ "$SAME_RC" -eq 0 ] && [ "${ITEMS:-0}" -gt 0 ] \
  && [ "${ITEMS2:-0}" = "${ITEMS:-0}" ]
