#!/bin/sh
set -u

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
PRODUCT="$ROOT/experiments/desk-gpui"
LOCK="$PRODUCT/Cargo.lock"
TARGET=${CARGO_TARGET_DIR:-"$PRODUCT/target/gallery"}
CACHE_ROOT=""
if [ -n "${GALLERY_CACHE_DIR:-}" ]; then
  CACHE_ROOT="$GALLERY_CACHE_DIR"
elif [ -n "${CARGO_TARGET_DIR:-}" ]; then
  CACHE_ROOT="$CARGO_TARGET_DIR/gallery-cache"
elif [ -n "${XDG_CACHE_HOME:-}" ]; then
  case "$XDG_CACHE_HOME" in
    /*) CACHE_ROOT="$XDG_CACHE_HOME/agentflow-gallery" ;;
  esac
fi
if [ -z "$CACHE_ROOT" ]; then
  if [ -n "${HOME:-}" ]; then
    CACHE_ROOT="$HOME/.cache/agentflow-gallery"
  else
    CACHE_ROOT="$PRODUCT/target/gallery-cache"
  fi
fi
COPY_ROOT="$TARGET/gallery-copy"
COPY="$COPY_ROOT/experiments/desk-gpui"
BASE_COPY_ROOT="$TARGET/gallery-base-copy"
BASE_COPY="$BASE_COPY_ROOT/experiments/desk-gpui"
PATCHED_DIR="$TARGET/gpui-observe"
BASE_PATCHED_DIR="$TARGET/base-patch/gpui-observe"
BASE_STAGE="$TARGET/gallery-base-stage"
BUILD_DIR="$TARGET/observe-target"
BASE_BUILD_DIR="$TARGET/base-observe-target"
BIN="$BUILD_DIR/debug/desk-gpui"
BASE_BIN="$BASE_BUILD_DIR/debug/desk-gpui"
OUT="$TARGET/gallery-gate"
CACHE_SCHEMA_SALT="tree-v6"
DESIGN_INPUTS="design/tokens design/ui/agentflow/assets/brands design/ui/agentflow/assets/profiles design/ui/agentflow/icons/web"
SOURCE_INPUTS="experiments/desk-gpui server-rs/crates/af-protocol server-rs/crates/af-policy $DESIGN_INPUTS"
TRACKED_INPUTS="$SOURCE_INPUTS tools/gallery/gpui-observe.patch tools/gallery/apply-gpui-observe.sh"
CACHE_TMP=""

usage() {
  echo "usage: sh tools/gallery-gate.sh [--base <ref>] [--only '<pattern>'] [--viewport <W>x<H>] [--theme dark|light]" >&2
  exit 2
}

BASE_REF=""
ONLY='*'
VIEWPORT=""
THEME=""
while [ "$#" -gt 0 ]; do
  [ "$#" -ge 2 ] || usage
  case "$1" in
    --base) BASE_REF=$2 ;;
    --only) [ -n "$2" ] || usage; ONLY=$2 ;;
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

if [ "$(uname -s)" != "Darwin" ]; then
  echo "gallery-gate: unavailable (needs macOS with a window session)" >&2
  exit 3
fi

HEAD_SHA=$(git -C "$ROOT" rev-parse --verify HEAD 2>/dev/null || true)
if [ -z "$HEAD_SHA" ]; then
  echo "gallery-gate: FAIL repository HEAD could not be resolved" >&2
  exit 1
fi
if [ -n "$BASE_REF" ]; then
  if ! git -C "$ROOT" rev-parse --verify "${BASE_REF}^{commit}" >/dev/null 2>&1; then
    echo "gallery-gate: FAIL invalid --base ref '$BASE_REF'" >&2
    exit 2
  fi
  BASE_SHA=$(git -C "$ROOT" merge-base "$BASE_REF" HEAD 2>/dev/null || true)
else
  if git -C "$ROOT" rev-parse --verify "origin/main^{commit}" >/dev/null 2>&1; then
    BASE_REF="origin/main"
  elif git -C "$ROOT" rev-parse --verify "main^{commit}" >/dev/null 2>&1; then
    BASE_REF="main"
  else
    BASE_REF="HEAD"
  fi
  BASE_SHA=$(git -C "$ROOT" merge-base "$BASE_REF" HEAD 2>/dev/null || true)
fi
if [ -z "$BASE_SHA" ]; then
  echo "gallery-gate: FAIL could not compute merge-base for '$BASE_REF'" >&2
  exit 1
fi
REPO_ROOT_COMMIT=$(git -C "$ROOT" rev-list --max-parents=0 "$BASE_SHA" 2>/dev/null | head -n 1)
BASE_GPUI_TREE_HASH=$(git -C "$ROOT" rev-parse --verify "${BASE_SHA}:experiments/desk-gpui" 2>/dev/null || true)
if [ -z "$BASE_GPUI_TREE_HASH" ]; then
  echo "gallery-gate: FAIL baseline commit $BASE_SHA has no experiments/desk-gpui tree" >&2
  exit 1
fi
BASE_TREE_HASH=$(git -C "$ROOT" ls-tree "$BASE_SHA" -- $SOURCE_INPUTS) || exit 1
BASE_PATCH_BLOB=$(git -C "$ROOT" rev-parse --verify "${BASE_SHA}:tools/gallery/gpui-observe.patch" 2>/dev/null || true)
if [ -z "$BASE_PATCH_BLOB" ]; then
  echo "gallery-gate: FAIL baseline commit $BASE_SHA predates tools/gallery/gpui-observe.patch" >&2
  exit 1
fi
BASE_APPLY_BLOB=$(git -C "$ROOT" rev-parse --verify "${BASE_SHA}:tools/gallery/apply-gpui-observe.sh" 2>/dev/null || true)
if [ -z "$BASE_APPLY_BLOB" ]; then
  echo "gallery-gate: FAIL baseline commit $BASE_SHA predates tools/gallery/apply-gpui-observe.sh" >&2
  exit 1
fi

HEAD_DIRTY=0
if [ -n "$(git -C "$ROOT" status --porcelain -- $TRACKED_INPUTS 2>/dev/null)" ]; then
  HEAD_DIRTY=1
fi
BASE_EQUALS_WORKTREE=0
if git -C "$ROOT" diff --quiet "$BASE_SHA" -- $TRACKED_INPUTS 2>/dev/null \
  && [ -z "$(git -C "$ROOT" ls-files --others --exclude-standard -- $TRACKED_INPUTS 2>/dev/null)" ]; then
  BASE_EQUALS_WORKTREE=1
fi

SHEET_DIR="$TARGET/$HEAD_SHA/sheet"

mkdir -p "$OUT" "$CACHE_ROOT"
cleanup_tmp() {
  if [ -n "${CACHE_TMP:-}" ]; then
    rm -f "$CACHE_TMP"
  fi
  if [ -n "${BASE_STAGE:-}" ]; then
    rm -rf "$BASE_STAGE"
  fi
  if [ -n "${OUT:-}" ]; then
    rm -f "$OUT/base.tar"
  fi
}
trap cleanup_tmp EXIT
trap 'trap - EXIT; cleanup_tmp; exit 130' INT
trap 'trap - EXIT; cleanup_tmp; exit 143' TERM
trap 'trap - EXIT; cleanup_tmp; exit 129' HUP
lock_sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
text_sha() { printf '%s' "$1" | shasum -a 256 | cut -d' ' -f1; }
gpui_version_of() { awk '/^name = "gpui"$/ { getline; gsub(/version = |"/, ""); print; exit }' "$1"; }
check_items_of() { sed -n 's/^gallery check: items=\([0-9]*\).*/\1/p' "$1" 2>/dev/null; }
check_scale_of() { sed -n 's/^gallery check: .* scale=\([^ ]*\).*/\1/p' "$1" 2>/dev/null; }
run_with_filter() {
  _bin=$1
  _log=$2
  shift 2
  set -- "$@" --only "$ONLY"
  if [ -n "$VIEWPORT" ]; then
    set -- "$@" --viewport "$VIEWPORT"
  fi
  if [ -n "$THEME" ]; then
    set -- "$@" --theme "$THEME"
  fi
  "$_bin" "$@" > "$_log" 2>&1
}
check_copy_lock_gpui_only() {
  _orig_lock=$1
  _copy_lock=$2
  _diff_file=$3
  diff "$_orig_lock" "$_copy_lock" > "$_diff_file"
  _hunk=$(sed -n 's/^\([0-9][0-9]*\),\([0-9][0-9]*\)d[0-9][0-9]*$/\1 \2/p' "$_diff_file")
  _first=${_hunk%% *}
  if [ "$(grep -c '^[0-9]' "$_diff_file")" -ne 1 ] \
    || [ "$(grep -c '^[<>]' "$_diff_file")" -ne 2 ] \
    || [ "$(grep -c '^< source = "registry+' "$_diff_file")" -ne 1 ] \
    || [ "$(grep -c '^< checksum = ' "$_diff_file")" -ne 1 ] \
    || [ -z "$_hunk" ] \
    || [ "$(awk -v first="${_first:-0}" '/^name = / { name = $0; version = "" } /^version = / { version = $0 } NR == first { print name "|" version; exit }' "$_orig_lock")" != 'name = "gpui"|version = "0.2.2"' ]; then
    return 1
  fi
  return 0
}

clean_structured_copy_root() {
  _root=$1
  if [ -e "$_root" ] && [ ! -d "$_root" ]; then
    rm -rf "$_root"
  elif [ -d "$_root" ]; then
    find "$_root" -mindepth 1 -maxdepth 1 ! -name experiments ! -name server-rs -exec rm -rf {} +
    if [ -e "$_root/experiments" ] && [ ! -d "$_root/experiments" ]; then
      rm -rf "$_root/experiments"
    elif [ -d "$_root/experiments" ]; then
      find "$_root/experiments" -mindepth 1 -maxdepth 1 ! -name desk-gpui -exec rm -rf {} +
      [ -e "$_root/experiments/desk-gpui" ] && [ ! -d "$_root/experiments/desk-gpui" ] && rm -rf "$_root/experiments/desk-gpui"
    fi
    if [ -e "$_root/server-rs" ] && [ ! -d "$_root/server-rs" ]; then
      rm -rf "$_root/server-rs"
    elif [ -d "$_root/server-rs" ]; then
      find "$_root/server-rs" -mindepth 1 -maxdepth 1 ! -name crates -exec rm -rf {} +
      if [ -e "$_root/server-rs/crates" ] && [ ! -d "$_root/server-rs/crates" ]; then
        rm -rf "$_root/server-rs/crates"
      elif [ -d "$_root/server-rs/crates" ]; then
        find "$_root/server-rs/crates" -mindepth 1 -maxdepth 1 ! -name af-protocol ! -name af-policy -exec rm -rf {} +
        [ -e "$_root/server-rs/crates/af-protocol" ] && [ ! -d "$_root/server-rs/crates/af-protocol" ] && rm -rf "$_root/server-rs/crates/af-protocol"
        [ -e "$_root/server-rs/crates/af-policy" ] && [ ! -d "$_root/server-rs/crates/af-policy" ] && rm -rf "$_root/server-rs/crates/af-policy"
      fi
    fi
  fi
}

sync_structured_copy() {
  _src_root=$1
  _dst_root=$2
  _log_file=$3
  _dst_gpui="$_dst_root/experiments/desk-gpui"
  _src_protocol="$_src_root/server-rs/crates/af-protocol"
  _dst_protocol="$_dst_root/server-rs/crates/af-protocol"
  _src_policy="$_src_root/server-rs/crates/af-policy"
  _dst_policy="$_dst_root/server-rs/crates/af-policy"
  clean_structured_copy_root "$_dst_root"
  for _dir in $DESIGN_INPUTS; do
    if [ -d "$_src_root/$_dir" ]; then
      mkdir -p "$_dst_root/$_dir" || return 1
      rsync -rlpc --delete "$_src_root/$_dir/" "$_dst_root/$_dir/" >> "$_log_file" 2>&1 || return 1
    fi
  done
  mkdir -p "$_dst_gpui"
  rsync -rlpc --delete --exclude 'target/' "$_src_root/experiments/desk-gpui/" "$_dst_gpui/" >> "$_log_file" 2>&1 || return 1
  if [ -d "$_src_protocol" ]; then
    mkdir -p "$_dst_protocol"
    rsync -rlpc --delete --exclude 'target/' "$_src_protocol/" "$_dst_protocol/" >> "$_log_file" 2>&1 || return 1
    if [ -d "$_src_policy" ]; then
      mkdir -p "$_dst_policy"
      rsync -rlpc --delete --exclude 'target/' "$_src_policy/" "$_dst_policy/" >> "$_log_file" 2>&1 || return 1
    else
      rm -rf "$_dst_policy"
    fi
  else
    rm -rf "$_dst_root/server-rs"
  fi
}

extract_baseline_copy() {
  set --
  for _dir in $SOURCE_INPUTS; do
    if [ "$(git -C "$ROOT" cat-file -t "${BASE_SHA}:$_dir" 2>/dev/null)" = tree ]; then
      set -- "$@" "$_dir"
    fi
  done
  git -C "$ROOT" archive --format=tar "$BASE_SHA" "$@" > "$OUT/base.tar" 2>> "$OUT/base-archive.log" || return 1
  tar -xmf "$OUT/base.tar" -C "$BASE_STAGE" 2>> "$OUT/base-archive.log" || return 1
  sync_structured_copy "$BASE_STAGE" "$BASE_COPY_ROOT" "$OUT/base-archive.log" || return 1
}

LOCK_BEFORE=$(lock_sha "$LOCK")
GPUI_VER=$(gpui_version_of "$LOCK")

BUILD_START=$(date +%s)
if ! PATCHED=$(sh "$ROOT/tools/gallery/apply-gpui-observe.sh" "$PATCHED_DIR" 2> "$OUT/apply.log"); then
  cat "$OUT/apply.log" >&2
  echo "gallery-gate: FAIL the gpui observe patch did not apply (see $OUT/apply.log)" >&2
  exit 1
fi
: > "$OUT/copy.log"
if ! sync_structured_copy "$ROOT" "$COPY_ROOT" "$OUT/copy.log"; then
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

COPY_LOCK_RC=0
if ! check_copy_lock_gpui_only "$LOCK" "$COPY/Cargo.lock" "$OUT/copy-lock.diff"; then
  echo "gallery-gate: FAIL the patched copy's Cargo.lock differs beyond the gpui 0.2.2 source and checksum lines (see $OUT/copy-lock.diff)" >&2
  COPY_LOCK_RC=1
fi

"$BIN" --gallery static > "$OUT/static.log" 2>&1
STATIC_RC=$?

"$BIN" --gallery selftest > "$OUT/selftest.log" 2>&1
SELFTEST_RC=$?

rm -f "$OUT/tree-1.json" "$OUT/tree-2.json" "$OUT/check.log" "$OUT/check-2.log" "$OUT/diff.log" \
  "$SHEET_DIR/sheet.json" "$SHEET_DIR/index.html"
RUN_START=$(date +%s)
run_with_filter "$BIN" "$OUT/check.log" --gallery check --json "$OUT/tree-1.json"
CHECK_RC=$?
RUN_S=$(($(date +%s) - RUN_START))
run_with_filter "$BIN" "$OUT/check-2.log" --gallery check --json "$OUT/tree-2.json"
CHECK2_RC=$?

tree_sha() { [ -s "$1" ] && shasum -a 256 "$1" | cut -d' ' -f1 || echo none; }
SHA1=$(tree_sha "$OUT/tree-1.json")
SHA2=$(tree_sha "$OUT/tree-2.json")
SAME_RC=0
if [ "$SHA1" = none ] || [ "$SHA1" != "$SHA2" ]; then
  echo "gallery-gate: FAIL tree-nondeterministic two runs of the same commit wrote different tree JSON ($SHA1 vs $SHA2)" >&2
  SAME_RC=1
fi

ITEMS=$(check_items_of "$OUT/check.log")
ITEMS2=$(check_items_of "$OUT/check-2.log")
SCALE=$(check_scale_of "$OUT/check.log")
MACOS_VER=$(sw_vers -productVersion)
HOST_ARCH=$(uname -m 2>/dev/null || echo unknown)
RUSTC_VER=$(rustc -V 2>/dev/null || echo unknown)

if [ "$CHECK_RC" -eq 2 ]; then
  cat "$OUT/static.log" "$OUT/selftest.log" "$OUT/check.log" | grep '^gallery '
  sed -n '1,2p' "$OUT/check.log" >&2
  echo "gallery-gate: FAIL invalid gallery arguments" >&2
  exit 2
fi
if [ "$CHECK_RC" -eq 3 ] || [ "$CHECK2_RC" -eq 3 ] || [ "$SELFTEST_RC" -eq 3 ] \
  || { [ -z "$ITEMS" ] && ! grep -q '^FAIL ' "$OUT/check.log"; } \
  || { [ -z "$ITEMS2" ] && ! grep -q '^FAIL ' "$OUT/check-2.log"; } \
  || ! grep -q '^gallery selftest: ' "$OUT/selftest.log"; then
  cat "$OUT/static.log" "$OUT/selftest.log" "$OUT/check.log" "$OUT/check-2.log" | grep '^FAIL ' | head -n 40 >&2
  cat "$OUT/static.log" "$OUT/selftest.log" "$OUT/check.log" | grep '^gallery '
  echo "gallery-gate: tree sha256 run1=$SHA1 run2=$SHA2 bytes=$(wc -c < "$OUT/tree-1.json" 2> /dev/null | tr -d ' ')"
  echo "gallery-gate: unavailable (a gallery run ended without a result line, check_rc=$CHECK_RC/$CHECK2_RC selftest_rc=$SELFTEST_RC). Not run is not pass." >&2
  exit 3
fi

BASE_RC=0
DIFF_RC=0
CACHE_STATUS="skip"
VERDICT="fail"
SHEET_DIGEST="none"
BASE_TREE_JSON=""
BASE_INPUT=--base-tree

if [ "$SAME_RC" -eq 0 ] && [ "${ITEMS:-0}" -gt 0 ] && [ "${ITEMS2:-0}" = "${ITEMS:-0}" ]; then
  if [ -z "$SCALE" ]; then
    echo "gallery-gate: FAIL head check did not report display scale" >&2
    BASE_RC=1
  else
    SAFE_MACOS=$(printf '%s' "$MACOS_VER" | tr -cs 'A-Za-z0-9._-' '_')
    SAFE_ARCH=$(printf '%s' "$HOST_ARCH" | tr -cs 'A-Za-z0-9._-' '_')
    SAFE_RUSTC=$(printf '%s' "$RUSTC_VER" | tr -cs 'A-Za-z0-9._-' '_')
    SAFE_SCALE=$(printf '%s' "$SCALE" | tr -cs 'A-Za-z0-9._-' '_')
    FILTER_KEY="only-$(text_sha "$ONLY")-viewport-$(text_sha "$VIEWPORT")-theme-$(text_sha "$THEME")"
    CACHE_KEY_RAW="${CACHE_SCHEMA_SALT}-repo-${REPO_ROOT_COMMIT:-none}-${BASE_TREE_HASH}-macos-${SAFE_MACOS}-arch-${SAFE_ARCH}-rustc-${SAFE_RUSTC}-scale-${SAFE_SCALE}-patch-${BASE_PATCH_BLOB}-apply-${BASE_APPLY_BLOB}-${FILTER_KEY}"
    CACHE_KEY="${CACHE_SCHEMA_SALT}-$(text_sha "$CACHE_KEY_RAW")"
    CACHE_FILE="$CACHE_ROOT/${CACHE_KEY}.json"
    CACHE_TMP=""

    if [ -s "$CACHE_FILE" ]; then
      CACHE_STATUS="hit"
      BASE_TREE_JSON="$CACHE_FILE"
    elif [ "$BASE_EQUALS_WORKTREE" -eq 1 ] && [ "$CHECK_RC" -eq 0 ] && [ "$CHECK2_RC" -eq 0 ] \
      && [ "$COPY_LOCK_RC" -eq 0 ] && [ "$STATIC_RC" -eq 0 ] && [ "$SELFTEST_RC" -eq 0 ]; then
      CACHE_TMP=$(mktemp "$CACHE_ROOT/${CACHE_KEY}.tmp.XXXXXX" 2>/dev/null || true)
      if [ -n "$CACHE_TMP" ] && cp "$OUT/tree-1.json" "$CACHE_TMP" && [ -s "$CACHE_TMP" ] && mv "$CACHE_TMP" "$CACHE_FILE"; then
        CACHE_TMP=""
        CACHE_STATUS="seeded"
        BASE_TREE_JSON="$CACHE_FILE"
      else
        [ -n "$CACHE_TMP" ] && rm -f "$CACHE_TMP"
        CACHE_TMP=""
        echo "gallery-gate: FAIL could not write baseline cache $CACHE_FILE" >&2
        BASE_RC=1
      fi
    else
      CACHE_STATUS="miss"
      rm -rf "$BASE_STAGE" "$OUT/base.tar" "$OUT/base-archive.log" "$OUT/base-build.log" "$OUT/base-check.log"
      mkdir -p "$BASE_STAGE"
      : > "$OUT/base-archive.log"
      if ! extract_baseline_copy; then
        cat "$OUT/base-archive.log" >&2
        echo "gallery-gate: FAIL could not extract baseline commit $BASE_SHA" >&2
        BASE_RC=1
      fi
      rm -f "$OUT/base.tar"
      rm -rf "$BASE_STAGE"

      if [ "$BASE_RC" -eq 0 ]; then
        cp "$BASE_COPY/Cargo.lock" "$OUT/base-Cargo.lock.orig"
        if ! git -C "$ROOT" show "${BASE_SHA}:tools/gallery/gpui-observe.patch" > "$OUT/base-gpui-observe.patch" 2> "$OUT/base-apply.log"; then
          cat "$OUT/base-apply.log" >&2
          echo "gallery-gate: FAIL could not read baseline gpui observe patch at $BASE_SHA" >&2
          BASE_RC=1
        fi
      fi
      if [ "$BASE_RC" -eq 0 ]; then
        BASE_GPUI_VER=$(gpui_version_of "$OUT/base-Cargo.lock.orig")
        if [ "$(lock_sha "$OUT/base-gpui-observe.patch")" = "$(lock_sha "$ROOT/tools/gallery/gpui-observe.patch")" ] \
          && [ "$BASE_GPUI_VER" = "$GPUI_VER" ]; then
          BASE_PATCHED="$PATCHED"
        elif ! BASE_PATCHED=$(GPUI_OBSERVE_PATCH="$OUT/base-gpui-observe.patch" GPUI_OBSERVE_LOCK="$OUT/base-Cargo.lock.orig" sh "$ROOT/tools/gallery/apply-gpui-observe.sh" "$BASE_PATCHED_DIR" 2> "$OUT/base-apply.log"); then
          cat "$OUT/base-apply.log" >&2
          echo "gallery-gate: FAIL baseline gpui observe patch did not apply" >&2
          BASE_RC=1
        fi
      fi
      if [ "$BASE_RC" -eq 0 ]; then
        if ! cargo build --manifest-path "$BASE_COPY/Cargo.toml" -p desk-gpui --features gallery-observe \
          --config "patch.crates-io.gpui.path=\"$BASE_PATCHED\"" --target-dir "$BASE_BUILD_DIR" > "$OUT/base-build.log" 2>&1; then
          tail -n 20 "$OUT/base-build.log" >&2
          echo "gallery-gate: FAIL baseline gallery build at $BASE_SHA (see $OUT/base-build.log)" >&2
          BASE_RC=1
        fi
      fi
      if [ "$BASE_RC" -eq 0 ]; then
        if ! check_copy_lock_gpui_only "$OUT/base-Cargo.lock.orig" "$BASE_COPY/Cargo.lock" "$OUT/base-copy-lock.diff"; then
          echo "gallery-gate: FAIL baseline copy Cargo.lock differs beyond gpui 0.2.2 source/checksum" >&2
          BASE_RC=1
        fi
      fi
      if [ "$BASE_RC" -eq 0 ]; then
        CACHE_TMP=$(mktemp "$CACHE_ROOT/${CACHE_KEY}.tmp.XXXXXX" 2>/dev/null || true)
        if [ -n "$CACHE_TMP" ]; then
          run_with_filter "$BASE_BIN" "$OUT/base-check.log" --gallery check --json "$CACHE_TMP"
          BASE_CHECK_RC=$?
        else
          BASE_CHECK_RC=1
        fi
        BASE_ITEMS=$(check_items_of "$OUT/base-check.log")
        BASE_SCALE=$(check_scale_of "$OUT/base-check.log")
        case "${BASE_ITEMS:-0}" in
          ''|*[!0-9]*) BASE_ITEMS=0 ;;
        esac
        if [ "$BASE_CHECK_RC" -eq 0 ] && [ "${BASE_ITEMS:-0}" -gt 0 ] && [ "$BASE_SCALE" = "$SCALE" ] && [ -s "$CACHE_TMP" ] && mv "$CACHE_TMP" "$CACHE_FILE"; then
          CACHE_TMP=""
          BASE_TREE_JSON="$CACHE_FILE"
        elif [ -n "$CACHE_TMP" ] && [ "$BASE_CHECK_RC" -eq 1 ] && [ ! -s "$CACHE_TMP" ] \
          && [ "$(cat "$OUT/base-check.log")" = 'FAIL no-items no gallery item matches the selection' ] \
          && { [ "$ONLY" != '*' ] || [ -n "$VIEWPORT$THEME" ]; }; then
          rm -f "$CACHE_TMP"
          CACHE_TMP=""
          run_with_filter "$BASE_BIN" "$OUT/base-list.log" --gallery list
          if [ "$?" -eq 1 ] && [ "$(cat "$OUT/base-list.log")" = 'gallery list: items=0' ]; then
            BASE_INPUT=--empty-base-list
            BASE_TREE_JSON="$OUT/base-list.log"
            CACHE_STATUS=unmatched
          else
            echo "gallery-gate: FAIL baseline list did not confirm an empty selection" >&2
            BASE_RC=1
          fi
        else
          [ -n "$CACHE_TMP" ] && rm -f "$CACHE_TMP"
          CACHE_TMP=""
          [ -s "$OUT/base-check.log" ] && grep '^FAIL ' "$OUT/base-check.log" | head -n 10 >&2 || true
          echo "gallery-gate: FAIL baseline render at $BASE_SHA failed (rc=$BASE_CHECK_RC items=${BASE_ITEMS:-0} scale=${BASE_SCALE:-none}, see $OUT/base-check.log)" >&2
          BASE_RC=1
        fi
      fi
    fi
  fi
fi

LOCK_AFTER=$(lock_sha "$LOCK")
LOCK_RC=0
if [ "$LOCK_BEFORE" != "$LOCK_AFTER" ]; then
  echo "gallery-gate: FAIL product Cargo.lock changed during the gate" >&2
  LOCK_RC=1
fi

if [ "$BASE_RC" -eq 0 ] && [ -n "$BASE_TREE_JSON" ] && [ -s "$OUT/tree-1.json" ]; then
  HARD_FAILURES=0
  [ "$STATIC_RC" -ne 0 ] && HARD_FAILURES=$((HARD_FAILURES + 1))
  [ "$SELFTEST_RC" -ne 0 ] && HARD_FAILURES=$((HARD_FAILURES + 1))
  [ "$CHECK_RC" -ne 0 ] && HARD_FAILURES=$((HARD_FAILURES + 1))
  [ "$CHECK2_RC" -ne 0 ] && HARD_FAILURES=$((HARD_FAILURES + 1))
  [ "$COPY_LOCK_RC" -ne 0 ] && HARD_FAILURES=$((HARD_FAILURES + 1))
  [ "$LOCK_RC" -ne 0 ] && HARD_FAILURES=$((HARD_FAILURES + 1))

  set -- --gallery diff \
    "$BASE_INPUT" "$BASE_TREE_JSON" \
    --head-tree "$OUT/tree-1.json" \
    --base-sha "$BASE_SHA" \
    --head-sha "$HEAD_SHA" \
    --macos "$MACOS_VER" \
    --scale "$SCALE" \
    --gpui "${GPUI_VER:-unknown}" \
    --sheet-dir "$SHEET_DIR" \
    --hard-failures "$HARD_FAILURES"
  if [ "$HEAD_DIRTY" -eq 1 ]; then
    set -- "$@" --head-dirty
  fi

  run_with_filter "$BIN" "$OUT/diff.log" "$@"
  DIFF_RC=$?
  VERDICT=$(sed -n 's/^gallery diff: verdict=\([^ ]*\).*/\1/p' "$OUT/diff.log")
  SHEET_DIGEST=$(sed -n 's/^gallery diff: .* sheet_digest=\([^ ]*\).*/\1/p' "$OUT/diff.log")
  if [ -z "$VERDICT" ] || [ -z "$SHEET_DIGEST" ] || [ ! -s "$SHEET_DIR/sheet.json" ] || [ ! -s "$SHEET_DIR/index.html" ]; then
    echo "gallery-gate: FAIL coordinate diff did not emit verdict and sheet outputs (see $OUT/diff.log)" >&2
    DIFF_RC=1
    VERDICT="fail"
    SHEET_DIGEST="none"
  fi
else
  DIFF_RC=1
fi

cat "$OUT/static.log" "$OUT/selftest.log" "$OUT/check.log" "$OUT/check-2.log" "$OUT/diff.log" 2>/dev/null | grep '^FAIL ' | head -n 40 >&2
cat "$OUT/static.log" "$OUT/selftest.log" "$OUT/check.log" "$OUT/diff.log" 2>/dev/null | grep '^gallery '
echo "gallery-gate: tree sha256 run1=$SHA1 run2=$SHA2 bytes=$(wc -c < "$OUT/tree-1.json" 2> /dev/null | tr -d ' ')"
echo "gallery-gate: only='$ONLY' items=${ITEMS:-0} build_s=$BUILD_S run_s=$RUN_S static_rc=$STATIC_RC selftest_rc=$SELFTEST_RC check_rc=$CHECK_RC/$CHECK2_RC base_rc=$BASE_RC diff_rc=$DIFF_RC base=$BASE_SHA cache=$CACHE_STATUS verdict=$VERDICT sheet_digest=$SHEET_DIGEST lock_unchanged=$([ "$LOCK_RC" -eq 0 ] && echo yes || echo no) copy_lock_gpui_only=$([ "$COPY_LOCK_RC" -eq 0 ] && echo yes || echo no) macOS=$MACOS_VER"
echo "logs: $OUT"

[ "$STATIC_RC" -eq 0 ] && [ "$SELFTEST_RC" -eq 0 ] && [ "$CHECK_RC" -eq 0 ] && [ "$CHECK2_RC" -eq 0 ] \
  && [ "$LOCK_RC" -eq 0 ] && [ "$COPY_LOCK_RC" -eq 0 ] && [ "$SAME_RC" -eq 0 ] \
  && [ "$BASE_RC" -eq 0 ] && [ "$DIFF_RC" -eq 0 ] \
  && [ "${ITEMS:-0}" -gt 0 ] && [ "${ITEMS2:-0}" = "${ITEMS:-0}" ]
