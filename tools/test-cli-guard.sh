#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
GUARD="${CLI_GUARD_UNDER_TEST:-$SCRIPT_DIR/cli-guard.sh}"
TMP_DIR="$(CDPATH= cd -- "$(mktemp -d "${TMPDIR:-/tmp}/af-test-cli-guard.XXXXXX")" && pwd -P)"
trap 'rm -rf "$TMP_DIR"' EXIT

REPO="$TMP_DIR/repo"
FAKE_REAL="$TMP_DIR/path-tail"
FAKE_HOME="$TMP_DIR/home"
mkdir -p "$REPO/tools" "$REPO/server-rs/crates/af-desk-server/src/providers" "$FAKE_REAL" "$FAKE_HOME/.local/bin"
cp "$GUARD" "$REPO/tools/cli-guard.sh"
printf '        binary_name: "claude",\n' > "$REPO/server-rs/crates/af-desk-server/src/providers/claude.rs"
printf '        binary_name: "newprovider",\n' > "$REPO/server-rs/crates/af-desk-server/src/providers/newprovider.rs"
for folder in "$FAKE_REAL" "$FAKE_HOME/.local/bin"; do
  for name in claude newprovider; do
    printf '#!/bin/sh\necho real >> "%s"\n' "$TMP_DIR/real-ran" > "$folder/$name"
    chmod 755 "$folder/$name"
  done
done
printf '#!/bin/sh\necho kept\n' > "$FAKE_REAL/neighbor"
chmod 755 "$FAKE_REAL/neighbor"

guarded() {
  env -u AFDESK_CLI_GUARD_LOG -u NEXTEST_TEST_NAME HOME="$FAKE_HOME" PATH="/usr/bin:/bin:$FAKE_REAL" \
    XDG_STATE_HOME="$FAKE_HOME/state" AFDESK_TEST_PROVIDER_BIN="$FAKE_REAL/claude" AFDESK_TEST_DISCOVERY_BIN_NEWPROVIDER="$FAKE_REAL/newprovider" \
    bash "$REPO/tools/cli-guard.sh" "$@"
}

fail() {
  echo "FAIL: test-cli-guard: $1" >&2
  cat "$TMP_DIR/out" >&2 || true
  exit 1
}

check() {
  guarded bash -c "$1" > "$TMP_DIR/out" 2>&1 || fail "$2"
}

check '[ "$HOME" != "'"$FAKE_HOME"'" ] && [ ! -e "$HOME/.local/bin/claude" ]' "HOME is not replaced"
check '[ -z "${XDG_STATE_HOME:-}" ] && [ -z "${AFDESK_TEST_PROVIDER_BIN:-}" ]' "XDG or provider override survives"
check '[ -z "${AFDESK_TEST_DISCOVERY_BIN_NEWPROVIDER:-}" ]' "an inherited discovery override survives"
check 'stub="$(command -v claude)" && [ -f "${stub%/*}/.cli-guard-stubs" ]' "the stub folder is not marked"
check '[ "$AFDESK_TEST_PINNED_AF_LOCK_ROOT" = "'"$FAKE_HOME"'/state/agent-flow" ]' "the pinned af lock folder is not named"
check '[ "$(neighbor)" = kept ]' "a neighbor of the CLI is gone"
check 'case "$(command -v claude)$(command -v newprovider)" in *path-tail*) exit 1 ;; esac' "the real CLI is still found"
check 'case ":$PATH:" in *":'"$FAKE_REAL"':"*) exit 1 ;; esac' "the folder with the real CLI stays on PATH"
check 'true' "a run without calls fails"

for name in claude newprovider; do
  status=0
  guarded env NEXTEST_TEST_NAME="some::test_$name" bash -c "$name --print hi || true" > "$TMP_DIR/out" 2>&1 || status=$?
  [ "$status" -eq 97 ] || fail "a call to $name ends with $status"
  grep -q "some::test_$name" "$TMP_DIR/out" || fail "the test name is missing for $name"
done
[ ! -e "$TMP_DIR/real-ran" ] || fail "a real CLI ran"
echo "OK: test-cli-guard"
