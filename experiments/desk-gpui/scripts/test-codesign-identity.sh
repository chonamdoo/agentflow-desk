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
for tool in sed sort grep mktemp awk; do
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
if [ -n "${FAKE_CODESIGN_LEAK_STDOUT:-}" ]; then
  printf '%s\n' "$FAKE_CODESIGN_LEAK_STDOUT"
fi
if [ -n "${FAKE_CODESIGN_LEAK_STDERR:-}" ]; then
  printf '%s\n' "$FAKE_CODESIGN_LEAK_STDERR" >&2
fi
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

RESOLVE='resolve_codesign_identity || exit $?; printf "%s|%s|%s\n" "$CODESIGN_IDENTITY" "$CODESIGN_IDENTITY_SOURCE" "$CODESIGN_IDENTITY_LABEL"'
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

REPO_APP_ENT="$SCRIPT_DIR/../signing/AgentFlow.entitlements"
REPO_HELPER_ENT="$SCRIPT_DIR/../signing/AgentFlowComputerUse.entitlements"
BAD_ENT_GET_TASK="$TMP_ROOT/bad-get-task.entitlements"
cat > "$BAD_ENT_GET_TASK" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>com.apple.security.get-task-allow</key>
  <true/>
</dict>
</plist>
EOF
SYMLINK_ENT="$TMP_ROOT/symlink.entitlements"
ln -s "$REPO_APP_ENT" "$SYMLINK_ENT"

run_lib "$ONE_DEV_ID" "$RESOLVE" "CSC_NAME=$NAME_B"
assert_eq "$RUN_STATUS" "0" "CSC_NAME resolves when CODESIGN_IDENTITY is unset"
assert_eq "$RUN_OUT" "$NAME_B|csc_name|keychain CSC_NAME=$NAME_B" "CSC_NAME wins over keychain auto-discovery"

run_lib "$ONE_DEV_ID" "$RESOLVE" CODESIGN_IDENTITY=- "CSC_NAME=$NAME_B"
assert_eq "$RUN_STATUS" "0" "explicit ad-hoc CODESIGN_IDENTITY=- overrides CSC_NAME"
assert_eq "$RUN_OUT" "-|explicit|explicit CODESIGN_IDENTITY=-" "agent ad-hoc flag always wins over exported CSC_NAME"

run_lib "$NO_SECURITY" "$RESOLVE_AND_SIGN" "CSC_NAME=$NAME_A" FAKE_CODESIGN_MODE=tsa_offline
assert_eq "$RUN_STATUS" "1" "CSC_NAME fails closed when timestamp service is unavailable"
assert_eq "$RUN_LOG" "<--force><--options><runtime><--timestamp><--sign><$NAME_A><$TARGET>" \
  "CSC_NAME never drops secure timestamp"

run_lib "$NO_SECURITY" "$RESOLVE" "CSC_NAME=-"
assert_eq "$RUN_STATUS" "1" "CSC_NAME=- is rejected"

run_lib "$NO_SECURITY" "$RESOLVE" "CSC_NAME=   "
assert_eq "$RUN_STATUS" "1" "whitespace-only CSC_NAME is rejected"

run_lib "$NO_SECURITY" "$RESOLVE" "CODESIGN_IDENTITY=--evil-flag"
assert_eq "$RUN_STATUS" "1" "leading-dash non-adhoc CODESIGN_IDENTITY is rejected"

for p12_var in CSC_LINK CSC_KEY_PASSWORD APPLE_CERT_P12 P12_PASSWORD MAC_CERTS; do
  run_lib "$NO_SECURITY" "$RESOLVE" CODESIGN_IDENTITY=- "${p12_var}=SECRET_P12_PAYLOAD_999"
  assert_eq "$RUN_STATUS" "1" "forbidden env var $p12_var fails closed"
  assert_contains "$RUN_ERR" "$p12_var" "error names forbidden env var $p12_var"
  assert_not_contains "$RUN_ERR" "SECRET_P12_PAYLOAD_999" "error never echoes secret value of $p12_var"
done

for bad_identity in \
  "/tmp/cert.p12" \
  "cert.P12" \
  "mycert.pfx" \
  "./cert.pem" \
  "base64:AAAA" \
  "  /tmp/cert.p12  " \
  "  cert.pem  " \
  "  base64:BBBB  " \
  "-----BEGIN PRIVATE KEY-----" \
  "  -----BEGIN CERTIFICATE-----  " \
  "  -leading-dash"
do
  run_lib "$NO_SECURITY" "$RESOLVE" "CSC_NAME=$bad_identity"
  assert_eq "$RUN_STATUS" "1" "path, PEM, whitespace-padded, or dash value in CSC_NAME ($bad_identity) is rejected"
  assert_not_contains "$RUN_ERR" "$bad_identity" "rejected CSC_NAME value is not echoed"
done

MULTILINE_IDENTITY="$(printf 'Developer ID Application: Fake\n-----BEGIN PRIVATE KEY-----')"
run_lib "$NO_SECURITY" "$RESOLVE" "CSC_NAME=$MULTILINE_IDENTITY"
assert_eq "$RUN_STATUS" "1" "multiline CSC_NAME is rejected"
assert_not_contains "$RUN_ERR" "BEGIN PRIVATE KEY" "multiline CSC_NAME payload is not echoed"

run_lib "$NO_SECURITY" "$RESOLVE" "CODESIGN_IDENTITY=$MULTILINE_IDENTITY"
assert_eq "$RUN_STATUS" "1" "multiline CODESIGN_IDENTITY is rejected"
assert_not_contains "$RUN_ERR" "BEGIN PRIVATE KEY" "multiline CODESIGN_IDENTITY payload is not echoed"

CR_IDENTITY="$(printf 'Developer ID Application: Fake\rInjected')"
run_lib "$NO_SECURITY" "$RESOLVE" "CSC_NAME=$CR_IDENTITY"
assert_eq "$RUN_STATUS" "1" "CR-injected CSC_NAME is rejected"

RESOLVE_REL='resolve_release_codesign_identity || exit $?; printf "%s|%s\n" "$CODESIGN_IDENTITY" "$CODESIGN_IDENTITY_SOURCE"'
run_lib "$ONE_DEV_ID" "$RESOLVE_REL"
assert_eq "$RUN_STATUS" "1" "release resolver fails closed when CSC_NAME is unset"

run_lib "$ONE_DEV_ID" "$RESOLVE_REL" CODESIGN_IDENTITY=-
assert_eq "$RUN_STATUS" "1" "release resolver rejects ad-hoc CODESIGN_IDENTITY=-"

run_lib "$ONE_DEV_ID" "$RESOLVE_REL" "CSC_NAME=$NAME_A"
assert_eq "$RUN_STATUS" "0" "release resolver accepts keychain CSC_NAME"
assert_eq "$RUN_OUT" "$NAME_A|csc_name" "release resolver outputs CSC_NAME"

run_lib "$NO_SECURITY" "validate_entitlements_plist \"$REPO_APP_ENT\" app"
assert_eq "$RUN_STATUS" "0" "repo AgentFlow.entitlements passes app allowlist validation"

run_lib "$NO_SECURITY" "validate_entitlements_plist \"$REPO_HELPER_ENT\" helper"
assert_eq "$RUN_STATUS" "0" "repo AgentFlowComputerUse.entitlements passes helper allowlist validation"

run_lib "$NO_SECURITY" "validate_entitlements_plist \"$REPO_APP_ENT\" helper"
assert_eq "$RUN_STATUS" "1" "helper role rejects apple-events entitlement"
assert_contains "$RUN_ERR" "unapproved entitlement key" "helper role reports unapproved entitlement key"

UNAPPROVED_ENT="$TMP_ROOT/unapproved-camera.entitlements"
cat > "$UNAPPROVED_ENT" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>com.apple.security.device.camera</key>
  <true/>
</dict>
</plist>
EOF
run_lib "$NO_SECURITY" "validate_entitlements_plist \"$UNAPPROVED_ENT\" app"
assert_eq "$RUN_STATUS" "1" "app role rejects unapproved camera entitlement"
assert_contains "$RUN_ERR" "unapproved entitlement key" "app role reports unapproved entitlement key"

run_lib "$NO_SECURITY" "validate_entitlements_plist \"$TMP_ROOT/does-not-exist.entitlements\""
assert_eq "$RUN_STATUS" "1" "missing entitlements file fails validation"

run_lib "$NO_SECURITY" "validate_entitlements_plist \"$SYMLINK_ENT\""
assert_eq "$RUN_STATUS" "1" "symlink entitlements file fails validation"

run_lib "$NO_SECURITY" "validate_entitlements_plist \"$BAD_ENT_GET_TASK\" app"
assert_eq "$RUN_STATUS" "1" "forbidden get-task-allow entitlement fails validation"
assert_contains "$RUN_ERR" "forbidden release entitlement" "denylisted entitlement reports forbidden release entitlement"

run_lib "$NO_SECURITY" "CODESIGN_REQUIRE_ENTITLEMENTS=1; codesign_target \"\$TARGET\"" \
  "CODESIGN_IDENTITY=$NAME_A" CODESIGN_IDENTITY_SOURCE=csc_name "CODESIGN_IDENTITY_LABEL=$NAME_A"
assert_eq "$RUN_STATUS" "1" "non-adhoc signing with CODESIGN_REQUIRE_ENTITLEMENTS=1 fails when entitlements missing"

run_lib "$NO_SECURITY" "CODESIGN_REQUIRE_ENTITLEMENTS=1; codesign_target \"\$TARGET\" \"$REPO_APP_ENT\" app" \
  "CODESIGN_IDENTITY=$NAME_A" CODESIGN_IDENTITY_SOURCE=csc_name "CODESIGN_IDENTITY_LABEL=$NAME_A"
assert_eq "$RUN_STATUS" "0" "non-adhoc signing with valid entitlements passes"
assert_eq "$RUN_LOG" "<--force><--options><runtime><--timestamp><--entitlements><$REPO_APP_ENT><--sign><$NAME_A><$TARGET>" \
  "non-adhoc signing passes --entitlements argument"

run_lib "$NO_SECURITY" "codesign_target \"\$TARGET\" \"$REPO_APP_ENT\" app" \
  "CODESIGN_IDENTITY=$NAME_A" CODESIGN_IDENTITY_SOURCE=csc_name "CODESIGN_IDENTITY_LABEL=$NAME_A" \
  APPLE_APP_SPECIFIC_PASSWORD="STDOUT_ENV_SECRET_441" \
  FAKE_CODESIGN_LEAK_STDOUT="stdout secret STDOUT_ENV_SECRET_441 --token out_tok_441" \
  FAKE_CODESIGN_LEAK_STDERR="stderr secret STDOUT_ENV_SECRET_441 --password err_pw_441"
assert_eq "$RUN_STATUS" "0" "codesign_target succeeds while capturing and masking stdout and stderr"
assert_eq "$RUN_OUT" "stdout secret [REDACTED] --token [REDACTED]" "codesign_target masks stdout secrets"
assert_eq "$RUN_ERR" "stderr secret [REDACTED] --password [REDACTED]" "codesign_target masks stderr secrets"
assert_not_contains "$RUN_OUT" "STDOUT_ENV_SECRET_441" "codesign_target stdout does not leak env secret"
assert_not_contains "$RUN_OUT" "out_tok_441" "codesign_target stdout does not leak flag secret"
assert_not_contains "$RUN_ERR" "err_pw_441" "codesign_target stderr does not leak flag secret"

MASK_CMD='format_masked_command xcrun notarytool submit app.zip --keychain-profile my-prof --password topsecret --apple-id=me@example.invalid -p shortpw -pATTACHED99 --notary-profile keep-me'
run_lib "$NO_SECURITY" "$MASK_CMD"
assert_eq "$RUN_STATUS" "0" "format_masked_command succeeds"
assert_contains "$RUN_OUT" "--keychain-profile [REDACTED]" "keychain profile is masked"
assert_contains "$RUN_OUT" "--password [REDACTED]" "password flag value is masked"
assert_contains "$RUN_OUT" "--apple-id=[REDACTED]" "apple-id kv value is masked"
assert_contains "$RUN_OUT" "-p [REDACTED]" "short -p value is masked"
assert_contains "$RUN_OUT" "-p[REDACTED]" "attached -p value is masked"
assert_contains "$RUN_OUT" "--notary-profile keep-me" "unrelated flags are not corrupted"
assert_not_contains "$RUN_OUT" "my-prof" "profile sentinel does not leak"
assert_not_contains "$RUN_OUT" "topsecret" "password sentinel does not leak"
assert_not_contains "$RUN_OUT" "me@example.invalid" "apple-id sentinel does not leak"
assert_not_contains "$RUN_OUT" "shortpw" "shortpw sentinel does not leak"
assert_not_contains "$RUN_OUT" "ATTACHED99" "attached -p sentinel does not leak"

MASK_ENV_CMD='format_masked_command env "NOTARY_PASSWORD=my secret pw" "FOO=keep value" cmd'
run_lib "$NO_SECURITY" "$MASK_ENV_CMD"
assert_eq "$RUN_STATUS" "0" "format_masked_command masks sensitive KEY=VALUE with spaces before quoting"
assert_eq "$RUN_OUT" "env NOTARY_PASSWORD=[REDACTED] 'FOO=keep value' cmd" \
  "format_masked_command masks sensitive env kv while preserving unrelated quoted env kv"
assert_not_contains "$RUN_OUT" "my secret pw" "sensitive env kv value with spaces never leaks"

SPECIAL_SECRET='s3cr/et&val$1*+[x]'
MASK_TEXT='printf "%s\n" "leaked env $APPLE_APP_SPECIFIC_PASSWORD and --token tok999 and NOTARY_PASSWORD=npw777 and Authorization: Bearer btok555" | mask_sensitive_text'
run_lib "$NO_SECURITY" "$MASK_TEXT" "APPLE_APP_SPECIFIC_PASSWORD=$SPECIAL_SECRET"
assert_eq "$RUN_STATUS" "0" "mask_sensitive_text succeeds"
assert_eq "$RUN_OUT" \
  "leaked env [REDACTED] and --token [REDACTED] and NOTARY_PASSWORD=[REDACTED] and Authorization: Bearer [REDACTED]" \
  "mask_sensitive_text positively redacts env secret with dollar-1, flag, env kv, and bearer token"
assert_not_contains "$RUN_OUT" "$SPECIAL_SECRET" "regex-special secret env value is masked"
assert_not_contains "$RUN_OUT" "tok999" "inline --token value is masked"
assert_not_contains "$RUN_OUT" "npw777" "inline env assignment value is masked"
assert_not_contains "$RUN_OUT" "btok555" "Bearer token value is masked"

MULTILINE_PEM="$(printf '%s\r\n%s\r\n%s' '-----BEGIN PRIVATE KEY-----' 'MIGTAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBHkwdwIBAQQg987654' '-----END PRIVATE KEY-----')"
PEM_MASK_BODY='printf "hdr:%s\nbody:%s\nftr:%s\nkeep:normal line\n" "-----BEGIN PRIVATE KEY-----" "MIGTAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBHkwdwIBAQQg987654" "-----END PRIVATE KEY-----" | mask_sensitive_text'
run_lib "$NO_SECURITY" "$PEM_MASK_BODY" "APPLE_API_KEY=$MULTILINE_PEM"
assert_eq "$RUN_STATUS" "0" "multiline PEM env masking succeeds"
assert_eq "$RUN_OUT" "$(printf 'hdr:[REDACTED]\nbody:[REDACTED]\nftr:[REDACTED]\nkeep:normal line')" \
  "multiline PEM env secret lines are redacted line-by-line while keeping normal lines"
assert_not_contains "$RUN_OUT" "BEGIN PRIVATE KEY" "PEM header is redacted"
assert_not_contains "$RUN_OUT" "MIGTAgEAMBMGByqGSM49" "PEM base64 body is redacted"
assert_not_contains "$RUN_OUT" "END PRIVATE KEY" "PEM footer is redacted"

QUOTED_MASK_BODY='printf "%s\n" "cmd --password '\''two words=1'\'' --token=\"quoted tok\" -p \"short space\" NOTARY_PASSWORD='\''a=b c'\'' GH_TOKEN=\"gh tok\" Bearer \"b tok\" tail" | mask_sensitive_text'
run_lib "$NO_SECURITY" "$QUOTED_MASK_BODY"
assert_eq "$RUN_STATUS" "0" "quoted value masking succeeds"
assert_eq "$RUN_OUT" \
  "cmd --password [REDACTED] --token=[REDACTED] -p [REDACTED] NOTARY_PASSWORD=[REDACTED] GH_TOKEN=[REDACTED] Bearer [REDACTED] tail" \
  "quoted flag, env assignment, and bearer values with spaces and equals signs are redacted cleanly"
assert_not_contains "$RUN_OUT" "two words" "single-quoted flag value with equals never leaks"
assert_not_contains "$RUN_OUT" "quoted tok" "double-quoted flag value never leaks"
assert_not_contains "$RUN_OUT" "short space" "quoted short -p value never leaks"
assert_not_contains "$RUN_OUT" "a=b c" "single-quoted env value never leaks"
assert_not_contains "$RUN_OUT" "gh tok" "double-quoted env value never leaks"
assert_not_contains "$RUN_OUT" "b tok" "quoted bearer token never leaks"

DELIM_MASK_BODY='printf "%s\n" "(--password '\''pw one'\'') {NOTARY_PASSWORD=\"sec two\",ok=1} env;GH_TOKEN=ghp_delim [APPLE_ID='\''u@e.invalid'\''] tail" | mask_sensitive_text'
run_lib "$NO_SECURITY" "$DELIM_MASK_BODY"
assert_eq "$RUN_STATUS" "0" "relaxed leading delimiter masking succeeds"
assert_eq "$RUN_OUT" \
  "(--password [REDACTED]) {NOTARY_PASSWORD=[REDACTED],ok=1} env;GH_TOKEN=[REDACTED] [APPLE_ID=[REDACTED]] tail" \
  "relaxed leading delimiters preserve lead characters while redacting secrets"
assert_not_contains "$RUN_OUT" "pw one" "paren-delimited password never leaks"
assert_not_contains "$RUN_OUT" "sec two" "brace-delimited env password never leaks"
assert_not_contains "$RUN_OUT" "ghp_delim" "semicolon-delimited token never leaks"
assert_not_contains "$RUN_OUT" "u@e.invalid" "bracket-delimited apple id never leaks"

for forbidden_cli in "-pSECRET_UNIT_1" "-k/tmp/unit_key.p8" "-dKEYID_UNIT_2" "-iISSUER_UNIT_3"; do
  run_lib "$NO_SECURITY" "reject_forbidden_credential_cli_args --app foo \"$forbidden_cli\""
  assert_eq "$RUN_STATUS" "1" "reject_forbidden_credential_cli_args rejects $forbidden_cli"
  assert_not_contains "$RUN_ERR" "SECRET_UNIT_1" "reject_forbidden_credential_cli_args never echoes -p payload"
  assert_not_contains "$RUN_ERR" "/tmp/unit_key.p8" "reject_forbidden_credential_cli_args never echoes -k payload"
  assert_not_contains "$RUN_ERR" "KEYID_UNIT_2" "reject_forbidden_credential_cli_args never echoes -d payload"
  assert_not_contains "$RUN_ERR" "ISSUER_UNIT_3" "reject_forbidden_credential_cli_args never echoes -i payload"
done

run_lib "$NO_SECURITY" "reject_forbidden_credential_cli_args --keychain-profile --password SECRET_UNIT_4"
assert_eq "$RUN_STATUS" "1" "pre-scan rejects --password placed as value of --keychain-profile"
assert_contains "$RUN_ERR" "forbidden credential argument --password" "pre-scan names sanitized --password flag"
assert_not_contains "$RUN_ERR" "SECRET_UNIT_4" "pre-scan never echoes following secret"

run_lib "$NO_SECURITY" "print_unknown_cli_arg_error -xSHORT_SECRET_5"
assert_eq "$RUN_ERR" "Error: unknown argument" "unknown short flag does not echo raw payload"
run_lib "$NO_SECURITY" "print_unknown_cli_arg_error STRAY_POS_SECRET_6"
assert_eq "$RUN_ERR" "Error: unknown argument" "unknown stray positional does not echo raw value"
run_lib "$NO_SECURITY" "print_unknown_cli_arg_error --bogus=LONG_SECRET_7"
assert_eq "$RUN_ERR" "Error: unknown argument --bogus" "unknown long flag prints sanitized flag name only"
assert_not_contains "$RUN_ERR" "LONG_SECRET_7" "unknown long flag never echoes value after equals"

printf 'PASS: all codesign identity selection checks passed\n'
