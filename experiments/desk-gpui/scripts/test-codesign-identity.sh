#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
LIB="$SCRIPT_DIR/codesign-identity.sh"

TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/test-codesign-identity.XXXXXX")"
trap 'rm -rf "$TMP_ROOT"' EXIT

DEV_ID_A="AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
DEV_ID_B="BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"
APPLE_DEV="CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC"

TOOLS_DIR="$TMP_ROOT/tools"
mkdir -p "$TOOLS_DIR"
for tool in sed sort grep; do
  ln -s "$(command -v "$tool")" "$TOOLS_DIR/$tool"
done

write_fake_security() {
  local dir="$1"
  local body="$2"
  mkdir -p "$dir"
  printf '%s\n' "$body" > "$dir/listing.txt"
  cat > "$dir/security" <<EOF
#!/bin/sh
if [ "\$1" = "find-identity" ] && [ "\$2" = "-v" ] && [ "\$3" = "-p" ] && [ "\$4" = "codesigning" ]; then
  cat "$dir/listing.txt"
  exit 0
fi
exit 64
EOF
  chmod +x "$dir/security"
}

run_resolve() {
  local fake_dir="$1"
  shift
  env -i PATH="$fake_dir:$TOOLS_DIR:/bin" "$@" sh -c '. "$1"; resolve_codesign_identity; printf "%s|%s\n" "$CODESIGN_IDENTITY" "$CODESIGN_IDENTITY_LABEL"' _ "$LIB"
}

assert_eq() {
  if [ "$1" != "$2" ]; then
    printf 'FAIL [%s]: expected %q, got %q\n' "$3" "$2" "$1" >&2
    exit 1
  fi
}

ONE_DEV_ID="$TMP_ROOT/one"
write_fake_security "$ONE_DEV_ID" "  1) $APPLE_DEV \"Apple Development: Test User (TEAMID1234)\"
  2) $DEV_ID_A \"Developer ID Application: Test User (TEAMID1234)\"
     2 valid identities found"

TWO_DEV_ID="$TMP_ROOT/two"
write_fake_security "$TWO_DEV_ID" "  1) $DEV_ID_A \"Developer ID Application: Test User (TEAMID1234)\"
  2) $DEV_ID_B \"Developer ID Application: Other User (TEAMID5678)\"
     2 valid identities found"

DUP_DEV_ID="$TMP_ROOT/dup"
write_fake_security "$DUP_DEV_ID" "  1) $DEV_ID_A \"Developer ID Application: Test User (TEAMID1234)\"
  2) $DEV_ID_A \"Developer ID Application: Test User (TEAMID1234)\"
     2 valid identities found"

NO_DEV_ID="$TMP_ROOT/none"
write_fake_security "$NO_DEV_ID" "  1) $APPLE_DEV \"Apple Development: Test User (TEAMID1234)\"
     1 valid identities found"

EMPTY="$TMP_ROOT/empty"
write_fake_security "$EMPTY" "     0 valid identities found"

NO_SECURITY="$TMP_ROOT/no-security"
mkdir -p "$NO_SECURITY"

assert_eq "$(run_resolve "$ONE_DEV_ID")" \
  "$DEV_ID_A|Developer ID Application: Test User (TEAMID1234)" \
  "single Developer ID identity is auto-selected by hash"

assert_eq "$(run_resolve "$DUP_DEV_ID")" \
  "$DEV_ID_A|Developer ID Application: Test User (TEAMID1234)" \
  "same identity listed twice counts once"

assert_eq "$(run_resolve "$TWO_DEV_ID")" \
  "-|ad-hoc (2 Developer ID Application identities found; set CODESIGN_IDENTITY to choose one)" \
  "ambiguous Developer ID identities fall back to ad-hoc"

assert_eq "$(run_resolve "$NO_DEV_ID")" \
  "-|ad-hoc (no Developer ID Application identity found)" \
  "non Developer ID identities are ignored"

assert_eq "$(run_resolve "$EMPTY")" \
  "-|ad-hoc (no Developer ID Application identity found)" \
  "empty keychain falls back to ad-hoc"

assert_eq "$(run_resolve "$NO_SECURITY")" \
  "-|ad-hoc (no Developer ID Application identity found)" \
  "missing security tool falls back to ad-hoc"

assert_eq "$(run_resolve "$ONE_DEV_ID" CODESIGN_IDENTITY=-)" \
  "-|explicit CODESIGN_IDENTITY=-" \
  "explicit ad-hoc wins over keychain"

assert_eq "$(run_resolve "$ONE_DEV_ID" "CODESIGN_IDENTITY=Developer ID Application: Pinned (PINNED0001)")" \
  "Developer ID Application: Pinned (PINNED0001)|explicit CODESIGN_IDENTITY=Developer ID Application: Pinned (PINNED0001)" \
  "explicit identity wins over keychain"

assert_eq "$(run_resolve "$ONE_DEV_ID" CODESIGN_IDENTITY=)" \
  "$DEV_ID_A|Developer ID Application: Test User (TEAMID1234)" \
  "empty CODESIGN_IDENTITY is treated as unset"

FAKE_CODESIGN="$TMP_ROOT/fake-codesign"
mkdir -p "$FAKE_CODESIGN"
cat > "$FAKE_CODESIGN/codesign" <<'FAKE'
#!/bin/sh
printf '%s\n' "$*" >> "$CODESIGN_LOG"
for arg in "$@"; do
  if [ "$arg" = "--timestamp" ] && [ "${FAKE_TSA:-online}" = "offline" ]; then
    echo "The timestamp service is not available." >&2
    exit 1
  fi
done
exit 0
FAKE
chmod +x "$FAKE_CODESIGN/codesign"

SIGN_LOG_FILE="$TMP_ROOT/sign.log"

run_sign() {
  : > "$SIGN_LOG_FILE"
  set +e
  env -i PATH="$FAKE_CODESIGN:$TOOLS_DIR:/bin" CODESIGN_LOG="$SIGN_LOG_FILE" "$@" \
    sh -c '. "$1"; codesign_target /tmp/target.app' _ "$LIB" 2>/dev/null
  SIGN_STATUS=$?
  set -e
  SIGN_LOG="$(cat "$SIGN_LOG_FILE")"
}

run_sign CODESIGN_IDENTITY=- CODESIGN_IDENTITY_SOURCE=adhoc
assert_eq "$SIGN_STATUS" "0" "ad-hoc signing succeeds"
assert_eq "$SIGN_LOG" "--force --sign - /tmp/target.app" "ad-hoc signing skips hardened runtime and timestamp"

run_sign CODESIGN_IDENTITY="$DEV_ID_A" CODESIGN_IDENTITY_SOURCE=keychain
assert_eq "$SIGN_STATUS" "0" "keychain identity signs online"
assert_eq "$SIGN_LOG" "--force --options runtime --timestamp --sign $DEV_ID_A /tmp/target.app" \
  "keychain identity signs with hardened runtime and secure timestamp"

run_sign CODESIGN_IDENTITY="$DEV_ID_A" CODESIGN_IDENTITY_SOURCE=keychain FAKE_TSA=offline
assert_eq "$SIGN_STATUS" "0" "keychain identity falls back when timestamp service is unreachable"
assert_eq "$SIGN_LOG" "--force --options runtime --timestamp --sign $DEV_ID_A /tmp/target.app
--force --options runtime --timestamp=none --sign $DEV_ID_A /tmp/target.app" \
  "keychain identity retries without timestamp"

run_sign CODESIGN_IDENTITY="$DEV_ID_A" CODESIGN_IDENTITY_SOURCE=explicit FAKE_TSA=offline
assert_eq "$SIGN_STATUS" "1" "explicit identity fails closed when timestamp service is unreachable"
assert_eq "$SIGN_LOG" "--force --options runtime --timestamp --sign $DEV_ID_A /tmp/target.app" \
  "explicit identity never drops the timestamp"

printf 'PASS: all codesign identity selection checks passed\n'
