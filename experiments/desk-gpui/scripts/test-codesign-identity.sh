#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
LIB="$SCRIPT_DIR/codesign-identity.sh"

TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/test-codesign-identity.XXXXXX")"
trap 'rm -rf "$TMP_ROOT"' EXIT

DEV_ID_A="AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
DEV_ID_B="BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"
APPLE_DEV="CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC"
EXPIRED="DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD"
REVOKED="EEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEE"
NAME_A="Developer ID Application: Test User (TEAMID1234)"
NAME_B="Developer ID Application: Other User (TEAMID5678)"
TARGET="$TMP_ROOT/dir with space/Agent (Flow).app"

TOOLS_DIR="$TMP_ROOT/tools"
mkdir -p "$TOOLS_DIR"
for tool in sed sort grep mktemp; do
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

FAKE_CODESIGN="$TMP_ROOT/fake-codesign"
mkdir -p "$FAKE_CODESIGN"
cat > "$FAKE_CODESIGN/codesign" <<'FAKE'
#!/bin/sh
for arg in "$@"; do
  printf '<%s>' "$arg" >> "$CODESIGN_LOG"
done
printf '\n' >> "$CODESIGN_LOG"
case "${FAKE_CODESIGN_MODE:-ok}" in
  tsa_offline)
    for arg in "$@"; do
      if [ "$arg" = "--timestamp" ]; then
        echo "$3: The timestamp service is not available." >&2
        exit 1
      fi
    done
    ;;
  keychain_denied)
    for arg in "$@"; do
      if [ "$arg" = "--timestamp" ] || [ "$arg" = "--timestamp=none" ]; then
        echo "errSecInternalComponent" >&2
        exit 1
      fi
    done
    ;;
esac
exit 0
FAKE
chmod +x "$FAKE_CODESIGN/codesign"

CODESIGN_LOG_FILE="$TMP_ROOT/codesign.log"
STDERR_FILE="$TMP_ROOT/stderr.log"

run_lib() {
  local security_dir="$1"
  local body="$2"
  shift 2
  : > "$CODESIGN_LOG_FILE"
  set +e
  RUN_OUT="$(env -i PATH="$security_dir:$FAKE_CODESIGN:$TOOLS_DIR:/bin" CODESIGN_LOG="$CODESIGN_LOG_FILE" \
    TARGET="$TARGET" "$@" sh -c ". \"\$1\"; $body" _ "$LIB" 2>"$STDERR_FILE")"
  RUN_STATUS=$?
  set -e
  RUN_LOG="$(cat "$CODESIGN_LOG_FILE")"
  RUN_ERR="$(cat "$STDERR_FILE")"
}

RESOLVE='resolve_codesign_identity; printf "%s|%s|%s\n" "$CODESIGN_IDENTITY" "$CODESIGN_IDENTITY_SOURCE" "$CODESIGN_IDENTITY_LABEL"'
SIGN='codesign_target "$TARGET"; status=$?; codesign_result_label; exit $status'
RESOLVE_AND_SIGN='resolve_codesign_identity; codesign_target "$TARGET"; status=$?; codesign_result_label; exit $status'

assert_eq() {
  if [ "$1" != "$2" ]; then
    printf 'FAIL [%s]: expected %q, got %q\n' "$3" "$2" "$1" >&2
    exit 1
  fi
}

assert_contains() {
  case "$1" in
    *"$2"*) ;;
    *)
      printf 'FAIL [%s]: expected %q to contain %q\n' "$3" "$1" "$2" >&2
      exit 1
      ;;
  esac
}

assert_not_contains() {
  case "$1" in
    *"$2"*)
      printf 'FAIL [%s]: expected %q not to contain %q\n' "$3" "$1" "$2" >&2
      exit 1
      ;;
  esac
}

ONE_DEV_ID="$TMP_ROOT/one"
write_fake_security "$ONE_DEV_ID" "  1) $APPLE_DEV \"Apple Development: Test User (TEAMID1234)\"
  2) $DEV_ID_A \"$NAME_A\"
     2 valid identities found"

TWO_DEV_ID="$TMP_ROOT/two"
write_fake_security "$TWO_DEV_ID" "  1) $DEV_ID_A \"$NAME_A\"
  2) $DEV_ID_B \"$NAME_B\"
     2 valid identities found"

RENEWED_DEV_ID="$TMP_ROOT/renewed"
write_fake_security "$RENEWED_DEV_ID" "  1) $DEV_ID_A \"$NAME_A\"
  2) $DEV_ID_B \"$NAME_A\"
     2 valid identities found"

DUP_DEV_ID="$TMP_ROOT/dup"
write_fake_security "$DUP_DEV_ID" "  1) $DEV_ID_A \"$NAME_A\"
  2) $DEV_ID_A \"$NAME_A\"
     2 valid identities found"

EXPIRED_AND_VALID="$TMP_ROOT/expired-and-valid"
write_fake_security "$EXPIRED_AND_VALID" "  1) $EXPIRED \"Developer ID Application: Old User (TEAMID0000)\" (CSSMERR_TP_CERT_EXPIRED)
  2) $DEV_ID_A \"$NAME_A\"
  3) $REVOKED \"Developer ID Application: Gone User (TEAMID9999)\" (CSSMERR_TP_CERT_REVOKED)
     1 valid identities found"

ONLY_INVALID="$TMP_ROOT/only-invalid"
write_fake_security "$ONLY_INVALID" "  1) $EXPIRED \"Developer ID Application: Old User (TEAMID0000)\" (CSSMERR_TP_CERT_EXPIRED)
  2) $REVOKED \"Developer ID Application: Gone User (TEAMID9999)\" (CSSMERR_TP_CERT_REVOKED)
     0 valid identities found"

NO_DEV_ID="$TMP_ROOT/none"
write_fake_security "$NO_DEV_ID" "  1) $APPLE_DEV \"Apple Development: Test User (TEAMID1234)\"
     1 valid identities found"

EMPTY="$TMP_ROOT/empty"
write_fake_security "$EMPTY" "     0 valid identities found"

NO_SECURITY="$TMP_ROOT/no-security"
mkdir -p "$NO_SECURITY"

run_lib "$ONE_DEV_ID" "$RESOLVE"
assert_eq "$RUN_OUT" "$DEV_ID_A|keychain|$NAME_A" "single Developer ID identity is auto-selected by hash"

run_lib "$DUP_DEV_ID" "$RESOLVE"
assert_eq "$RUN_OUT" "$DEV_ID_A|keychain|$NAME_A" "same identity listed twice counts once"

run_lib "$EXPIRED_AND_VALID" "$RESOLVE"
assert_eq "$RUN_OUT" "$DEV_ID_A|keychain|$NAME_A" "expired and revoked identities are ignored"

run_lib "$ONLY_INVALID" "$RESOLVE"
assert_eq "$RUN_OUT" "-|adhoc|ad-hoc (no Developer ID Application identity found)" \
  "only expired or revoked identities fall back to ad-hoc"

run_lib "$TWO_DEV_ID" "$RESOLVE"
assert_eq "$RUN_OUT" \
  "-|adhoc|ad-hoc (2 valid Developer ID Application identities: $DEV_ID_A = $NAME_A; $DEV_ID_B = $NAME_B; rerun with CODESIGN_IDENTITY=<hash> to sign with one of them)" \
  "ambiguous Developer ID identities fall back to ad-hoc and list every hash"

run_lib "$RENEWED_DEV_ID" "$RESOLVE"
assert_eq "$RUN_OUT" \
  "-|adhoc|ad-hoc (2 valid Developer ID Application identities: $DEV_ID_A = $NAME_A; $DEV_ID_B = $NAME_A; rerun with CODESIGN_IDENTITY=<hash> to sign with one of them)" \
  "renewed identity with the same name lists both hashes"

run_lib "$NO_DEV_ID" "$RESOLVE"
assert_eq "$RUN_OUT" "-|adhoc|ad-hoc (no Developer ID Application identity found)" \
  "non Developer ID identities are ignored"

run_lib "$EMPTY" "$RESOLVE"
assert_eq "$RUN_OUT" "-|adhoc|ad-hoc (no Developer ID Application identity found)" \
  "empty keychain falls back to ad-hoc"

run_lib "$NO_SECURITY" "$RESOLVE"
assert_eq "$RUN_OUT" "-|adhoc|ad-hoc (no Developer ID Application identity found)" \
  "missing security tool falls back to ad-hoc"

run_lib "$ONE_DEV_ID" "$RESOLVE" CODESIGN_IDENTITY=-
assert_eq "$RUN_OUT" "-|explicit|explicit CODESIGN_IDENTITY=-" "explicit ad-hoc wins over keychain"

run_lib "$ONE_DEV_ID" "$RESOLVE" "CODESIGN_IDENTITY=$NAME_B"
assert_eq "$RUN_OUT" "$NAME_B|explicit|explicit CODESIGN_IDENTITY=$NAME_B" "explicit identity wins over keychain"

run_lib "$ONE_DEV_ID" "$RESOLVE" CODESIGN_IDENTITY=
assert_eq "$RUN_OUT" "$DEV_ID_A|keychain|$NAME_A" "empty CODESIGN_IDENTITY is treated as unset"

run_lib "$NO_SECURITY" "$SIGN" CODESIGN_IDENTITY=- CODESIGN_IDENTITY_SOURCE=adhoc CODESIGN_IDENTITY_LABEL=adhoc
assert_eq "$RUN_STATUS" "0" "ad-hoc signing succeeds"
assert_eq "$RUN_LOG" "<--force><--sign><-><$TARGET>" "ad-hoc signing skips hardened runtime and timestamp"

run_lib "$NO_SECURITY" "$SIGN" "CODESIGN_IDENTITY=$NAME_A" CODESIGN_IDENTITY_SOURCE=explicit "CODESIGN_IDENTITY_LABEL=$NAME_A"
assert_eq "$RUN_STATUS" "0" "explicit identity with spaces signs online"
assert_eq "$RUN_LOG" "<--force><--options><runtime><--timestamp><--sign><$NAME_A><$TARGET>" \
  "identity and target with spaces and parentheses stay single arguments"
assert_eq "$RUN_OUT" "$NAME_A" "online signing keeps the plain result label"

run_lib "$NO_SECURITY" "$SIGN" "CODESIGN_IDENTITY=$NAME_A" CODESIGN_IDENTITY_SOURCE=explicit "CODESIGN_IDENTITY_LABEL=$NAME_A" \
  FAKE_CODESIGN_MODE=tsa_offline
assert_eq "$RUN_STATUS" "1" "explicit identity fails closed when timestamp service is unreachable"
assert_eq "$RUN_LOG" "<--force><--options><runtime><--timestamp><--sign><$NAME_A><$TARGET>" \
  "explicit identity never drops the timestamp"

run_lib "$NO_SECURITY" "$SIGN" "CODESIGN_IDENTITY=$DEV_ID_A" CODESIGN_IDENTITY_SOURCE=keychain "CODESIGN_IDENTITY_LABEL=$NAME_A" \
  FAKE_CODESIGN_MODE=keychain_denied
assert_eq "$RUN_STATUS" "1" "keychain identity fails on non timestamp errors"
assert_eq "$RUN_LOG" "<--force><--options><runtime><--timestamp><--sign><$DEV_ID_A><$TARGET>" \
  "non timestamp errors are not retried without a timestamp"
assert_contains "$RUN_ERR" "errSecInternalComponent" "codesign stderr is passed through"
assert_not_contains "$RUN_ERR" "Warning: secure timestamp" "non timestamp errors do not claim the timestamp service failed"

run_lib "$ONE_DEV_ID" "$RESOLVE_AND_SIGN"
assert_eq "$RUN_STATUS" "0" "auto-selected identity signs online"
assert_eq "$RUN_LOG" "<--force><--options><runtime><--timestamp><--sign><$DEV_ID_A><$TARGET>" \
  "auto-selected identity signs with hardened runtime and secure timestamp"
assert_eq "$RUN_OUT" "$NAME_A" "online auto-selected signing keeps the plain result label"

run_lib "$ONE_DEV_ID" "$RESOLVE_AND_SIGN" FAKE_CODESIGN_MODE=tsa_offline
assert_eq "$RUN_STATUS" "0" "auto-selected identity falls back when timestamp service is unreachable"
assert_eq "$RUN_LOG" "<--force><--options><runtime><--timestamp><--sign><$DEV_ID_A><$TARGET>
<--force><--options><runtime><--timestamp=none><--sign><$DEV_ID_A><$TARGET>" \
  "auto-selected identity retries without timestamp"
assert_eq "$RUN_OUT" "$NAME_A; no secure timestamp, not notarizable" \
  "timestamp fallback is visible in the result label"
assert_contains "$RUN_ERR" "Warning: secure timestamp service unavailable" "timestamp fallback warns"

printf 'PASS: all codesign identity selection checks passed\n'
