#!/bin/sh
set -u

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
T="$ROOT/target/gallery-spike"
RUN="$T/run"
PRODUCT="$ROOT/experiments/desk-gpui"
LOCK="$PRODUCT/Cargo.lock"
SPIKE="$ROOT/tools/gallery/spike"
BIN="$T/spike-target/debug/gallery-spike"

rm -rf "$RUN"
mkdir -p "$RUN"

if [ "$(uname -s)" != "Darwin" ]; then
  echo "gallery-spike: unavailable (needs macOS with a window session)" >&2
  exit 3
fi

lock_sha() { shasum -a 256 "$LOCK" | cut -d' ' -f1; }
front_name() { lsappinfo info -only name "$(lsappinfo front)" 2>/dev/null | sed -n 's/^"\(.*\)" ASN.*/\1/p' | head -n1; }

RESULTS="$RUN/results.txt"
: > "$RESULTS"
record() { printf '%s|%s|%s\n' "$1" "$2" "$3" >> "$RESULTS"; }

LOCK_BEFORE=$(lock_sha)

PATCHED=$(sh "$ROOT/tools/gallery/apply-gpui-observe.sh" "$T/gpui-observe" 2> "$RUN/apply.err")
APPLY_RC=$?
if [ ! -f "$SPIKE/Cargo.lock" ]; then
  cp "$LOCK" "$SPIKE/Cargo.lock"
fi
BUILD_RC=1
if [ "$APPLY_RC" -eq 0 ]; then
  cargo build --manifest-path "$SPIKE/Cargo.toml" --target-dir "$T/spike-target" \
    --config "patch.crates-io.gpui.path=\"$PATCHED\"" > "$RUN/spike-build.log" 2>&1
  BUILD_RC=$?
fi
PATCH_LINES=$(grep -c '^+[^+]' "$ROOT/tools/gallery/gpui-observe.patch")
PATCH_FILES=$(grep -c '^diff --git' "$ROOT/tools/gallery/gpui-observe.patch")

if [ "$BUILD_RC" -ne 0 ]; then
  for c in D1 D2 D3 P1 P2 P3; do
    record "$c" FAIL "patched spike build failed (apply rc=$APPLY_RC, build rc=$BUILD_RC, see $RUN/spike-build.log)"
  done
else
  "$BIN" "$RUN/tree-1.json" > "$RUN/tree-1.log" 2>&1
  T1=$?
  "$BIN" "$RUN/tree-2.json" > "$RUN/tree-2.log" 2>&1
  T2=$?
  ENTRIES=$(grep -c '^tree ' "$RUN/tree-1.log")
  MIN_NODES=$(sed -n 's/^tree .* nodes=\([0-9]*\) .*/\1/p' "$RUN/tree-1.log" | sort -n | head -n1)
  TEXTS=$(sed -n 's/^tree .* text=\([0-9]*\) .*/\1/p' "$RUN/tree-1.log" | sort -n | head -n1)
  if [ "$T1" -eq 0 ] && [ "${ENTRIES:-0}" -ge 10 ] && [ "${MIN_NODES:-0}" -ge 20 ]; then
    record D1 PASS "hidden window (show:false) prepaint_as_root tree: entries=$ENTRIES min_nodes=$MIN_NODES min_text_nodes=$TEXTS"
  else
    record D1 FAIL "tree run rc=$T1 entries=${ENTRIES:-0} min_nodes=${MIN_NODES:-0} (see $RUN/tree-1.log)"
  fi

  CMP_LINE=$(grep '^probe-compare:' "$RUN/tree-1.log")
  COORDS=$(echo "$CMP_LINE" | sed -n 's/.*coords=\([0-9]*\).*/\1/p')
  MAXD=$(echo "$CMP_LINE" | sed -n 's/.*max_abs_diff=\([0-9.]*\).*/\1/p')
  MISM=$(echo "$CMP_LINE" | sed -n 's/.*mismatches=\([0-9]*\).*/\1/p')
  cargo test --locked --manifest-path "$PRODUCT/Cargo.toml" --target-dir "$T/product-target" \
    --test project_header_layout > "$RUN/product-test.log" 2>&1
  PT=$?
  grep '^project_header_layout .*delete_btn=' "$RUN/product-test.log" > "$RUN/product-delete.txt"
  grep '^project_header_layout .*delete_btn=' "$RUN/tree-1.log" > "$RUN/spike-delete.txt"
  PROD_N=$(wc -l < "$RUN/product-delete.txt" | tr -d ' ')
  if [ "$PT" -eq 0 ] && [ "$PROD_N" -eq 10 ] && cmp -s "$RUN/product-delete.txt" "$RUN/spike-delete.txt"; then
    SAME=yes
  else
    SAME=no
  fi
  if [ "${MISM:-1}" = "0" ] && [ "${COORDS:-0}" -ge 10 ] && [ "$SAME" = yes ] \
    && awk -v d="${MAXD:-1}" 'BEGIN { exit !(d <= 0.01) }'; then
    record D2 PASS "probe vs tree coords=$COORDS max_abs_diff=$MAXD; unpatched tests/project_header_layout delete_btn lines (10 combos x x,y,w,h,r) identical to tree"
  else
    record D2 FAIL "coords=${COORDS:-0} max_abs_diff=${MAXD:-?} mismatches=${MISM:-?} product_test_rc=$PT delete_lines_identical=$SAME"
  fi

  if [ "$T1" -eq 0 ] && [ "$T2" -eq 0 ] && cmp -s "$RUN/tree-1.json" "$RUN/tree-2.json"; then
    record D3 PASS "two runs byte-identical: sha256=$(shasum -a 256 "$RUN/tree-1.json" | cut -c1-16) bytes=$(wc -c < "$RUN/tree-1.json" | tr -d ' ')"
  else
    record D3 FAIL "tree JSON differs between runs (rc=$T1/$T2)"
  fi

  FRONT_BEFORE=$(front_name)
  "$BIN" --pixels "$RUN/pix-1" > "$RUN/pix-1.log" 2>&1
  P1=$?
  GALLERY_SPIKE_HOLD_MS=3000 "$BIN" --pixels "$RUN/pix-2" > "$RUN/pix-2.log" 2>&1 &
  SPID=$!
  i=0
  while [ $i -lt 100 ] && ! grep -q '^hold pid=' "$RUN/pix-2.log" 2>/dev/null; do
    sleep 0.1
    i=$((i + 1))
  done
  FRONT_DURING=$(front_name)
  WIN_ALL=-1
  WIN_ON=-1
  if command -v swift > /dev/null 2>&1; then
    swift "$ROOT/tools/gallery/window-id.swift" "$SPID" > "$RUN/windows.txt" 2>&1
    WIN_ALL=$(grep -c '^window ' "$RUN/windows.txt")
    WIN_ON=$(grep -c 'onscreen=true' "$RUN/windows.txt")
    WID=$(awk -F'[ =]' '/^window/ { print $3; exit }' "$RUN/windows.txt")
    if [ -n "${GALLERY_SPIKE_TRY_SCREENCAPTURE:-}" ] && [ -n "$WID" ]; then
      screencapture -x -o -l "$WID" "$RUN/screencapture.png" > "$RUN/screencapture.log" 2>&1
      echo "rc=$?" >> "$RUN/screencapture.log"
    fi
  fi
  wait "$SPID"
  P2=$?
  FRONT_AFTER=$(front_name)

  if [ "$P1" -eq 0 ] && [ "$P2" -eq 0 ]; then
    TOTAL=$(wc -l < "$RUN/pix-1/manifest.txt" | tr -d ' ')
    SAMEPX=$(awk 'NR == FNR { a[$1] = $4; next } a[$1] == $4 { n++ } END { print n + 0 }' "$RUN/pix-1/manifest.txt" "$RUN/pix-2/manifest.txt")
    UNIQUE=$(awk '{ print $4 }' "$RUN/pix-1/manifest.txt" | sort -u | wc -l | tr -d ' ')
    MINPAINT=$(sed -n 's/.*painted=\([0-9]*\).*/\1/p' "$RUN/pix-1/manifest.txt" | sort -n | head -n1)
    SIZE1=$(awk 'NR == 1 { print $2 " " $3 }' "$RUN/pix-1/manifest.txt")
    if [ "$TOTAL" -ge 40 ] && [ $((SAMEPX * 100)) -ge $((TOTAL * 99)) ] && [ "$UNIQUE" -gt 1 ] && [ "${MINPAINT:-0}" -gt 0 ]; then
      record P1 PASS "P-b Metal readback: identical frames $SAMEPX/$TOTAL across two processes; distinct hashes=$UNIQUE; min painted px=$MINPAINT; first=$SIZE1"
    else
      record P1 FAIL "identical=$SAMEPX/$TOTAL distinct=$UNIQUE min_painted=${MINPAINT:-0}"
    fi
    MS=$(sed -n 's/^pixels: captures=\([0-9]*\) elapsed_ms=\([0-9]*\).*/\2/p' "$RUN/pix-1.log")
    N=$(sed -n 's/^pixels: captures=\([0-9]*\).*/\1/p' "$RUN/pix-1.log")
    if [ "${N:-0}" -ge 40 ] && [ "${MS:-999999}" -le 30000 ]; then
      record P2 PASS "$N captures (10 states x 2 themes x 900x640,1440x900 @2x) in ${MS}ms, debug build"
    else
      record P2 FAIL "captures=${N:-0} elapsed_ms=${MS:-?}"
    fi
  else
    record P1 FAIL "pixel runs rc=$P1/$P2 (see $RUN/pix-1.log)"
    record P2 FAIL "pixel runs rc=$P1/$P2"
  fi

  STOLE=no
  for f in "$FRONT_BEFORE" "$FRONT_DURING" "$FRONT_AFTER"; do
    case "$f" in gallery-spike*) STOLE=yes ;; esac
  done
  if [ "$WIN_ON" -lt 0 ]; then
    record P3 UNVERIFIED "swift not found; front app before/during/after: '$FRONT_BEFORE'/'$FRONT_DURING'/'$FRONT_AFTER'"
  elif [ "$WIN_ON" -eq 0 ] && [ "$STOLE" = no ] && [ "$P2" -eq 0 ]; then
    record P3 PASS "during capture: spike windows in CGWindowList=$WIN_ALL onscreen=$WIN_ON; front app before/during/after: '$FRONT_BEFORE'/'$FRONT_DURING'/'$FRONT_AFTER'"
  else
    record P3 FAIL "onscreen windows=$WIN_ON front app before/during/after: '$FRONT_BEFORE'/'$FRONT_DURING'/'$FRONT_AFTER'"
  fi
fi

record P4 UNVERIFIED "CI candidate runner (GitHub macOS / self-hosted) not run from this machine"

cargo build --locked --manifest-path "$PRODUCT/Cargo.toml" \
  --config "patch.crates-io.gpui.path=\"$T/gpui-observe\"" --target-dir "$T/patched-product-target" \
  > "$RUN/direct-locked.log" 2>&1
DIRECT_RC=$?
cargo build --locked --manifest-path "$PRODUCT/Cargo.toml" --target-dir "$T/product-target" \
  > "$RUN/product-build.log" 2>&1
PROD_RC=$?
LOCK_AFTER=$(lock_sha)
if [ "$BUILD_RC" -eq 0 ] && [ "$PROD_RC" -eq 0 ] && [ "$LOCK_BEFORE" = "$LOCK_AFTER" ]; then
  record D4 PASS "separate manifest + --config patch + --target-dir: product Cargo.lock sha256 ${LOCK_BEFORE%"${LOCK_BEFORE#????????????????}"} unchanged, product cargo build --locked rc=0; patch on product manifest itself with --locked rc=$DIRECT_RC (refused, lock untouched)"
else
  record D4 FAIL "spike_build_rc=$BUILD_RC product_locked_rc=$PROD_RC lock_before=$LOCK_BEFORE lock_after=$LOCK_AFTER"
fi

echo "gallery-spike S0 (gpui 0.2.2 + observe patch: $PATCH_FILES files, +$PATCH_LINES lines; macOS $(sw_vers -productVersion))"
FAILS=0
for c in D1 D2 D3 D4 P1 P2 P3 P4; do
  line=$(grep "^$c|" "$RESULTS" | head -n1)
  status=$(echo "$line" | cut -d'|' -f2)
  evidence=$(echo "$line" | cut -d'|' -f3-)
  printf '%-3s %-10s %s\n' "$c" "$status" "$evidence"
  [ "$status" = FAIL ] && FAILS=$((FAILS + 1))
done
echo "artifacts: $RUN"
echo "UNVERIFIED is not PASS."
[ "$FAILS" -eq 0 ]
