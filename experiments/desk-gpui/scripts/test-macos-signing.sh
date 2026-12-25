#!/usr/bin/env bash
set -euo pipefail

unset \
  SIGN_REQUIRE_DEVELOPER_ID \
  CODESIGN_IDENTITY \
  CODESIGN_REQUIRE_ENTITLEMENTS \
  CSC_NAME \
  CSC_LINK \
  CSC_KEY_PASSWORD \
  APPLE_CERT_P12 \
  APPLE_CERTIFICATE_P12 \
  CODESIGN_P12 \
  SIGNING_P12 \
  SIGNING_CERT_P12 \
  P12_PATH \
  P12_PASSWORD \
  MAC_CERTS \
  APP_ENTITLEMENTS \
  HELPER_ENTITLEMENTS \
  APPLE_ID \
  APPLE_PASSWORD \
  APPLE_APP_SPECIFIC_PASSWORD \
  APPLE_TEAM_ID \
  APPLE_API_KEY \
  APPLE_API_KEY_ID \
  APPLE_API_ISSUER \
  NOTARY_PASSWORD \
  NOTARY_APPLE_ID \
  NOTARY_TEAM_ID \
  NOTARY_KEY \
  NOTARY_KEY_ID \
  NOTARY_ISSUER \
  NOTARY_KEYCHAIN_PROFILE \
  KEYCHAIN_PASSWORD

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd -P)"
APP_ENT="$ROOT_DIR/signing/AgentFlow.entitlements"
HELPER_ENT="$ROOT_DIR/signing/AgentFlowComputerUse.entitlements"

TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/af-test-macos-signing.XXXXXX")"
trap 'rm -rf "$TMP_ROOT"' EXIT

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
      printf 'FAIL [%s]: expected output to contain %q\n--- output ---\n%s\n' "$3" "$2" "$1" >&2
      exit 1
      ;;
  esac
}

assert_not_contains() {
  case "$1" in
    *"$2"*)
      printf 'FAIL [%s]: expected output NOT to contain %q\n--- output ---\n%s\n' "$3" "$2" "$1" >&2
      exit 1
      ;;
  esac
}

run_capture() {
  local out_file="$TMP_ROOT/run.out"
  local err_file="$TMP_ROOT/run.err"
  set +e
  "$@" >"$out_file" 2>"$err_file"
  RUN_STATUS=$?
  set -e
  RUN_OUT="$(cat "$out_file")"
  RUN_ERR="$(cat "$err_file")"
  RUN_ALL="${RUN_OUT}
${RUN_ERR}"
}

build_synthetic_bundle() {
  local bundle_dir="$1"
  local base_bin="$2"
  rm -rf "$bundle_dir"
  mkdir -p \
    "$bundle_dir/Contents/MacOS" \
    "$bundle_dir/Contents/Resources/bin" \
    "$bundle_dir/Contents/Helpers/AgentFlowComputerUse.app/Contents/MacOS"
  cp "$base_bin" "$bundle_dir/Contents/MacOS/desk-gpui"
  cp "$base_bin" "$bundle_dir/Contents/Resources/bin/af-desk-server"
  cp "$base_bin" "$bundle_dir/Contents/Resources/bin/af"
  chmod 755 \
    "$bundle_dir/Contents/MacOS/desk-gpui" \
    "$bundle_dir/Contents/Resources/bin/af-desk-server" \
    "$bundle_dir/Contents/Resources/bin/af"
  ln -sf af "$bundle_dir/Contents/Resources/bin/afx"
  cp "$base_bin" "$bundle_dir/Contents/Helpers/AgentFlowComputerUse.app/Contents/MacOS/AgentFlowComputerUse"
  chmod 755 "$bundle_dir/Contents/Helpers/AgentFlowComputerUse.app/Contents/MacOS/AgentFlowComputerUse"
  cat > "$bundle_dir/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>desk-gpui</string>
  <key>CFBundleIdentifier</key>
  <string>com.agentflow.desk.gpui</string>
  <key>CFBundleName</key>
  <string>AgentFlow</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.7.14</string>
  <key>CFBundleVersion</key>
  <string>6</string>
</dict>
</plist>
PLIST
  cat > "$bundle_dir/Contents/Helpers/AgentFlowComputerUse.app/Contents/Info.plist" <<'HELPER_PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>AgentFlowComputerUse</string>
  <key>CFBundleIdentifier</key>
  <string>com.agentflow.desk.computer-use</string>
  <key>CFBundleName</key>
  <string>AgentFlowComputerUse</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.7.14</string>
  <key>CFBundleVersion</key>
  <string>6</string>
</dict>
</plist>
HELPER_PLIST
}

SAFE_TOOLS="$TMP_ROOT/safe-tools"
mkdir -p "$SAFE_TOOLS"
for tool in sed sort grep mktemp awk find dirname basename uname; do
  if command -v "$tool" >/dev/null 2>&1; then
    ln -sf "$(command -v "$tool")" "$SAFE_TOOLS/$tool"
  fi
done

if [ "$(uname -s)" = "Darwin" ]; then
  plutil -lint -s "$APP_ENT"
  plutil -lint -s "$HELPER_ENT"

  printf 'int main(void) { return 0; }\n' > "$TMP_ROOT/stub.c"
  cc -o "$TMP_ROOT/stub-bin" "$TMP_ROOT/stub.c"
  codesign --remove-signature "$TMP_ROOT/stub-bin"

  VOICE_APP="$TMP_ROOT/Dictation.app"
  build_synthetic_bundle "$VOICE_APP" "$TMP_ROOT/stub-bin"
  VOICE_BIN="$VOICE_APP/Contents/Resources/bin/af-dictation"
  cp "$TMP_ROOT/stub-bin" "$VOICE_BIN"
  NOTIFY_BIN="$VOICE_APP/Contents/MacOS/af-notify"
  cp "$TMP_ROOT/stub-bin" "$NOTIFY_BIN"
  cp "$TMP_ROOT/stub-bin" "$VOICE_APP/Contents/Resources/bin/af-chime"
  cp "$TMP_ROOT/stub-bin" "$VOICE_APP/Contents/Resources/bin/af-speak"
  run_capture env SIGN_REQUIRE_DEVELOPER_ID=0 CODESIGN_IDENTITY=- sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$VOICE_APP"
  assert_eq "$RUN_STATUS" "0" "signing succeeds with dictation"
  assert_contains "$RUN_OUT" "PASS: verified 8 Mach-O binaries" "verifies the dictation, chime, speech and notification helpers too"
  for plain_helper in "$NOTIFY_BIN" "$VOICE_APP/Contents/Resources/bin/af-chime" "$VOICE_APP/Contents/Resources/bin/af-speak"; do
    codesign --verify --strict "$plain_helper"
    PLAIN_ENT="$(codesign -d --entitlements - --xml "$plain_helper" 2>/dev/null)"
    assert_eq "$PLAIN_ENT" "" "helper asks for no entitlement: ${plain_helper##*/}"
  done
  VOICE_ENT="$(codesign -d --entitlements - --xml "$VOICE_BIN" 2>/dev/null)"
  assert_contains "$VOICE_ENT" "com.apple.security.device.audio-input" "dictation requests microphone"
  assert_not_contains "$VOICE_ENT" "com.apple.security.automation.apple-events" "dictation cannot automate other apps"
  PARENT_ENT="$(codesign -d --entitlements - --xml "$VOICE_APP" 2>/dev/null)"
  assert_not_contains "$PARENT_ENT" "com.apple.security.device.audio-input" "parent has no microphone entitlement"
  for wrong_value in '<false/>' '<string>true</string>' '<integer>1</integer>'; do
    sed "s|<true/>|$wrong_value|" "$ROOT_DIR/signing/AgentFlowDictation.entitlements" > "$TMP_ROOT/invalid-audio.plist"
    codesign --force --sign - --entitlements "$TMP_ROOT/invalid-audio.plist" "$VOICE_BIN" 2>/dev/null
    codesign --force --sign - --entitlements "$APP_ENT" "$VOICE_APP" 2>/dev/null
    codesign --verify --deep --strict "$VOICE_APP"
    run_capture sh "$SCRIPT_DIR/check-mac-signature.sh" --mode adhoc "$VOICE_APP"
    assert_eq "$RUN_STATUS" "1" "rejects signed microphone entitlement $wrong_value"
    assert_contains "$RUN_ALL" "dictation entitlements mismatch" "rejects the value itself"
  done

  TEST_APP="$TMP_ROOT/AgentFlow.app"
  build_synthetic_bundle "$TEST_APP" "$TMP_ROOT/stub-bin"

  run_capture env SIGN_REQUIRE_DEVELOPER_ID=0 CODESIGN_IDENTITY=- sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$TEST_APP"
  assert_eq "$RUN_STATUS" "0" "ad-hoc sign-macos-app.sh succeeds on synthetic bundle"
  assert_contains "$RUN_OUT" "explicit CODESIGN_IDENTITY=-" "ad-hoc sign logs explicit identity"
  assert_contains "$RUN_OUT" "PASS: verified 4 Mach-O binaries" "check-mac-signature verifies all 4 Mach-O binaries"

  codesign --verify --deep --strict --verbose=2 "$TEST_APP" >/dev/null 2>&1
  "$TEST_APP/Contents/MacOS/desk-gpui"
  "$TEST_APP/Contents/Resources/bin/af-desk-server"
  "$TEST_APP/Contents/Resources/bin/af"
  "$TEST_APP/Contents/Helpers/AgentFlowComputerUse.app/Contents/MacOS/AgentFlowComputerUse"

  APP_EMBEDDED_ENT="$(codesign -d --entitlements - --xml "$TEST_APP" 2>/dev/null)"
  assert_contains "$APP_EMBEDDED_ENT" "com.apple.security.automation.apple-events" "main app embeds apple-events entitlement"
  HELPER_EMBEDDED_ENT="$(codesign -d --entitlements - --xml "$TEST_APP/Contents/Helpers/AgentFlowComputerUse.app" 2>/dev/null)"
  assert_not_contains "$HELPER_EMBEDDED_ENT" "com.apple.security.automation.apple-events" "helper app does not inherit apple-events entitlement"

  COPIED_AF_DIR="$TMP_ROOT/install/0.7.14-test"
  mkdir -p "$COPIED_AF_DIR"
  cp -p "$TEST_APP/Contents/Resources/bin/af" "$COPIED_AF_DIR/af"
  run_capture sh "$SCRIPT_DIR/check-mac-signature.sh" --mode adhoc --copied-af "$COPIED_AF_DIR/af" "$TEST_APP"
  assert_eq "$RUN_STATUS" "0" "copied af preserves ad-hoc signature"

  codesign --remove-signature "$COPIED_AF_DIR/af"
  run_capture sh "$SCRIPT_DIR/check-mac-signature.sh" --mode adhoc --copied-af "$COPIED_AF_DIR/af" "$TEST_APP"
  assert_eq "$RUN_STATUS" "1" "unsigned copied af fails check-mac-signature.sh"

  run_capture sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$TEST_APP"
  assert_eq "$RUN_STATUS" "1" "ad-hoc bundle fails developer-id mode check"
  assert_contains "$RUN_ERR" "ad-hoc signature is not allowed" "developer-id check rejects ad-hoc"

  UNSIGNED_AFTER_APP="$TMP_ROOT/UnsignedAfter.app"
  ditto "$TEST_APP" "$UNSIGNED_AFTER_APP"
  cp "$TMP_ROOT/stub-bin" "$UNSIGNED_AFTER_APP/Contents/Resources/bin/rogue-unsigned"
  run_capture sh "$SCRIPT_DIR/check-mac-signature.sh" --mode adhoc "$UNSIGNED_AFTER_APP"
  assert_eq "$RUN_STATUS" "1" "unsigned Mach-O injected after signing fails check-mac-signature.sh"

  UNSIGNED_BEFORE_APP="$TMP_ROOT/UnsignedBefore.app"
  ditto "$TEST_APP" "$UNSIGNED_BEFORE_APP"
  mkdir -p "$UNSIGNED_BEFORE_APP/Contents/Resources/extra"
  cp "$TMP_ROOT/stub-bin" "$UNSIGNED_BEFORE_APP/Contents/Resources/extra/hidden-macho"
  CODESIGN_IDENTITY=- codesign --force --sign - --entitlements "$APP_ENT" "$UNSIGNED_BEFORE_APP" >/dev/null 2>&1
  run_capture sh "$SCRIPT_DIR/check-mac-signature.sh" --mode adhoc "$UNSIGNED_BEFORE_APP"
  assert_eq "$RUN_STATUS" "1" "unsigned Mach-O nested in Resources fails per-Mach-O verification"

  PYTHON_APP="$TMP_ROOT/PythonInside.app"
  ditto "$TEST_APP" "$PYTHON_APP"
  printf 'print("dev only")\n' > "$PYTHON_APP/Contents/Resources/bin/rogue.py"
  codesign --force --sign - --entitlements "$APP_ENT" "$PYTHON_APP" >/dev/null 2>&1
  run_capture sh "$SCRIPT_DIR/check-mac-signature.sh" --mode adhoc "$PYTHON_APP"
  assert_eq "$RUN_STATUS" "1" "Python file inside the bundle fails check-mac-signature.sh"
  assert_contains "$RUN_ERR" "Python files are not allowed inside the app bundle" "check-mac-signature reports the Python file"

  for python_name in rogue.PY rogue.pyc; do
    PYTHON_VARIANT_APP="$TMP_ROOT/PythonVariant-$python_name.app"
    ditto "$TEST_APP" "$PYTHON_VARIANT_APP"
    printf 'dev only\n' > "$PYTHON_VARIANT_APP/Contents/Resources/bin/$python_name"
    codesign --force --sign - --entitlements "$APP_ENT" "$PYTHON_VARIANT_APP" >/dev/null 2>&1
    run_capture sh "$SCRIPT_DIR/check-mac-signature.sh" --mode adhoc "$PYTHON_VARIANT_APP"
    assert_eq "$RUN_STATUS" "1" "$python_name inside the bundle fails check-mac-signature.sh"
    assert_contains "$RUN_ERR" "Python files are not allowed inside the app bundle" "check-mac-signature reports $python_name"
  done

  BAD_ENT_FILE="$TMP_ROOT/bad-ent.entitlements"
  cat > "$BAD_ENT_FILE" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>com.apple.security.get-task-allow</key>
  <true/>
</dict>
</plist>
EOF
  BAD_ENT_APP="$TMP_ROOT/BadEnt.app"
  ditto "$TEST_APP" "$BAD_ENT_APP"
  run_capture env SIGN_REQUIRE_DEVELOPER_ID=0 CODESIGN_IDENTITY=- sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$BAD_ENT_APP" --app-entitlements "$BAD_ENT_FILE"
  assert_eq "$RUN_STATUS" "1" "sign-macos-app.sh rejects forbidden get-task-allow entitlement"
  assert_contains "$RUN_ERR" "forbidden release entitlement" "sign-macos-app.sh reports forbidden release entitlement"

  CODESIGN_IDENTITY=- codesign --force --sign - --entitlements "$BAD_ENT_FILE" "$BAD_ENT_APP" >/dev/null 2>&1
  run_capture sh "$SCRIPT_DIR/check-mac-signature.sh" --mode adhoc "$BAD_ENT_APP"
  assert_eq "$RUN_STATUS" "1" "check-mac-signature.sh rejects embedded get-task-allow entitlement"
  assert_contains "$RUN_ERR" "forbidden entitlement detected" "check-mac-signature reports forbidden entitlement"

  UNAPPROVED_ENT_FILE="$TMP_ROOT/unapproved-ent.entitlements"
  cat > "$UNAPPROVED_ENT_FILE" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>com.apple.security.device.camera</key>
  <true/>
</dict>
</plist>
EOF
  UNAPPROVED_ENT_APP="$TMP_ROOT/UnapprovedEnt.app"
  ditto "$TEST_APP" "$UNAPPROVED_ENT_APP"
  run_capture env SIGN_REQUIRE_DEVELOPER_ID=0 CODESIGN_IDENTITY=- sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$UNAPPROVED_ENT_APP" --app-entitlements "$UNAPPROVED_ENT_FILE"
  assert_eq "$RUN_STATUS" "1" "sign-macos-app.sh rejects unapproved camera entitlement"
  assert_contains "$RUN_ERR" "unapproved entitlement key" "sign-macos-app.sh reports unapproved entitlement key"

  CODESIGN_IDENTITY=- codesign --force --sign - --entitlements "$UNAPPROVED_ENT_FILE" "$UNAPPROVED_ENT_APP" >/dev/null 2>&1
  run_capture sh "$SCRIPT_DIR/check-mac-signature.sh" --mode adhoc "$UNAPPROVED_ENT_APP"
  assert_eq "$RUN_STATUS" "1" "check-mac-signature.sh rejects embedded unapproved camera entitlement"
  assert_contains "$RUN_ERR" "unapproved entitlement key" "check-mac-signature reports unapproved entitlement key"

  DRYRUN_TOOLS="$TMP_ROOT/dryrun-tools"
  mkdir -p "$DRYRUN_TOOLS"
  for tool in codesign file plutil; do
    ln -sf "$(command -v "$tool")" "$DRYRUN_TOOLS/$tool"
  done

  SYNTH_CSC="Developer ID Application: Dry Run Example (TESTTEAM01)"
  PROFILE_SENTINEL="prof-sentinel-8812"
  SECRET_PW='pw-s3cr/et&val$1*+[z]'
  SECRET_NOTARY="notary-pass-4491"
  SECRET_APPLE="apple-id-secret@example.invalid"
  SECRET_API="api-key-secret-7731"
  SECRET_KC="kc-pass-2284"
  SECRET_GH="ghp_fakesecret991234"

  run_capture env -i \
    PATH="$DRYRUN_TOOLS:$SAFE_TOOLS:/bin" \
    CSC_NAME="$SYNTH_CSC" \
    APPLE_ID="$SECRET_APPLE" \
    APPLE_APP_SPECIFIC_PASSWORD="$SECRET_PW" \
    NOTARY_PASSWORD="$SECRET_NOTARY" \
    APPLE_API_KEY="$SECRET_API" \
    KEYCHAIN_PASSWORD="$SECRET_KC" \
    GH_TOKEN="$SECRET_GH" \
    sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "$PROFILE_SENTINEL" --dry-run
  assert_eq "$RUN_STATUS" "1" "release-mac.sh --dry-run rejects ad-hoc signed bundle when Developer ID CSC_NAME is set"
  assert_contains "$RUN_ERR" "ad-hoc signature is not allowed" "dry-run enforces developer-id signature check"
  for leaked in "$PROFILE_SENTINEL" "$SECRET_PW" "$SECRET_NOTARY" "$SECRET_APPLE" "$SECRET_API" "$SECRET_KC" "$SECRET_GH"; do
    assert_not_contains "$RUN_ALL" "$leaked" "dry-run failure output never leaks $leaked"
  done
else
  TEST_APP="$TMP_ROOT/AgentFlow.app"
  printf 'placeholder-macho\n' > "$TMP_ROOT/stub-bin"
  chmod 755 "$TMP_ROOT/stub-bin"
  build_synthetic_bundle "$TEST_APP" "$TMP_ROOT/stub-bin"
fi

FAKE_BIN="$TMP_ROOT/fake-bin"
mkdir -p "$FAKE_BIN"
FAKE_LOG="$TMP_ROOT/fake-commands.log"

cat > "$FAKE_BIN/file" <<'FAKE'
#!/bin/sh
if [ "${1:-}" = "-b" ] && [ -n "${2:-}" ]; then
  case "$2" in
    */Contents/MacOS/*|*/Contents/Resources/bin/*|*/AgentFlowComputerUse)
      echo "Mach-O 64-bit executable arm64"
      exit 0
      ;;
  esac
  echo "ASCII text"
  exit 0
fi
exit 1
FAKE

cat > "$FAKE_BIN/codesign" <<'FAKE'
#!/bin/sh
printf 'codesign' >> "$FAKE_LOG"
last_arg=""
for arg in "$@"; do
  printf ' <%s>' "$arg" >> "$FAKE_LOG"
  last_arg="$arg"
done
printf '\n' >> "$FAKE_LOG"
case "${1:-}" in
  --verify)
    if [ "${FAKE_CODESIGN_VERIFY_FAIL:-0}" = "1" ]; then
      echo "fake codesign verify failure" >&2
      exit 1
    fi
    if [ "${FAKE_CODESIGN_VERIFY_FAIL:-0}" = "macho" ] && [ "${2:-}" != "--deep" ]; then
      echo "fake macho codesign verify failure" >&2
      exit 1
    fi
    exit 0
    ;;
  -dvv)
    case "${FAKE_CODESIGN_DVV_MODE:-devid}" in
      adhoc)
        printf 'Executable=%s\nCodeDirectory v=20400 size=100 flags=0x2(adhoc) hashes=1+2 location=embedded\nSignature=adhoc\n' "$2" >&2
        exit 0
        ;;
      no-runtime)
        printf 'Executable=%s\nCodeDirectory v=20500 size=100 flags=0x0(none) hashes=1+2 location=embedded\nAuthority=Developer ID Application: Mock Release (TESTTEAM01)\nTimestamp=2026-12-06 00:00:00 +0000\n' "$2" >&2
        exit 0
        ;;
      no-authority)
        printf 'Executable=%s\nCodeDirectory v=20500 size=100 flags=0x10000(runtime) hashes=1+2 location=embedded\nAuthority=Apple Development: Mock Dev (TESTTEAM01)\nTimestamp=2026-12-06 00:00:00 +0000\n' "$2" >&2
        exit 0
        ;;
      no-timestamp)
        printf 'Executable=%s\nCodeDirectory v=20500 size=100 flags=0x10000(runtime) hashes=1+2 location=embedded\nAuthority=Developer ID Application: Mock Release (TESTTEAM01)\n' "$2" >&2
        exit 0
        ;;
      *)
        printf 'Executable=%s\nCodeDirectory v=20500 size=100 flags=0x10000(runtime) hashes=1+2 location=embedded\nAuthority=Developer ID Application: Mock Release (TESTTEAM01)\nTimestamp=2026-12-06 00:00:00 +0000\n' "$2" >&2
        exit 0
        ;;
    esac
    ;;
  -d)
    if [ "${FAKE_CODESIGN_BAD_ENT:-0}" = "1" ]; then
      printf '<plist version="1.0"><dict><key>com.apple.security.get-task-allow</key><true/></dict></plist>\n'
      exit 0
    fi
    if [ "${FAKE_CODESIGN_UNAPPROVED_ENT:-0}" = "1" ]; then
      printf '<plist version="1.0"><dict><key>com.apple.security.device.camera</key><true/></dict></plist>\n'
      exit 0
    fi
    if [ "${FAKE_CODESIGN_HELPER_APP_EVENTS:-0}" = "1" ]; then
      case "$last_arg" in
        *AgentFlowComputerUse*)
          printf '<plist version="1.0"><dict><key>com.apple.security.automation.apple-events</key><true/></dict></plist>\n'
          exit 0
          ;;
      esac
    fi
    if [ "${FAKE_CODESIGN_EMPTY_APP_ENT:-0}" = "1" ]; then
      exit 0
    fi
    case "$last_arg" in
      */Contents/MacOS/desk-gpui)
        printf '<plist version="1.0"><dict><key>com.apple.security.automation.apple-events</key><true/></dict></plist>\n'
        ;;
      *AgentFlowComputerUse*)
        printf '<plist version="1.0"><dict></dict></plist>\n'
        ;;
    esac
    exit 0
    ;;
  --force)
    if [ -n "${FAKE_CODESIGN_LEAK_STDOUT:-}" ]; then
      printf '%s\n' "$FAKE_CODESIGN_LEAK_STDOUT"
    fi
    if [ -n "${FAKE_CODESIGN_LEAK_STDERR:-}" ]; then
      printf '%s\n' "$FAKE_CODESIGN_LEAK_STDERR" >&2
    fi
    exit 0
    ;;
esac
exit 0
FAKE

cat > "$FAKE_BIN/ditto" <<'FAKE'
#!/bin/sh
printf 'ditto' >> "$FAKE_LOG"
for arg in "$@"; do
  printf ' <%s>' "$arg" >> "$FAKE_LOG"
done
printf '\n' >> "$FAKE_LOG"
if [ "${1:-}" = "-c" ]; then
  out=""
  for arg in "$@"; do
    out="$arg"
  done
  printf 'fake-zip\n' > "$out"
  exit 0
fi
mkdir -p "$2"
cp -R "$1/." "$2/"
exit 0
FAKE

cat > "$FAKE_BIN/hdiutil" <<'FAKE'
#!/bin/sh
printf 'hdiutil' >> "$FAKE_LOG"
for arg in "$@"; do
  printf ' <%s>' "$arg" >> "$FAKE_LOG"
done
printf '\n' >> "$FAKE_LOG"
out=""
for arg in "$@"; do
  out="$arg"
done
printf 'fake-dmg-bytes\n' > "$out"
exit 0
FAKE

cat > "$FAKE_BIN/xcrun" <<'FAKE'
#!/bin/sh
printf 'xcrun' >> "$FAKE_LOG"
for arg in "$@"; do
  printf ' <%s>' "$arg" >> "$FAKE_LOG"
done
printf '\n' >> "$FAKE_LOG"
if [ "${1:-}" = "notarytool" ]; then
  if [ -n "${FAKE_XCRUN_LEAK_STDERR:-}" ]; then
    printf '%s\n' "$FAKE_XCRUN_LEAK_STDERR" >&2
  fi
  status_val="${FAKE_NOTARY_STATUS:-Accepted}"
  case "${3:-}" in
    *.dmg)
      if [ -n "${FAKE_NOTARY_DMG_STATUS:-}" ]; then
        status_val="$FAKE_NOTARY_DMG_STATUS"
      fi
      ;;
  esac
  printf '  id: mock-notary-id-777\n  status: %s\n' "$status_val"
  exit 0
fi
if [ "${1:-}" = "stapler" ] && [ "${2:-}" = "validate" ]; then
  if [ "${FAKE_STAPLER_VALIDATE_FAIL:-0}" = "1" ]; then
    echo "fake stapler validate failure" >&2
    exit 1
  fi
  printf 'The validate action worked!\n'
  exit 0
fi
exit 0
FAKE

cat > "$FAKE_BIN/spctl" <<'FAKE'
#!/bin/sh
printf 'spctl' >> "$FAKE_LOG"
for arg in "$@"; do
  printf ' <%s>' "$arg" >> "$FAKE_LOG"
done
printf '\n' >> "$FAKE_LOG"
if [ "${FAKE_SPCTL_FAIL:-0}" = "1" ]; then
  echo "rejected" >&2
  exit 1
fi
printf 'accepted\nsource=Notarized Developer ID\n'
exit 0
FAKE

cat > "$FAKE_BIN/shasum" <<'FAKE'
#!/bin/sh
printf 'shasum' >> "$FAKE_LOG"
for arg in "$@"; do
  printf ' <%s>' "$arg" >> "$FAKE_LOG"
done
printf '\n' >> "$FAKE_LOG"
printf '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  %s\n' "$3"
exit 0
FAKE

chmod +x "$FAKE_BIN/"*

MOCK_CSC="Developer ID Application: Mock Release (TESTTEAM01)"

: > "$FAKE_LOG"
run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$TEST_APP" --require-developer-id
assert_eq "$RUN_STATUS" "1" "sign-macos-app.sh --require-developer-id fails closed without CSC_NAME"

: > "$FAKE_LOG"
run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CODESIGN_IDENTITY=- \
  sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$TEST_APP" --require-developer-id
assert_eq "$RUN_STATUS" "1" "sign-macos-app.sh --require-developer-id rejects ad-hoc CODESIGN_IDENTITY=-"

: > "$FAKE_LOG"
run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$TEST_APP" --app-entitlements "$TMP_ROOT/missing.entitlements"
assert_eq "$RUN_STATUS" "1" "sign-macos-app.sh fails closed when non-adhoc entitlements file is missing"

: > "$FAKE_LOG"
run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$TEST_APP" --app-entitlements ""
assert_eq "$RUN_STATUS" "1" "sign-macos-app.sh fails closed when non-adhoc entitlements path is empty"

: > "$FAKE_LOG"
run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" CSC_LINK="/tmp/forbidden-cert.p12" \
  sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "sign-macos-app.sh rejects CSC_LINK .p12 env var"
assert_not_contains "$RUN_ALL" "/tmp/forbidden-cert.p12" "sign-macos-app.sh never prints CSC_LINK value"

: > "$FAKE_LOG"
run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  APPLE_APP_SPECIFIC_PASSWORD="LEAK_TEST_SECRET_8821" \
  FAKE_CODESIGN_LEAK_STDOUT="diag out LEAK_TEST_SECRET_8821 --token out_tok_551" \
  FAKE_CODESIGN_LEAK_STDERR="diag info LEAK_TEST_SECRET_8821 --password cli_secret_551" \
  sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$TEST_APP" --require-developer-id
assert_eq "$RUN_STATUS" "0" "mocked sign-macos-app.sh succeeds with keychain CSC_NAME and entitlements"
SIGN_CMD_LOG="$(cat "$FAKE_LOG")"
assert_contains "$SIGN_CMD_LOG" "codesign <--force> <--options> <runtime> <--timestamp> <--sign> <$MOCK_CSC> <$TEST_APP/Contents/Resources/bin/af>" "bundled af signed with runtime and timestamp"
assert_contains "$SIGN_CMD_LOG" "codesign <--force> <--options> <runtime> <--timestamp> <--entitlements> <$HELPER_ENT> <--sign> <$MOCK_CSC> <$TEST_APP/Contents/Helpers/AgentFlowComputerUse.app>" "helper app signed with helper entitlements"
assert_contains "$SIGN_CMD_LOG" "codesign <--force> <--options> <runtime> <--timestamp> <--entitlements> <$APP_ENT> <--sign> <$MOCK_CSC> <$TEST_APP>" "main app signed with app entitlements"
LINE_AF="$(grep -n "codesign <--force> .* <$TEST_APP/Contents/Resources/bin/af>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"
LINE_SERVER="$(grep -n "codesign <--force> .* <$TEST_APP/Contents/Resources/bin/af-desk-server>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"
LINE_HELPER="$(grep -n "codesign <--force> .* <$TEST_APP/Contents/Helpers/AgentFlowComputerUse.app>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"
LINE_APP="$(grep -n "codesign <--force> .* <$TEST_APP>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"
if [ -z "$LINE_AF" ] || [ -z "$LINE_SERVER" ] || [ -z "$LINE_HELPER" ] || [ -z "$LINE_APP" ]; then
  printf 'FAIL: missing inside-out signing step\n%s\n' "$SIGN_CMD_LOG" >&2
  exit 1
fi
if ! [ "$LINE_AF" -lt "$LINE_HELPER" ] || ! [ "$LINE_SERVER" -lt "$LINE_HELPER" ] || ! [ "$LINE_HELPER" -lt "$LINE_APP" ]; then
  printf 'FAIL: inside-out signing order violated (af=%s server=%s helper=%s app=%s)\n' "$LINE_AF" "$LINE_SERVER" "$LINE_HELPER" "$LINE_APP" >&2
  exit 1
fi
assert_not_contains "$RUN_ALL" "LEAK_TEST_SECRET_8821" "codesign stdout/stderr env secret is masked"
assert_not_contains "$RUN_ALL" "out_tok_551" "codesign stdout --token value is masked"
assert_not_contains "$RUN_ALL" "cli_secret_551" "codesign stderr --password value is masked"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id --app-entitlements "$APP_ENT" --helper-entitlements "$HELPER_ENT" "$TEST_APP"
assert_eq "$RUN_STATUS" "0" "cross-platform check-mac-signature.sh passes on valid mocked Developer ID bundle"
assert_contains "$RUN_OUT" "PASS: verified 4 Mach-O binaries" "cross-platform check-mac-signature verifies all 4 Mach-O binaries"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_VERIFY_FAIL=1 \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh fails on deep verify failure"
assert_contains "$RUN_ERR" "bundle deep signature verification failed" "deep verify failure diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_VERIFY_FAIL=macho \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh fails on per-Mach-O verify failure"
assert_contains "$RUN_ERR" "Mach-O signature verification failed" "per-Mach-O verify failure diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_DVV_MODE=adhoc \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh rejects ad-hoc in developer-id mode"
assert_contains "$RUN_ERR" "ad-hoc signature is not allowed" "ad-hoc rejection diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_DVV_MODE=no-runtime \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh rejects missing hardened runtime"
assert_contains "$RUN_ERR" "hardened runtime flag missing" "missing runtime diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_DVV_MODE=no-authority \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh rejects non-Developer-ID authority"
assert_contains "$RUN_ERR" "Developer ID Application authority missing" "missing authority diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_DVV_MODE=no-timestamp \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh rejects missing secure timestamp"
assert_contains "$RUN_ERR" "secure timestamp missing" "missing timestamp diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_DVV_MODE=no-timestamp \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id --allow-no-timestamp "$TEST_APP"
assert_eq "$RUN_STATUS" "0" "cross-platform check-mac-signature.sh allows missing timestamp with --allow-no-timestamp in developer-id mode"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode notarized --allow-no-timestamp "$TEST_APP"
assert_eq "$RUN_STATUS" "2" "check-mac-signature.sh forbids --allow-no-timestamp in notarized mode"
assert_contains "$RUN_ERR" "--allow-no-timestamp is forbidden in notarized mode" "notarized no-timestamp error diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_BAD_ENT=1 \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh rejects forbidden denylisted entitlement"
assert_contains "$RUN_ERR" "forbidden entitlement detected" "forbidden entitlement diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_UNAPPROVED_ENT=1 \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh rejects unapproved S31 entitlement"
assert_contains "$RUN_ERR" "unapproved entitlement key com.apple.security.device.camera" "unapproved entitlement diagnostic names key"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_HELPER_APP_EVENTS=1 \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh rejects apple-events on helper"
assert_contains "$RUN_ERR" "unapproved entitlement key com.apple.security.automation.apple-events" "helper unapproved entitlement diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_EMPTY_APP_ENT=1 \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id --app-entitlements "$APP_ENT" "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh fails when main app is missing expected entitlements"
assert_contains "$RUN_ERR" "main app entitlements mismatch" "entitlements mismatch diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_SPCTL_FAIL=1 \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode notarized "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh fails when spctl rejects app"
assert_contains "$RUN_ERR" "spctl Gatekeeper assessment failed" "spctl rejection diagnostic matches"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  FAKE_STAPLER_VALIDATE_FAIL=1 \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode notarized "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "cross-platform check-mac-signature.sh fails when stapler validate fails"
assert_contains "$RUN_ERR" "stapler ticket validation failed" "stapler rejection diagnostic matches"

for forbidden_arg in "-pSECRET_ATTACHED_101" "-k/tmp/key_102.p8" "-dKEYID_103" "-iISSUER_104"; do
  run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
    CSC_NAME="$MOCK_CSC" \
    sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "prof-1" "$forbidden_arg" --dry-run
  assert_eq "$RUN_STATUS" "1" "release-mac.sh rejects attached/short forbidden flag $forbidden_arg"
  assert_not_contains "$RUN_ALL" "SECRET_ATTACHED_101" "release-mac.sh never echoes -p attached payload"
  assert_not_contains "$RUN_ALL" "/tmp/key_102.p8" "release-mac.sh never echoes -k attached payload"
  assert_not_contains "$RUN_ALL" "KEYID_103" "release-mac.sh never echoes -d attached payload"
  assert_not_contains "$RUN_ALL" "ISSUER_104" "release-mac.sh never echoes -i attached payload"

  run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
    CSC_NAME="$MOCK_CSC" \
    sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$TEST_APP" "$forbidden_arg"
  assert_eq "$RUN_STATUS" "1" "sign-macos-app.sh rejects attached/short forbidden flag $forbidden_arg"
  assert_not_contains "$RUN_ALL" "SECRET_ATTACHED_101" "sign-macos-app.sh never echoes -p attached payload"
  assert_not_contains "$RUN_ALL" "/tmp/key_102.p8" "sign-macos-app.sh never echoes -k attached payload"
  assert_not_contains "$RUN_ALL" "KEYID_103" "sign-macos-app.sh never echoes -d attached payload"
  assert_not_contains "$RUN_ALL" "ISSUER_104" "sign-macos-app.sh never echoes -i attached payload"

  run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
    sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$forbidden_arg" "$TEST_APP"
  assert_eq "$RUN_STATUS" "1" "check-mac-signature.sh rejects attached/short forbidden flag $forbidden_arg"
  assert_not_contains "$RUN_ALL" "SECRET_ATTACHED_101" "check-mac-signature.sh never echoes -p attached payload"
  assert_not_contains "$RUN_ALL" "/tmp/key_102.p8" "check-mac-signature.sh never echoes -k attached payload"
  assert_not_contains "$RUN_ALL" "KEYID_103" "check-mac-signature.sh never echoes -d attached payload"
  assert_not_contains "$RUN_ALL" "ISSUER_104" "check-mac-signature.sh never echoes -i attached payload"
done

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile --password "SECRET_AFTER_PROF_105" --dry-run
assert_eq "$RUN_STATUS" "1" "release-mac.sh pre-scan rejects --keychain-profile --password SECRET"
assert_contains "$RUN_ERR" "forbidden credential argument --password" "release-mac.sh pre-scan identifies --password"
assert_not_contains "$RUN_ALL" "SECRET_AFTER_PROF_105" "release-mac.sh never echoes secret after --keychain-profile --password"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/sign-macos-app.sh" --app --password "SECRET_AFTER_APP_106"
assert_eq "$RUN_STATUS" "1" "sign-macos-app.sh pre-scan rejects --app --password SECRET"
assert_not_contains "$RUN_ALL" "SECRET_AFTER_APP_106" "sign-macos-app.sh never echoes secret after --app --password"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode --password "SECRET_AFTER_MODE_107" "$TEST_APP"
assert_eq "$RUN_STATUS" "1" "check-mac-signature.sh pre-scan rejects --mode --password SECRET"
assert_not_contains "$RUN_ALL" "SECRET_AFTER_MODE_107" "check-mac-signature.sh never echoes secret after --mode --password"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "prof-1" "STRAY_POS_SECRET_108" --dry-run
assert_eq "$RUN_STATUS" "2" "release-mac.sh rejects stray positional argument"
assert_not_contains "$RUN_ALL" "STRAY_POS_SECRET_108" "release-mac.sh never echoes stray positional value"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$TEST_APP" "STRAY_POS_SECRET_108"
assert_eq "$RUN_STATUS" "2" "sign-macos-app.sh rejects stray positional argument"
assert_not_contains "$RUN_ALL" "STRAY_POS_SECRET_108" "sign-macos-app.sh never echoes stray positional value"

for script_name in release-mac.sh sign-macos-app.sh check-mac-signature.sh; do
  run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
    CSC_NAME="$MOCK_CSC" \
    sh "$SCRIPT_DIR/$script_name" "-xSHORT_SECRET_109"
  assert_eq "$RUN_STATUS" "2" "$script_name rejects unknown short flag"
  assert_not_contains "$RUN_ALL" "SHORT_SECRET_109" "$script_name never echoes unknown short flag payload"
done

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/release-mac.sh" --bogus=LONG_SECRET_110
assert_eq "$RUN_STATUS" "2" "release-mac.sh rejects unknown long flag with equals"
assert_contains "$RUN_ERR" "Error: unknown argument --bogus" "release-mac.sh prints sanitized unknown long flag"
assert_not_contains "$RUN_ALL" "LONG_SECRET_110" "release-mac.sh never echoes value after equals on unknown long flag"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "prof-1" --dry-run
assert_eq "$RUN_STATUS" "1" "release-mac.sh fails closed without CSC_NAME"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CODESIGN_IDENTITY=- \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "prof-1" --dry-run
assert_eq "$RUN_STATUS" "1" "release-mac.sh rejects ad-hoc CODESIGN_IDENTITY=-"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --dry-run
assert_eq "$RUN_STATUS" "1" "release-mac.sh fails closed without --keychain-profile"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" CSC_KEY_PASSWORD="FORBIDDEN_P12_PW_441" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "prof-1" --dry-run
assert_eq "$RUN_STATUS" "1" "release-mac.sh rejects CSC_KEY_PASSWORD"
assert_not_contains "$RUN_ALL" "FORBIDDEN_P12_PW_441" "release-mac.sh never echoes CSC_KEY_PASSWORD"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "prof-1" --password "FORBIDDEN_CLI_PW_772" --dry-run
assert_eq "$RUN_STATUS" "1" "release-mac.sh rejects --password CLI flag"
assert_not_contains "$RUN_ALL" "FORBIDDEN_CLI_PW_772" "release-mac.sh never echoes forbidden --password value"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "prof-1" --apple-id=leaked-apple@example.invalid --dry-run
assert_eq "$RUN_STATUS" "1" "release-mac.sh rejects --apple-id= CLI flag"
assert_not_contains "$RUN_ALL" "leaked-apple@example.invalid" "release-mac.sh never echoes forbidden --apple-id value"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "prof-1" --p12 "/tmp/secret.p12" --dry-run
assert_eq "$RUN_STATUS" "1" "release-mac.sh rejects --p12 CLI flag"
assert_not_contains "$RUN_ALL" "/tmp/secret.p12" "release-mac.sh never echoes forbidden --p12 path"

run_capture env -i PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "prof-1" --app-entitlements "$TMP_ROOT/nope.entitlements" --dry-run
assert_eq "$RUN_STATUS" "1" "release-mac.sh fails closed on missing entitlements"

: > "$FAKE_LOG"
MOCK_DRY_PROFILE="dry-prof-sentinel-312"
MOCK_DRY_SECRET='dry-s3cr/et&val$1*+[q]'
run_capture env -i \
  PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" \
  FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  APPLE_APP_SPECIFIC_PASSWORD="$MOCK_DRY_SECRET" \
  NOTARY_PASSWORD="dry-notary-secret-312" \
  GH_TOKEN="ghp_drysecret312" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "$MOCK_DRY_PROFILE" --dry-run
assert_eq "$RUN_STATUS" "0" "mocked release-mac.sh --dry-run succeeds"
assert_contains "$RUN_OUT" "DRY-RUN PASS" "mocked dry-run reports DRY-RUN PASS"
assert_contains "$RUN_OUT" "--keychain-profile [REDACTED]" "mocked dry-run masks profile flag"
assert_not_contains "$RUN_ALL" "$MOCK_DRY_PROFILE" "mocked dry-run never leaks profile sentinel"
assert_not_contains "$RUN_ALL" "$MOCK_DRY_SECRET" "mocked dry-run never leaks regex-special password"
assert_not_contains "$RUN_ALL" "dry-notary-secret-312" "mocked dry-run never leaks notary password"
assert_not_contains "$RUN_ALL" "ghp_drysecret312" "mocked dry-run never leaks GH_TOKEN"
if grep -q '^xcrun ' "$FAKE_LOG" || grep -q '^hdiutil ' "$FAKE_LOG"; then
  printf 'FAIL: dry-run must never execute xcrun or hdiutil\n%s\n' "$(cat "$FAKE_LOG")" >&2
  exit 1
fi

: > "$FAKE_LOG"
run_capture env -i \
  PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" \
  FAKE_LOG="$FAKE_LOG" \
  FAKE_CODESIGN_DVV_MODE=adhoc \
  CSC_NAME="$MOCK_CSC" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "$MOCK_DRY_PROFILE" --dry-run
assert_eq "$RUN_STATUS" "1" "mocked release-mac.sh --dry-run rejects ad-hoc bundle when Developer ID CSC_NAME is set"
assert_contains "$RUN_ERR" "ad-hoc signature is not allowed" "mocked dry-run reports ad-hoc rejection"
assert_not_contains "$RUN_ALL" "$MOCK_DRY_PROFILE" "mocked dry-run failure never leaks profile sentinel"

: > "$FAKE_LOG"
MOCK_DMG="$TMP_ROOT/dist/AgentFlow-0.7.14-apple-silicon.dmg"
MOCK_PROFILE="notary-prof-sentinel-904"
MOCK_ENV_SECRET="NOTARY_SECRET_TOKEN_904"
run_capture env -i \
  PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" \
  FAKE_LOG="$FAKE_LOG" \
  FAKE_NOTARY_STATUS="Invalid" \
  CSC_NAME="$MOCK_CSC" \
  NOTARY_PASSWORD="$MOCK_ENV_SECRET" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "$MOCK_PROFILE" --dmg "$MOCK_DMG"
assert_eq "$RUN_STATUS" "1" "release-mac.sh fails closed when app notarytool returns status: Invalid with exit 0"
assert_contains "$RUN_ERR" "status: Accepted" "notarization rejection explains missing Accepted status"
assert_contains "$RUN_ERR" "xcrun notarytool log mock-notary-id-777 --keychain-profile <profile>" "notarization rejection prints notarytool log guidance"
assert_not_contains "$RUN_ALL" "$MOCK_PROFILE" "notarization rejection never leaks keychain profile"
if grep -q '^xcrun <stapler>' "$FAKE_LOG"; then
  printf 'FAIL: stapler must never run after notarytool status: Invalid\n%s\n' "$(cat "$FAKE_LOG")" >&2
  exit 1
fi

: > "$FAKE_LOG"
run_capture env -i \
  PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" \
  FAKE_LOG="$FAKE_LOG" \
  FAKE_NOTARY_DMG_STATUS="Invalid" \
  CSC_NAME="$MOCK_CSC" \
  NOTARY_PASSWORD="$MOCK_ENV_SECRET" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "$MOCK_PROFILE" --dmg "$MOCK_DMG"
assert_eq "$RUN_STATUS" "1" "release-mac.sh fails closed when dmg notarytool returns status: Invalid with exit 0"
assert_contains "$RUN_ERR" "xcrun notarytool log mock-notary-id-777 --keychain-profile <profile>" "dmg notarization rejection prints notarytool log guidance"
assert_not_contains "$RUN_ALL" "$MOCK_PROFILE" "dmg notarization rejection never leaks keychain profile"
if grep -q "xcrun <stapler> <staple> <$MOCK_DMG>" "$FAKE_LOG"; then
  printf 'FAIL: dmg stapler must never run after dmg notarytool status: Invalid\n%s\n' "$(cat "$FAKE_LOG")" >&2
  exit 1
fi

: > "$FAKE_LOG"
run_capture env -i \
  PATH="$FAKE_BIN:$SAFE_TOOLS:/bin" \
  FAKE_LOG="$FAKE_LOG" \
  CSC_NAME="$MOCK_CSC" \
  NOTARY_PASSWORD="$MOCK_ENV_SECRET" \
  FAKE_XCRUN_LEAK_STDERR="trace profile $MOCK_PROFILE env $MOCK_ENV_SECRET --password leak_in_stderr" \
  sh "$SCRIPT_DIR/release-mac.sh" --app "$TEST_APP" --keychain-profile "$MOCK_PROFILE" --dmg "$MOCK_DMG"
assert_eq "$RUN_STATUS" "0" "full simulated RL-1 and RL-2 pipeline succeeds"
assert_contains "$RUN_OUT" "RELEASE PASS" "release-mac.sh reports RELEASE PASS"
assert_not_contains "$RUN_ALL" "$MOCK_PROFILE" "profile name never leaks in release logs"
assert_not_contains "$RUN_ALL" "$MOCK_ENV_SECRET" "env secret never leaks in release logs"
assert_not_contains "$RUN_ALL" "leak_in_stderr" "stderr --password value never leaks in release logs"

if [ ! -f "$MOCK_DMG" ] || [ ! -f "$MOCK_DMG.sha256" ]; then
  printf 'FAIL: expected %s and %s to be created\n' "$MOCK_DMG" "$MOCK_DMG.sha256" >&2
  exit 1
fi

PIPE_LOG="$(cat "$FAKE_LOG")"
LINE_APP_SUBMIT="$(grep -n "xcrun <notarytool> <submit> <.*AgentFlow-notarize.zip>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"
LINE_APP_STAPLE="$(grep -n "xcrun <stapler> <staple> <$TEST_APP>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"
LINE_DMG_CREATE="$(grep -n "hdiutil <create>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"
LINE_DMG_SIGN="$(grep -n "codesign <--force> <--timestamp> <--sign> <$MOCK_CSC> <$MOCK_DMG>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"
LINE_DMG_SUBMIT="$(grep -n "xcrun <notarytool> <submit> <$MOCK_DMG>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"
LINE_DMG_STAPLE="$(grep -n "xcrun <stapler> <staple> <$MOCK_DMG>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"
LINE_SHASUM="$(grep -n "shasum <-a> <256>" "$FAKE_LOG" | head -n 1 | cut -d: -f1)"

if [ -z "$LINE_APP_SUBMIT" ] || [ -z "$LINE_APP_STAPLE" ] || [ -z "$LINE_DMG_CREATE" ] \
  || [ -z "$LINE_DMG_SIGN" ] || [ -z "$LINE_DMG_SUBMIT" ] || [ -z "$LINE_DMG_STAPLE" ] || [ -z "$LINE_SHASUM" ]; then
  printf 'FAIL: missing expected RL-1/RL-2 pipeline step\n%s\n' "$PIPE_LOG" >&2
  exit 1
fi

if ! [ "$LINE_APP_SUBMIT" -lt "$LINE_APP_STAPLE" ] \
  || ! [ "$LINE_APP_STAPLE" -lt "$LINE_DMG_CREATE" ] \
  || ! [ "$LINE_DMG_CREATE" -lt "$LINE_DMG_SIGN" ] \
  || ! [ "$LINE_DMG_SIGN" -lt "$LINE_DMG_SUBMIT" ] \
  || ! [ "$LINE_DMG_SUBMIT" -lt "$LINE_DMG_STAPLE" ] \
  || ! [ "$LINE_DMG_STAPLE" -lt "$LINE_SHASUM" ]; then
  printf 'FAIL: RL-1/RL-2 pipeline order violated (%s < %s < %s < %s < %s < %s < %s)\n' \
    "$LINE_APP_SUBMIT" "$LINE_APP_STAPLE" "$LINE_DMG_CREATE" "$LINE_DMG_SIGN" "$LINE_DMG_SUBMIT" "$LINE_DMG_STAPLE" "$LINE_SHASUM" >&2
  exit 1
fi

printf 'PASS: all macOS signing, masking, entitlements, and release-mac checks passed\n'
