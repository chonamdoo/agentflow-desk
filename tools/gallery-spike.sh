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
front_pid() { lsappinfo info -only pid "$(lsappinfo front)" 2>/dev/null | sed -n 's/.*pid = \([0-9][0-9]*\).*/\1/p' | head -n1; }

RESULTS="$RUN/results.txt"
: > "$RESULTS"
record() { printf '%s|%s|%s\n' "$1" "$2" "$3" >> "$RESULTS"; }

LOCK_BEFORE=$(lock_sha)

PATCHED=$(sh "$ROOT/tools/gallery/apply-gpui-observe.sh" "$T/gpui-observe" 2> "$RUN/apply.err")
APPLY_RC=$?
SEED_STAMP="$T/spike-lock-seed.sha"
if [ ! -f "$SPIKE/Cargo.lock" ] || [ "$(cat "$SEED_STAMP" 2>/dev/null)" != "$LOCK_BEFORE" ]; then
  cp "$LOCK" "$SPIKE/Cargo.lock"
  printf '%s\n' "$LOCK_BEFORE" > "$SEED_STAMP"
fi
BUILD_RC=1
if [ "$APPLY_RC" -eq 0 ]; then
  cargo build --manifest-path "$SPIKE/Cargo.toml" --target-dir "$T/spike-target" \
    --config "patch.crates-io.gpui.path=\"$PATCHED\"" > "$RUN/spike-build.log" 2>&1
  BUILD_RC=$?
fi
PATCH_LINES=$(( $(grep -c '^+' "$ROOT/tools/gallery/gpui-observe.patch") - $(grep -c '^+++ ' "$ROOT/tools/gallery/gpui-observe.patch") ))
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
  if [ "$T1" -eq 0 ] && [ "${ENTRIES:-0}" -ge 10 ] && [ "${MIN_NODES:-0}" -ge 20 ] && [ "${TEXTS:-0}" -ge 1 ]; then
    record D1 PASS "hidden window (show:false) prepaint_as_root tree: entries=$ENTRIES min_nodes=$MIN_NODES min_text_nodes=$TEXTS"
  else
    record D1 FAIL "tree run rc=$T1 entries=${ENTRIES:-0} min_nodes=${MIN_NODES:-0} min_text_nodes=${TEXTS:-0} (see $RUN/tree-1.log)"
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

  "$BIN" --pixels "$RUN/pix-1" > "$RUN/pix-1.log" 2>&1
  P1=$?
  GALLERY_SPIKE_HOLD_MS=3000 "$BIN" --pixels "$RUN/pix-2" > "$RUN/pix-2.log" 2>&1 &
  SPID=$!
  : > "$RUN/front-pids.txt"
  : > "$RUN/windows.txt"
  HELD=no
  SWIFT_RC=missing
  while kill -0 "$SPID" 2> /dev/null; do
    FP=$(front_pid)
    echo "${FP:-none}" >> "$RUN/front-pids.txt"
    if [ "$HELD" = no ] && grep -q '^hold pid=' "$RUN/pix-2.log" 2> /dev/null; then
      HELD=yes
      if command -v swift > /dev/null 2>&1; then
        swift "$ROOT/tools/gallery/window-id.swift" "$SPID" > "$RUN/windows.txt" 2>&1
        SWIFT_RC=$?
      fi
    fi
    sleep 0.1
  done
  wait "$SPID"
  P2=$?
  SAMPLES=$(wc -l < "$RUN/front-pids.txt" | tr -d ' ')
  NONE=$(grep -c '^none$' "$RUN/front-pids.txt")
  STOLEN=$(grep -c "^$SPID\$" "$RUN/front-pids.txt")
  WIN_ALL=$(grep -c '^window ' "$RUN/windows.txt")
  WIN_ON=$(grep -c 'onscreen=true' "$RUN/windows.txt")

  if [ "$P1" -eq 0 ] && [ "$P2" -eq 0 ]; then
    set -- $(awk 'NR == FNR { if ($1 in a) dup++; a[$1] = $4; n1++; next }
      { n2++; if ($1 in b) dup++; b[$1] = 1; if (!($1 in a)) miss++; else if (a[$1] == $4) same++ }
      END { print n1 + 0, n2 + 0, same + 0, miss + 0, dup + 0 }' "$RUN/pix-1/manifest.txt" "$RUN/pix-2/manifest.txt")
    N1=$1 N2=$2 SAMEPX=$3 MISS=$4 DUP=$5
    INSIDE=$(cat "$RUN/pix-1/manifest.txt" "$RUN/pix-2/manifest.txt" | awk '{
      split($1, k, "@"); split(k[2], wh, "/"); split(wh[1], d, "x");
      m = $6; sub("mouse=", "", m); split(m, xy, ",");
      if (m == "" || (xy[1] >= 0 && xy[1] <= d[1] && xy[2] >= 0 && xy[2] <= d[2])) n++ } END { print n + 0 }')
    UNIQUE=$(awk '{ print $4 }' "$RUN/pix-1/manifest.txt" | sort -u | wc -l | tr -d ' ')
    MINPAINT=$(sed -n 's/.*painted=\([0-9]*\).*/\1/p' "$RUN/pix-1/manifest.txt" | sort -n | head -n1)
    SIZE1=$(awk 'NR == 1 { print $2 " " $3 }' "$RUN/pix-1/manifest.txt")
    if [ "$N1" -ge 40 ] && [ "$N1" -eq "$N2" ] && [ "$MISS" -eq 0 ] && [ "$DUP" -eq 0 ] \
      && [ $((SAMEPX * 100)) -ge $((N1 * 99)) ] && [ "$UNIQUE" -gt 1 ] && [ "${MINPAINT:-0}" -gt 0 ] && [ "$INSIDE" -eq 0 ]; then
      record P1 PASS "P-b Metal readback: identical frames $SAMEPX/$N1 across two processes (same key set, no duplicates); distinct hashes=$UNIQUE; min painted px=$MINPAINT; cursor inside window in 0/$((N1 + N2)) captures; first=$SIZE1"
    else
      record P1 FAIL "identical=$SAMEPX lines=$N1/$N2 missing=$MISS dup=$DUP distinct=$UNIQUE min_painted=${MINPAINT:-0} cursor_inside=$INSIDE"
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

  if [ "$SWIFT_RC" = missing ] && [ "$HELD" = yes ]; then
    record P3 UNVERIFIED "swift not found; front-app pid samples=$SAMPLES spike_frontmost=$STOLEN none=$NONE"
  elif [ "$P2" -eq 0 ] && [ "$HELD" = yes ] && [ "$SWIFT_RC" = 0 ] && [ "$WIN_ALL" -ge 1 ] && [ "$WIN_ON" -eq 0 ] \
    && [ "$SAMPLES" -ge 10 ] && [ "$NONE" -eq 0 ] && [ "$STOLEN" -eq 0 ]; then
    record P3 PASS "while holding a hidden capture window: spike entries in CGWindowList=$WIN_ALL onscreen=$WIN_ON; front-app pid sampled $SAMPLES times over the whole run, spike pid frontmost 0 times"
  else
    record P3 FAIL "rc=$P2 held=$HELD swift_rc=$SWIFT_RC windows=$WIN_ALL onscreen=$WIN_ON samples=$SAMPLES none=$NONE spike_frontmost=$STOLEN"
  fi
fi

record P4 UNVERIFIED "CI candidate runner (GitHub macOS / self-hosted) not run from this machine"

cargo build --locked --manifest-path "$PRODUCT/Cargo.toml" \
  --config "patch.crates-io.gpui.path=\"${PATCHED:-$T/gpui-observe}\"" --target-dir "$T/patched-product-target" \
  > "$RUN/direct-locked.log" 2>&1
DIRECT_RC=$?
cargo build --locked --manifest-path "$PRODUCT/Cargo.toml" --target-dir "$T/product-target" \
  > "$RUN/product-build.log" 2>&1
PROD_RC=$?
LOCK_AFTER=$(lock_sha)
if grep -q 'cannot update the lock file' "$RUN/direct-locked.log"; then
  REFUSED=yes
else
  REFUSED=no
fi
if [ "$BUILD_RC" -eq 0 ] && [ "$PROD_RC" -eq 0 ] && [ "$LOCK_BEFORE" = "$LOCK_AFTER" ] && [ "$DIRECT_RC" -ne 0 ] && [ "$REFUSED" = yes ]; then
  record D4 PASS "separate manifest + --config patch + --target-dir: product Cargo.lock sha256 ${LOCK_BEFORE%"${LOCK_BEFORE#????????????????}"} unchanged, product cargo build --locked rc=0; same patch on the product manifest with --locked rc=$DIRECT_RC (cannot update the lock file), lock unchanged"
else
  record D4 FAIL "spike_build_rc=$BUILD_RC product_locked_rc=$PROD_RC direct_rc=$DIRECT_RC direct_refused=$REFUSED lock_before=$LOCK_BEFORE lock_after=$LOCK_AFTER"
fi

echo "gallery-spike S0 (gpui 0.2.2 + observe patch: $PATCH_FILES files, $PATCH_LINES added lines incl. blank; macOS $(sw_vers -productVersion))"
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
