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

if [ "${AF_LINT_FAST_OFF:-0}" = "1" ] || [ "${AFDESK_B_OFF:-0}" = "1" ]; then
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    TARGET_DIR="$CARGO_TARGET_DIR"
  else
    TARGET_DIR="$REPO_ROOT/server-rs/target"
  fi
  BIN="$TARGET_DIR/debug/af-adr-lint"
  cargo build --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --bin af-adr-lint
  exec_lint "$BIN" "$@"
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
  TARGET_DIR="${TMPDIR:-/tmp}/af-desk-lint-target-$(id -u)"
  CACHE_ROOT="$TARGET_DIR/.af-adr-lint-cache"
fi

if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
  BUILT_BIN="$TARGET_DIR/$CARGO_BUILD_TARGET/release/af-adr-lint"
else
  BUILT_BIN="$TARGET_DIR/release/af-adr-lint"
fi

run_release_build() {
  if [ -z "${RUSTC_WRAPPER+x}" ] && [ "${AF_SCCACHE_OFF:-0}" != "1" ] && command -v sccache >/dev/null 2>&1; then
    CARGO_TARGET_DIR="$TARGET_DIR" \
    RUSTC_WRAPPER=sccache \
    CARGO_INCREMENTAL=0 \
      cargo build --release --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --bin af-adr-lint
  else
    CARGO_TARGET_DIR="$TARGET_DIR" \
      cargo build --release --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --bin af-adr-lint
  fi
}

HASH_CMD=""
if command -v sha256sum >/dev/null 2>&1; then
  HASH_CMD="sha256sum"
elif command -v shasum >/dev/null 2>&1; then
  HASH_CMD="shasum -a 256"
fi

compute_build_key() {
  (
    cd "$REPO_ROOT"
    printf 'profile=release\n'
    uname -sm
    "${RUSTC:-rustc}" --version
    printf 'env=%s|%s|%s|%s|%s|%s|%s|%s|%s\n' \
      "${RUSTC:-}" \
      "${RUSTFLAGS:-}" \
      "${CARGO_ENCODED_RUSTFLAGS:-}" \
      "${CARGO_BUILD_TARGET:-}" \
      "${CARGO_PROFILE_RELEASE_OPT_LEVEL:-}" \
      "${CARGO_PROFILE_RELEASE_LTO:-}" \
      "${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-}" \
      "${CARGO_PROFILE_RELEASE_STRIP:-}" \
      "${CARGO_PROFILE_RELEASE_PANIC:-}"
    {
      printf '%s\n' "server-rs/Cargo.toml" "server-rs/Cargo.lock" "server-rs/crates/af-adr-lint/Cargo.toml"
      for opt_file in \
        "server-rs/crates/af-adr-lint/build.rs" \
        ".cargo/config.toml" \
        ".cargo/config" \
        "server-rs/.cargo/config.toml" \
        "server-rs/.cargo/config"; do
        if [ -f "$opt_file" ]; then
          printf '%s\n' "$opt_file"
        fi
      done
      find "server-rs/crates/af-adr-lint/src" -type f | LC_ALL=C sort
      if [ -d "design/tokens" ]; then
        find "design/tokens" -maxdepth 1 -type f -name '*.json' | LC_ALL=C sort
      fi
    } | tr '\n' '\0' | xargs -0 $HASH_CMD
  ) | $HASH_CMD | awk '{print $1}'
}

run_locked() {
  LOCK_FILE="$1"
  shift
  if command -v lockf >/dev/null 2>&1; then
    lockf -k "$LOCK_FILE" "$@"
  elif command -v flock >/dev/null 2>&1; then
    flock "$LOCK_FILE" "$@"
  else
    LOCK_DIR="${LOCK_FILE}.d"
    WAIT_COUNT=0
    while ! mkdir "$LOCK_DIR" 2>/dev/null; do
      WAIT_COUNT=$((WAIT_COUNT + 1))
      if [ "$WAIT_COUNT" -ge 120 ]; then
        echo "lint-diff.sh: timed out waiting for build lock: $LOCK_DIR" >&2
        exit 1
      fi
      sleep 1
    done
    trap 'rmdir "$LOCK_DIR" 2>/dev/null || true' EXIT INT TERM HUP
    set +e
    "$@"
    LOCK_RC=$?
    set -e
    rmdir "$LOCK_DIR" 2>/dev/null || true
    trap - EXIT INT TERM HUP
    return "$LOCK_RC"
  fi
}

KEY=""
if [ -n "$HASH_CMD" ] && [ -f "$REPO_ROOT/server-rs/Cargo.toml" ] && [ -f "$REPO_ROOT/server-rs/Cargo.lock" ] && [ -f "$REPO_ROOT/server-rs/crates/af-adr-lint/Cargo.toml" ]; then
  KEY=$(compute_build_key 2>/dev/null || true)
  case "$KEY" in
    *[!0-9a-f]*|"") KEY="" ;;
  esac
fi

if [ -z "$KEY" ]; then
  run_release_build
  exec_lint "$BUILT_BIN" "$@"
fi

BIN_DIR="$CACHE_ROOT/bin"
CACHED_BIN="$BIN_DIR/af-adr-lint-$KEY"
LAST_KEY_FILE="$CACHE_ROOT/last-key"
LOCK_FILE="$CACHE_ROOT/build.lock"

if [ -x "$CACHED_BIN" ]; then
  exec_lint "$CACHED_BIN" "$@"
fi

mkdir -p "$BIN_DIR"

run_locked "$LOCK_FILE" sh -c '
  set -eu
  REPO_ROOT="$1"
  TARGET_DIR="$2"
  BUILT_BIN="$3"
  CACHED_BIN="$4"
  LAST_KEY_FILE="$5"
  KEY="$6"
  SCCACHE_OFF="$7"
  BIN_DIR=$(dirname -- "$CACHED_BIN")
  if [ -x "$CACHED_BIN" ]; then
    exit 0
  fi
  LAST_KEY=""
  if [ -f "$LAST_KEY_FILE" ]; then
    LAST_KEY=$(cat -- "$LAST_KEY_FILE")
  fi
  if [ "$LAST_KEY" != "$KEY" ] && { [ -e "$BUILT_BIN" ] || [ -n "$LAST_KEY" ]; }; then
    if [ -n "${CARGO_BUILD_TARGET:-}" ]; then
      CARGO_TARGET_DIR="$TARGET_DIR" \
        cargo clean --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --release --target "$CARGO_BUILD_TARGET"
    else
      CARGO_TARGET_DIR="$TARGET_DIR" \
        cargo clean --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --release
    fi
  fi
  if [ -z "${RUSTC_WRAPPER+x}" ] && [ "$SCCACHE_OFF" != "1" ] && command -v sccache >/dev/null 2>&1; then
    CARGO_TARGET_DIR="$TARGET_DIR" \
    RUSTC_WRAPPER=sccache \
    CARGO_INCREMENTAL=0 \
      cargo build --release --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --bin af-adr-lint
  else
    CARGO_TARGET_DIR="$TARGET_DIR" \
      cargo build --release --locked --quiet --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-adr-lint --bin af-adr-lint
  fi
  if [ ! -x "$BUILT_BIN" ]; then
    echo "lint-diff.sh: missing executable $BUILT_BIN" >&2
    exit 1
  fi
  TMP_BIN="$BIN_DIR/.af-adr-lint-$KEY.$$.tmp"
  TMP_KEY="$LAST_KEY_FILE.$$.tmp"
  trap '\''rm -f "$TMP_BIN" "$TMP_KEY"'\'' EXIT INT TERM HUP
  cp -p "$BUILT_BIN" "$TMP_BIN"
  chmod +x "$TMP_BIN"
  mv -f "$TMP_BIN" "$CACHED_BIN"
  printf "%s\n" "$KEY" > "$TMP_KEY"
  mv -f "$TMP_KEY" "$LAST_KEY_FILE"
  trap - EXIT INT TERM HUP
' _ "$REPO_ROOT" "$TARGET_DIR" "$BUILT_BIN" "$CACHED_BIN" "$LAST_KEY_FILE" "$KEY" "${AF_SCCACHE_OFF:-0}"

exec_lint "$CACHED_BIN" "$@"
