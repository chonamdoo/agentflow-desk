#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

exec_lint() {
  BIN="$1"
  shift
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
}

exec_debug_fallback() {
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    FB_TARGET_DIR="$CARGO_TARGET_DIR"
  else
    FB_TARGET_DIR="$REPO_ROOT/server-rs/target"
  fi
  FB_BIN="$FB_TARGET_DIR/debug/af-adr-lint"
  cargo build --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --bin af-adr-lint
  exec_lint "$FB_BIN" "$@"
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

if [ "$PRINT_BIN_PATH" -eq 0 ] && [ "${AF_LINT_FAST_OFF:-0}" != "1" ] && [ "${AFDESK_B_OFF:-0}" != "1" ] && [ "${AF_B_OFF:-0}" != "1" ]; then
  FAST_STAGED_ONLY=0
  FAST_STAGED_ROOT="$REPO_ROOT"
  if [ "$#" -eq 1 ] && [ "$1" = "--staged" ]; then
    FAST_STAGED_ONLY=1
  elif [ "$#" -eq 3 ] && [ "$1" = "--repo-root" ] && [ -n "$2" ] && [ "$3" = "--staged" ]; then
    FAST_STAGED_ONLY=1
    FAST_STAGED_ROOT="$2"
  elif [ "$#" -eq 3 ] && [ "$1" = "--staged" ] && [ "$2" = "--repo-root" ] && [ -n "$3" ]; then
    FAST_STAGED_ONLY=1
    FAST_STAGED_ROOT="$3"
  fi
  if [ "$FAST_STAGED_ONLY" -eq 1 ] && [ -d "$FAST_STAGED_ROOT" ]; then
    if git -C "$FAST_STAGED_ROOT" diff --cached --quiet >/dev/null 2>&1; then
      exit 0
    fi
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
  CACHE_ROOT="$TARGET_DIR/af-adr-lint-cache"
elif [ -n "${XDG_CACHE_HOME:-}" ]; then
  TARGET_DIR="$XDG_CACHE_HOME/af-desk-lint-target"
  CACHE_ROOT="$TARGET_DIR/.af-adr-lint-cache"
elif [ -n "${HOME:-}" ]; then
  TARGET_DIR="$HOME/.cache/af-desk-lint-target"
  CACHE_ROOT="$TARGET_DIR/.af-adr-lint-cache"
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

if [ ! -f "$REPO_ROOT/server-rs/Cargo.toml" ] || [ ! -f "$REPO_ROOT/server-rs/Cargo.lock" ] || [ ! -f "$REPO_ROOT/server-rs/crates/af-adr-lint/Cargo.toml" ]; then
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
  for cand in "$BIN_DIR"/af-adr-lint-*; do
    if [ -f "$cand" ] && [ -x "$cand" ]; then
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
  BUILT_BIN="$TARGET_DIR/$CARGO_BUILD_TARGET/release/af-adr-lint"
else
  BUILT_BIN="$TARGET_DIR/release/af-adr-lint"
fi

SESSION_CACHE_FILE="${AF_ADR_LINT_SESSION_CACHE:-}"
write_session_cache() {
  SC_OUT_KEY="$1"
  SC_OUT_BIN="$2"
  [ "$PRINT_BIN_PATH" -eq 0 ] || return 0
  [ -n "$SESSION_CACHE_FILE" ] || return 0
  [ -f "$SESSION_CACHE_FILE" ] && [ ! -L "$SESSION_CACHE_FILE" ] && [ -O "$SESSION_CACHE_FILE" ] && [ -w "$SESSION_CACHE_FILE" ] || return 0
  SC_TMP="${SESSION_CACHE_FILE}.tmp.$$"
  if (umask 077 && printf '%s\t%s\t%s\n' "$REPO_ROOT" "$SC_OUT_KEY" "$SC_OUT_BIN" > "$SC_TMP" 2>/dev/null); then
    mv -f -- "$SC_TMP" "$SESSION_CACHE_FILE" 2>/dev/null || rm -f -- "$SC_TMP" 2>/dev/null || true
  else
    rm -f -- "$SC_TMP" 2>/dev/null || true
  fi
}

if [ "$PRINT_BIN_PATH" -eq 0 ] && [ -n "$SESSION_CACHE_FILE" ] && [ -f "$SESSION_CACHE_FILE" ] && [ ! -L "$SESSION_CACHE_FILE" ] && [ -O "$SESSION_CACHE_FILE" ] && [ -r "$SESSION_CACHE_FILE" ]; then
  SC_TAB=$(printf '\t')
  SC_ROOT=""
  SC_KEY=""
  SC_BIN=""
  if IFS="$SC_TAB" read -r SC_ROOT SC_KEY SC_BIN < "$SESSION_CACHE_FILE"; then
    case "$SC_KEY" in
      *[!0-9a-f]*|"") SC_KEY="" ;;
    esac
    if [ "${#SC_KEY}" -eq 64 ] && [ "$SC_ROOT" = "$REPO_ROOT" ] && [ "$SC_BIN" = "$BIN_DIR/af-adr-lint-$SC_KEY" ] && [ -f "$SC_BIN" ] && [ -x "$SC_BIN" ]; then
      exec_lint "$SC_BIN" "$@"
    fi
  fi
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
  printf "%s\n" "server-rs/crates/af-adr-lint/Cargo.toml"
  for opt_file in \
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

SRC_LIST=$(cd "$REPO_ROOT" && find "server-rs/crates/af-adr-lint/src" -type f) || exit 1
[ -n "$SRC_LIST" ] || exit 1
printf "%s\n" "$SRC_LIST" >> "$LIST_RAW" || exit 1

if [ -d "$REPO_ROOT/design/tokens" ]; then
  for tok_file in "$REPO_ROOT/design/tokens"/*.json; do
    if [ -f "$tok_file" ]; then
      printf "%s\n" "${tok_file#"$REPO_ROOT/"}" >> "$LIST_RAW" || exit 1
    fi
  done
fi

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
  KEY_TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/af-lint-key.XXXXXX" 2>/dev/null || true)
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
  CACHED_BIN="$BIN_DIR/af-adr-lint-$KEY"
  if [ -f "$CACHED_BIN" ] && [ -x "$CACHED_BIN" ]; then
    printf '%s\n' "$CACHED_BIN"
    exit 0
  fi
  exit 1
fi

if [ -z "$KEY" ]; then
  exec_debug_fallback "$@"
fi

CACHED_BIN="$BIN_DIR/af-adr-lint-$KEY"
if [ -x "$CACHED_BIN" ]; then
  write_session_cache "$KEY" "$CACHED_BIN"
  exec_lint "$CACHED_BIN" "$@"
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

  DEST_BIN="$BIN_DIR/af-adr-lint-$KEY_BEFORE"
  if [ -x "$DEST_BIN" ]; then
    printf "%s\n" "$KEY_BEFORE" > "$RESULT_KEY_FILE"
    exit 0
  fi

  if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
    CARGO_TARGET_DIR="$TARGET_DIR" \
    CARGO_PROFILE_RELEASE_LTO="$EFF_LTO" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$EFF_CGU" \
      cargo clean --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --release --target "$CARGO_BUILD_TARGET"
  else
    CARGO_TARGET_DIR="$TARGET_DIR" \
    CARGO_PROFILE_RELEASE_LTO="$EFF_LTO" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$EFF_CGU" \
      cargo clean --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --release
  fi

  if [ -z "${RUSTC_WRAPPER+x}" ] && [ "$SCCACHE_OFF" != "1" ] && command -v sccache >/dev/null 2>&1; then
    CARGO_TARGET_DIR="$TARGET_DIR" \
    CARGO_PROFILE_RELEASE_LTO="$EFF_LTO" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$EFF_CGU" \
    RUSTC_WRAPPER=sccache \
    CARGO_INCREMENTAL=0 \
      cargo build --release --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --bin af-adr-lint
  else
    CARGO_TARGET_DIR="$TARGET_DIR" \
    CARGO_PROFILE_RELEASE_LTO="$EFF_LTO" \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$EFF_CGU" \
      cargo build --release --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --bin af-adr-lint
  fi

  if [ ! -x "$BUILT_BIN" ]; then
    echo "lint-diff.sh: missing executable $BUILT_BIN" >&2
    exit 1
  fi

  KEY_AFTER=$(sh -c "$KEY_HELPER" _ "$REPO_ROOT" "$HASH_KIND" "$CACHE_ROOT" "$EFF_LTO" "$EFF_CGU" 2>/dev/null) || exit 75
  case "$KEY_AFTER" in
    *[!0-9a-f]*|"") exit 75 ;;
  esac
  [ "${#KEY_AFTER}" -eq 64 ] || exit 75

  if [ "$KEY_BEFORE" = "$KEY_AFTER" ]; then
    TMP_BIN="$BIN_DIR/.af-adr-lint-$KEY_AFTER.$$.tmp"
    cp -p -- "$BUILT_BIN" "$TMP_BIN"
    chmod +x "$TMP_BIN"
    mv -f -- "$TMP_BIN" "$DEST_BIN"
    TMP_BIN=""

    ls -1dt -- "$BIN_DIR"/af-adr-lint-* 2>/dev/null | {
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

  echo "lint-diff.sh: source changed during build (attempt $ATTEMPT/2)" >&2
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

FINAL_BIN="$BIN_DIR/af-adr-lint-$VERIFIED_KEY"
if [ ! -x "$FINAL_BIN" ]; then
  exec_debug_fallback "$@"
fi

write_session_cache "$VERIFIED_KEY" "$FINAL_BIN"
exec_lint "$FINAL_BIN" "$@"
