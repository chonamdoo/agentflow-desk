#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

is_safe_cached_bin() {
  [ -f "$1" ] && [ ! -L "$1" ] && [ -x "$1" ] && [ -O "$1" ]
}

exec_arch_lint() {
  BIN="$1"
  shift
  BIN_DIR_ABS=$(CDPATH= cd -- "$(dirname -- "$BIN")" && pwd)
  BIN="$BIN_DIR_ABS/$(basename -- "$BIN")"
  export AF_ARCH_LINT_BIN="$BIN"
  if [ "$#" -eq 0 ]; then
    exec "$BIN"
  fi
  SUBCMD="$1"
  shift
  case "$SUBCMD" in
    check)
      HAS_REPO_ROOT=0
      HAS_CONFIG=0
      for arg in "$@"; do
        case "$arg" in
          --repo-root) HAS_REPO_ROOT=1 ;;
          --config) HAS_CONFIG=1 ;;
        esac
      done
      set -- "$SUBCMD" "$@"
      if [ "$HAS_REPO_ROOT" -eq 0 ]; then
        set -- "$@" --repo-root "$REPO_ROOT"
      fi
      if [ "$HAS_CONFIG" -eq 0 ]; then
        set -- "$@" --config "$REPO_ROOT/.agent-flow/arch-rules.toml"
      fi
      exec "$BIN" "$@"
      ;;
    backtest|baseline|bootstrap)
      HAS_REPO_ROOT=0
      for arg in "$@"; do
        if [ "$arg" = "--repo-root" ]; then
          HAS_REPO_ROOT=1
          break
        fi
      done
      if [ "$HAS_REPO_ROOT" -eq 1 ]; then
        exec "$BIN" "$SUBCMD" "$@"
      fi
      exec "$BIN" "$SUBCMD" --repo-root "$REPO_ROOT" "$@"
      ;;
    *)
      exec "$BIN" "$SUBCMD" "$@"
      ;;
  esac
}

exec_debug_fallback() {
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    FB_TARGET_DIR="$CARGO_TARGET_DIR"
  else
    FB_TARGET_DIR="$REPO_ROOT/server-rs/target"
  fi
  if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
    FB_BIN="$FB_TARGET_DIR/$CARGO_BUILD_TARGET/debug/af-arch-lint"
    cargo build --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-arch-lint --bin af-arch-lint --target "$CARGO_BUILD_TARGET"
  else
    FB_BIN="$FB_TARGET_DIR/debug/af-arch-lint"
    cargo build --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-arch-lint --bin af-arch-lint
  fi
  exec_arch_lint "$FB_BIN" "$@"
}

PRINT_BIN_PATH=0
if [ "${1:-}" = "--print-bin-path" ]; then
  PRINT_BIN_PATH=1
  shift
  if [ "${1:-}" = "--repo-root" ] && [ "$#" -ge 2 ] && [ -n "$2" ]; then
    REPO_ROOT=$(CDPATH= cd -- "$2" 2>/dev/null && pwd) || exit 1
    shift 2
  fi
fi

if [ "${AF_LINT_FAST_OFF:-0}" = "1" ] || [ "${AFDESK_B_OFF:-0}" = "1" ] || [ "${AF_B_OFF:-0}" = "1" ]; then
  if [ "$PRINT_BIN_PATH" -eq 1 ]; then
    exit 1
  fi
  exec_debug_fallback "$@"
fi

if [ -n "${CARGO_TARGET_DIR:-}" ]; then
  TARGET_DIR="$CARGO_TARGET_DIR"
  CACHE_ROOT="$TARGET_DIR/af-arch-lint-cache"
elif [ -n "${XDG_CACHE_HOME:-}" ]; then
  TARGET_DIR="$XDG_CACHE_HOME/af-desk-arch-lint-target"
  CACHE_ROOT="$TARGET_DIR/.af-arch-lint-cache"
elif [ -n "${HOME:-}" ]; then
  TARGET_DIR="$HOME/.cache/af-desk-arch-lint-target"
  CACHE_ROOT="$TARGET_DIR/.af-arch-lint-cache"
else
  if [ "$PRINT_BIN_PATH" -eq 1 ]; then
    exit 1
  fi
  exec_debug_fallback "$@"
fi

HASH_KIND=""
if command -v sha256sum >/dev/null 2>&1; then
  HASH_KIND="sha256sum"
elif command -v shasum >/dev/null 2>&1; then
  HASH_KIND="shasum"
else
  if [ "$PRINT_BIN_PATH" -eq 1 ]; then
    exit 1
  fi
  exec_debug_fallback "$@"
fi

if [ ! -f "$REPO_ROOT/server-rs/Cargo.toml" ] || [ ! -f "$REPO_ROOT/server-rs/Cargo.lock" ] || [ ! -f "$REPO_ROOT/server-rs/crates/af-arch-lint/Cargo.toml" ] || [ ! -f "$REPO_ROOT/server-rs/crates/af-adr-lint/Cargo.toml" ]; then
  if [ "$PRINT_BIN_PATH" -eq 1 ]; then
    exit 1
  fi
  exec_debug_fallback "$@"
fi

BIN_DIR="$CACHE_ROOT/bin"
LOCK_FILE="$CACHE_ROOT/build.lock"
if [ "$PRINT_BIN_PATH" -eq 1 ]; then
  [ -d "$BIN_DIR" ] || exit 1
  HAS_ANY_BIN=0
  for cand in "$BIN_DIR"/af-arch-lint-*; do
    if is_safe_cached_bin "$cand"; then
      HAS_ANY_BIN=1
      break
    fi
  done
  [ "$HAS_ANY_BIN" -eq 1 ] || exit 1
else
  LOCK_KIND=""
  if command -v lockf >/dev/null 2>&1; then
    LOCK_KIND="lockf"
  elif command -v flock >/dev/null 2>&1; then
    LOCK_KIND="flock"
  else
    exec_debug_fallback "$@"
  fi
  if ! mkdir -p -- "$BIN_DIR" 2>/dev/null; then
    exec_debug_fallback "$@"
  fi
  PROBE_CACHE="$CACHE_ROOT/.write-probe.$$"
  PROBE_BIN="$BIN_DIR/.write-probe.$$"
  if ! (umask 077 && : > "$PROBE_CACHE" && : > "$PROBE_BIN") 2>/dev/null; then
    rm -f -- "$PROBE_CACHE" "$PROBE_BIN" 2>/dev/null || true
    exec_debug_fallback "$@"
  fi
  rm -f -- "$PROBE_CACHE" "$PROBE_BIN" 2>/dev/null || true
fi

if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
  BUILT_BIN="$TARGET_DIR/$CARGO_BUILD_TARGET/release/af-arch-lint"
else
  BUILT_BIN="$TARGET_DIR/release/af-arch-lint"
fi

EFF_LTO="${CARGO_PROFILE_RELEASE_LTO:-off}"
EFF_CGU="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-16}"

KEY_HELPER='
set -eu
REPO_ROOT="$1"
HASH_KIND="$2"
TMP_DIR="$3"
EFF_LTO="$4"
EFF_CGU="$5"

run_hash() {
  case "$HASH_KIND" in
    sha256sum) sha256sum -- "$1" ;;
    shasum) shasum -a 256 -- "$1" ;;
    *) return 1 ;;
  esac
}

extract_hex64() {
  LINE=$(run_hash "$1") || return 1
  DIGEST=${LINE%% *}
  case "$DIGEST" in
    *[!0-9a-f]*|"") return 1 ;;
  esac
  [ "${#DIGEST}" -eq 64 ] || return 1
  printf "%s" "$DIGEST"
}

LIST_RAW="$TMP_DIR/.key-raw.$$"
LIST_SORTED="$TMP_DIR/.key-list.$$"
KEY_INPUT="$TMP_DIR/.key-in.$$"
trap '\''rm -f -- "$LIST_RAW" "$LIST_SORTED" "$KEY_INPUT"'\'' EXIT INT TERM HUP

OS_INFO=$(uname -sm) || exit 1
RUSTC_VER=$("${RUSTC:-rustc}" --version) || exit 1
[ -n "$OS_INFO" ] || exit 1
[ -n "$RUSTC_VER" ] || exit 1

{
  printf "profile=release\n"
  printf "os=%s\n" "$OS_INFO"
  printf "rustc=%s\n" "$RUSTC_VER"
  printf "env=%s|%s|%s|%s|%s|%s|%s|%s|%s|%s\n" \
    "${RUSTC:-}" \
    "${RUSTFLAGS:-}" \
    "${CARGO_ENCODED_RUSTFLAGS:-}" \
    "${CARGO_BUILD_RUSTC_WRAPPER:-}" \
    "${CARGO_BUILD_TARGET:-}" \
    "${CARGO_PROFILE_RELEASE_OPT_LEVEL:-}" \
    "$EFF_LTO" \
    "$EFF_CGU" \
    "${CARGO_PROFILE_RELEASE_STRIP:-}" \
    "${CARGO_PROFILE_RELEASE_PANIC:-}"
} > "$KEY_INPUT" || exit 1

{
  printf "%s\n" "server-rs/Cargo.toml"
  printf "%s\n" "server-rs/Cargo.lock"
  printf "%s\n" "server-rs/crates/af-arch-lint/Cargo.toml"
  printf "%s\n" "server-rs/crates/af-adr-lint/Cargo.toml"
  for opt_file in \
    "server-rs/crates/af-arch-lint/build.rs" \
    "server-rs/crates/af-adr-lint/build.rs" \
    ".cargo/config.toml" \
    ".cargo/config" \
    "server-rs/.cargo/config.toml" \
    "server-rs/.cargo/config" \
    "rust-toolchain" \
    "rust-toolchain.toml" \
    "server-rs/rust-toolchain" \
    "server-rs/rust-toolchain.toml"; do
    if [ -f "$REPO_ROOT/$opt_file" ]; then
      printf "%s\n" "$opt_file"
    fi
  done
} > "$LIST_RAW" || exit 1

ARCH_SRC_LIST=$(cd "$REPO_ROOT" && find "server-rs/crates/af-arch-lint/src" -type f) || exit 1
[ -n "$ARCH_SRC_LIST" ] || exit 1
printf "%s\n" "$ARCH_SRC_LIST" >> "$LIST_RAW" || exit 1

ADR_SRC_LIST=$(cd "$REPO_ROOT" && find "server-rs/crates/af-adr-lint/src" -type f) || exit 1
[ -n "$ADR_SRC_LIST" ] || exit 1
printf "%s\n" "$ADR_SRC_LIST" >> "$LIST_RAW" || exit 1

for tok_file in \
  "design/tokens/colors.json" \
  "design/tokens/primitives.json" \
  "design/tokens/spacing.json"; do
  if [ -f "$REPO_ROOT/$tok_file" ]; then
    printf "%s\n" "$tok_file" >> "$LIST_RAW" || exit 1
  fi
done

LC_ALL=C sort -- "$LIST_RAW" > "$LIST_SORTED" || exit 1

(
  cd "$REPO_ROOT"
  set --
  while IFS= read -r rel; do
    [ -n "$rel" ] || continue
    [ -f "$rel" ] || exit 1
    set -- "$@" "$rel"
  done < "$LIST_SORTED"
  [ "$#" -gt 0 ] || exit 1
  case "$HASH_KIND" in
    sha256sum) sha256sum -- "$@" ;;
    shasum) shasum -a 256 -- "$@" ;;
    *) exit 1 ;;
  esac
) >> "$KEY_INPUT" || exit 1

FINAL_KEY=$(extract_hex64 "$KEY_INPUT") || exit 1
printf "%s\n" "$FINAL_KEY"
'

KEY_TMP_DIR="$CACHE_ROOT"
if [ "$PRINT_BIN_PATH" -eq 1 ]; then
  KEY_TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/af-arch-lint-key.XXXXXX" 2>/dev/null || true)
  [ -n "$KEY_TMP_DIR" ] || exit 1
  trap 'rm -rf -- "$KEY_TMP_DIR"' EXIT INT TERM HUP
fi

KEY=""
if KEY=$(sh -c "$KEY_HELPER" _ "$REPO_ROOT" "$HASH_KIND" "$KEY_TMP_DIR" "$EFF_LTO" "$EFF_CGU" 2>/dev/null); then
  case "$KEY" in
    *[!0-9a-f]*|"") KEY="" ;;
  esac
  if [ "${#KEY}" -ne 64 ]; then
    KEY=""
  fi
else
  KEY=""
fi

if [ "$PRINT_BIN_PATH" -eq 1 ]; then
  rm -rf -- "$KEY_TMP_DIR"
  trap - EXIT INT TERM HUP
  [ -n "$KEY" ] || exit 1
  CACHED_BIN="$BIN_DIR/af-arch-lint-$KEY"
  if is_safe_cached_bin "$CACHED_BIN"; then
    printf '%s\n' "$CACHED_BIN"
    exit 0
  fi
  exit 1
fi

if [ -z "$KEY" ]; then
  exec_debug_fallback "$@"
fi

CACHED_BIN="$BIN_DIR/af-arch-lint-$KEY"
if is_safe_cached_bin "$CACHED_BIN"; then
  exec_arch_lint "$CACHED_BIN" "$@"
fi

RESULT_KEY_FILE="$CACHE_ROOT/.result-key.$$"
trap 'rm -f -- "$RESULT_KEY_FILE"' EXIT INT TERM HUP

LOCKED_BUILD_SCRIPT='
set -eu
REPO_ROOT="$1"
TARGET_DIR="$2"
BUILT_BIN="$3"
BIN_DIR="$4"
CACHE_ROOT="$5"
HASH_KIND="$6"
EFF_LTO="$7"
EFF_CGU="$8"
SCCACHE_OFF="$9"
shift 9
RESULT_KEY_FILE="$1"
KEY_HELPER="$2"

TMP_BIN=""
trap '\''[ -z "$TMP_BIN" ] || rm -f -- "$TMP_BIN"'\'' EXIT INT TERM HUP

ATTEMPT=1
while [ "$ATTEMPT" -le 2 ]; do
  KEY_BEFORE=$(sh -c "$KEY_HELPER" _ "$REPO_ROOT" "$HASH_KIND" "$CACHE_ROOT" "$EFF_LTO" "$EFF_CGU" 2>/dev/null) || exit 75
  case "$KEY_BEFORE" in
    *[!0-9a-f]*|"") exit 75 ;;
  esac
  [ "${#KEY_BEFORE}" -eq 64 ] || exit 75

  DEST_BIN="$BIN_DIR/af-arch-lint-$KEY_BEFORE"
  if [ -f "$DEST_BIN" ] && [ ! -L "$DEST_BIN" ] && [ -x "$DEST_BIN" ] && [ -O "$DEST_BIN" ]; then
    printf "%s\n" "$KEY_BEFORE" > "$RESULT_KEY_FILE"
    exit 0
  fi

  if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
    CARGO_TARGET_DIR="$TARGET_DIR" \
    CARGO_PROFILE_RELEASE_LTO="$EFF_LTO" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$EFF_CGU" \
      cargo clean --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-arch-lint -p af-adr-lint --release --target "$CARGO_BUILD_TARGET"
  else
    CARGO_TARGET_DIR="$TARGET_DIR" \
    CARGO_PROFILE_RELEASE_LTO="$EFF_LTO" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$EFF_CGU" \
      cargo clean --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-arch-lint -p af-adr-lint --release
  fi

  if [ -z "${RUSTC_WRAPPER+x}" ] && [ "$SCCACHE_OFF" != "1" ] && command -v sccache >/dev/null 2>&1; then
    CARGO_TARGET_DIR="$TARGET_DIR" \
    CARGO_PROFILE_RELEASE_LTO="$EFF_LTO" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$EFF_CGU" \
    RUSTC_WRAPPER=sccache \
    CARGO_INCREMENTAL=0 \
      cargo build --release --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-arch-lint --bin af-arch-lint
  else
    CARGO_TARGET_DIR="$TARGET_DIR" \
    CARGO_PROFILE_RELEASE_LTO="$EFF_LTO" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$EFF_CGU" \
      cargo build --release --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-arch-lint --bin af-arch-lint
  fi

  if [ ! -x "$BUILT_BIN" ]; then
    echo "arch-lint.sh: missing executable $BUILT_BIN" >&2
    exit 1
  fi

  KEY_AFTER=$(sh -c "$KEY_HELPER" _ "$REPO_ROOT" "$HASH_KIND" "$CACHE_ROOT" "$EFF_LTO" "$EFF_CGU" 2>/dev/null) || exit 75
  case "$KEY_AFTER" in
    *[!0-9a-f]*|"") exit 75 ;;
  esac
  [ "${#KEY_AFTER}" -eq 64 ] || exit 75

  if [ "$KEY_BEFORE" = "$KEY_AFTER" ]; then
    TMP_BIN="$BIN_DIR/.af-arch-lint-$KEY_AFTER.$$.tmp"
    cp -p -- "$BUILT_BIN" "$TMP_BIN"
    chmod +x "$TMP_BIN"
    mv -f -- "$TMP_BIN" "$DEST_BIN"
    TMP_BIN=""

    ls -1dt -- "$BIN_DIR"/af-arch-lint-* 2>/dev/null | {
      SEEN=0
      while IFS= read -r old_bin; do
        [ -f "$old_bin" ] || continue
        if [ "$old_bin" = "$DEST_BIN" ]; then
          continue
        fi
        SEEN=$((SEEN + 1))
        if [ "$SEEN" -ge 8 ]; then
          rm -f -- "$old_bin"
        fi
      done
    } || true

    printf "%s\n" "$KEY_AFTER" > "$RESULT_KEY_FILE"
    exit 0
  fi

  echo "arch-lint.sh: source changed during build (attempt $ATTEMPT/2)" >&2
  ATTEMPT=$((ATTEMPT + 1))
done

exit 75
'

set +e
case "$LOCK_KIND" in
  lockf)
    lockf -k -- "$LOCK_FILE" sh -c "$LOCKED_BUILD_SCRIPT" _ \
      "$REPO_ROOT" "$TARGET_DIR" "$BUILT_BIN" "$BIN_DIR" "$CACHE_ROOT" \
      "$HASH_KIND" "$EFF_LTO" "$EFF_CGU" "${AF_SCCACHE_OFF:-0}" \
      "$RESULT_KEY_FILE" "$KEY_HELPER"
    LOCK_RC=$?
    ;;
  flock)
    flock -- "$LOCK_FILE" sh -c "$LOCKED_BUILD_SCRIPT" _ \
      "$REPO_ROOT" "$TARGET_DIR" "$BUILT_BIN" "$BIN_DIR" "$CACHE_ROOT" \
      "$HASH_KIND" "$EFF_LTO" "$EFF_CGU" "${AF_SCCACHE_OFF:-0}" \
      "$RESULT_KEY_FILE" "$KEY_HELPER"
    LOCK_RC=$?
    ;;
esac
set -e

if [ "$LOCK_RC" -eq 75 ]; then
  rm -f -- "$RESULT_KEY_FILE"
  trap - EXIT INT TERM HUP
  exec_debug_fallback "$@"
fi

if [ "$LOCK_RC" -ne 0 ]; then
  exit "$LOCK_RC"
fi

VERIFIED_KEY=""
if [ -f "$RESULT_KEY_FILE" ]; then
  VERIFIED_KEY=$(cat -- "$RESULT_KEY_FILE")
fi
rm -f -- "$RESULT_KEY_FILE"
trap - EXIT INT TERM HUP

case "$VERIFIED_KEY" in
  *[!0-9a-f]*|"") exec_debug_fallback "$@" ;;
esac
if [ "${#VERIFIED_KEY}" -ne 64 ]; then
  exec_debug_fallback "$@"
fi

FINAL_BIN="$BIN_DIR/af-arch-lint-$VERIFIED_KEY"
if ! is_safe_cached_bin "$FINAL_BIN"; then
  exec_debug_fallback "$@"
fi

exec_arch_lint "$FINAL_BIN" "$@"
