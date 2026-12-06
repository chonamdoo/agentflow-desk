#!/usr/bin/env sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT_DIR="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
. "$SCRIPT_DIR/codesign-identity.sh"

APP_PATH=""
KEYCHAIN_PROFILE=""
DMG_PATH=""
DRY_RUN=0
if [ "${APP_ENTITLEMENTS+set}" != "set" ]; then
  APP_ENTITLEMENTS="$ROOT_DIR/signing/AgentFlow.entitlements"
fi
if [ "${HELPER_ENTITLEMENTS+set}" != "set" ]; then
  HELPER_ENTITLEMENTS="$ROOT_DIR/signing/AgentFlowComputerUse.entitlements"
fi

usage() {
  printf '%s\n' "Usage: CSC_NAME=\"Developer ID Application: <Name> (<TeamID>)\" sh release-mac.sh --app <AgentFlow.app> --keychain-profile <profile> [--dmg <output.dmg>] [--app-entitlements <plist>] [--helper-entitlements <plist>] [--dry-run]"
}

while [ "$#" -gt 0 ]; do
  if is_forbidden_credential_cli_flag "$1"; then
    flag_name="${1%%=*}"
    printf 'Error: forbidden credential argument %s; store credentials with xcrun notarytool store-credentials and pass --keychain-profile only\n' "$flag_name" >&2
    exit 1
  fi
  case "$1" in
    --app)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        printf '%s\n' "Error: --app requires a path to AgentFlow.app" >&2
        exit 2
      fi
      APP_PATH="$2"
      shift 2
      ;;
    --keychain-profile)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        printf '%s\n' "Error: --keychain-profile requires a non-empty keychain profile name" >&2
        exit 2
      fi
      KEYCHAIN_PROFILE="$2"
      shift 2
      ;;
    --dmg)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        printf '%s\n' "Error: --dmg requires an output .dmg path" >&2
        exit 2
      fi
      DMG_PATH="$2"
      shift 2
      ;;
    --app-entitlements)
      if [ "$#" -lt 2 ]; then
        printf '%s\n' "Error: --app-entitlements requires a plist path" >&2
        exit 2
      fi
      APP_ENTITLEMENTS="$2"
      shift 2
      ;;
    --helper-entitlements)
      if [ "$#" -lt 2 ]; then
        printf '%s\n' "Error: --helper-entitlements requires a plist path" >&2
        exit 2
      fi
      HELPER_ENTITLEMENTS="$2"
      shift 2
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'Error: unknown argument %s\n' "${1%%=*}" >&2
      exit 2
      ;;
  esac
done

resolve_release_codesign_identity || exit 1

if [ -z "$KEYCHAIN_PROFILE" ]; then
  printf '%s\n' "Error: --keychain-profile is required" >&2
  exit 1
fi
case "$KEYCHAIN_PROFILE" in
  -*|*[[:space:]]*|*.p12*|*.pfx*|*/*)
    printf '%s\n' "Error: --keychain-profile must be a macOS keychain profile name, not a flag, whitespace, or file path" >&2
    exit 1
    ;;
esac

AF_SIGN_REDACT_PROFILE="$KEYCHAIN_PROFILE"
export AF_SIGN_REDACT_PROFILE

if [ -z "$APP_PATH" ]; then
  printf '%s\n' "Error: --app is required" >&2
  exit 1
fi
case "$APP_PATH" in
  *.p12|*.pfx|*.P12|*.PFX)
    printf '%s\n' "Error: --app must point to an .app bundle, not a .p12/.pfx file" >&2
    exit 1
    ;;
esac
if [ ! -d "$APP_PATH" ] || [ ! -f "$APP_PATH/Contents/Info.plist" ] || [ ! -d "$APP_PATH/Contents/MacOS" ]; then
  printf 'Error: invalid macOS app bundle: %s\n' "$APP_PATH" >&2
  exit 1
fi

validate_entitlements_plist "$APP_ENTITLEMENTS" || exit 1
if [ -d "$APP_PATH/Contents/Helpers/AgentFlowComputerUse.app" ]; then
  validate_entitlements_plist "$HELPER_ENTITLEMENTS" || exit 1
fi

read_bundle_version() {
  plist_file="$1"
  awk_bin="$(find_awk_bin)" || return 1
  "$awk_bin" '
    /<key>CFBundleShortVersionString<\/key>/ { found = 1; next }
    found && /<string>/ {
      line = $0
      sub(/^.*<string>/, "", line)
      sub(/<\/string>.*$/, "", line)
      print line
      exit
    }
  ' "$plist_file"
}

if [ -z "$DMG_PATH" ]; then
  APP_VERSION="$(read_bundle_version "$APP_PATH/Contents/Info.plist" || true)"
  if [ -z "$APP_VERSION" ]; then
    APP_VERSION="0.0.0"
  fi
  DMG_ARCH="apple-silicon"
  if [ "$(uname -m)" = "x86_64" ]; then
    DMG_ARCH="x64"
  fi
  DMG_PATH="$(dirname -- "$APP_PATH")/AgentFlow-${APP_VERSION}-${DMG_ARCH}.dmg"
fi

case "$DMG_PATH" in
  *.dmg) ;;
  *)
    printf 'Error: --dmg output path must end with .dmg: %s\n' "$DMG_PATH" >&2
    exit 1
    ;;
esac

printf 'Release signing identity: %s\n' "$CODESIGN_IDENTITY_LABEL" | mask_sensitive_text
printf 'Release target app: %s\n' "$APP_PATH" | mask_sensitive_text
printf 'Release output dmg: %s\n' "$DMG_PATH" | mask_sensitive_text

if [ "$DRY_RUN" -eq 1 ]; then
  sh "$SCRIPT_DIR/check-mac-signature.sh" --mode adhoc "$APP_PATH" || exit 1
  APP_BASENAME="$(basename -- "$APP_PATH")"
  printf '[dry-run] RL-1 verify: %s\n' "$(format_masked_command sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$APP_PATH")"
  printf '[dry-run] RL-1 archive: %s\n' "$(format_masked_command ditto -c -k --keepParent "$APP_PATH" "<tmp>/AgentFlow-notarize.zip")"
  printf '[dry-run] RL-1 notarize: %s\n' "$(format_masked_command xcrun notarytool submit "<tmp>/AgentFlow-notarize.zip" --keychain-profile "$KEYCHAIN_PROFILE" --wait)"
  printf '[dry-run] RL-1 staple: %s\n' "$(format_masked_command xcrun stapler staple "$APP_PATH")"
  printf '[dry-run] RL-1 validate: %s\n' "$(format_masked_command xcrun stapler validate "$APP_PATH")"
  printf '[dry-run] RL-1 notarized-check: %s\n' "$(format_masked_command sh "$SCRIPT_DIR/check-mac-signature.sh" --mode notarized "$APP_PATH")"
  printf '[dry-run] RL-2 stage: %s\n' "$(format_masked_command ditto "$APP_PATH" "<tmp>/dmg-stage/$APP_BASENAME")"
  printf '[dry-run] RL-2 dmg-create: %s\n' "$(format_masked_command hdiutil create -volname AgentFlow -srcfolder "<tmp>/dmg-stage" -ov -format UDZO "$DMG_PATH")"
  printf '[dry-run] RL-2 dmg-sign: %s\n' "$(format_masked_command codesign --force --timestamp --sign "$CODESIGN_IDENTITY" "$DMG_PATH")"
  printf '[dry-run] RL-2 dmg-verify: %s\n' "$(format_masked_command codesign --verify --verbose=2 "$DMG_PATH")"
  printf '[dry-run] RL-2 dmg-notarize: %s\n' "$(format_masked_command xcrun notarytool submit "$DMG_PATH" --keychain-profile "$KEYCHAIN_PROFILE" --wait)"
  printf '[dry-run] RL-2 dmg-staple: %s\n' "$(format_masked_command xcrun stapler staple "$DMG_PATH")"
  printf '[dry-run] RL-2 dmg-validate: %s\n' "$(format_masked_command xcrun stapler validate "$DMG_PATH")"
  printf '[dry-run] RL-2 checksum: %s\n' "$(format_masked_command shasum -a 256 "$(basename -- "$DMG_PATH")")"
  printf '%s\n' "DRY-RUN PASS: release preflight succeeded without submitting to Apple notary service" | mask_sensitive_text
  exit 0
fi

for required_cmd in codesign ditto hdiutil xcrun shasum spctl mktemp; do
  if ! command -v "$required_cmd" >/dev/null 2>&1; then
    printf 'Error: required release tool not found: %s\n' "$required_cmd" >&2
    exit 1
  fi
done

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-release-mac.XXXXXX")"
trap 'rm -rf "$WORK_DIR"' EXIT

sh "$SCRIPT_DIR/check-mac-signature.sh" --mode developer-id "$APP_PATH" || exit 1

APP_ZIP="$WORK_DIR/AgentFlow-notarize.zip"
printf 'RL-1 archiving: %s\n' "$(format_masked_command ditto -c -k --keepParent "$APP_PATH" "$APP_ZIP")"
run_masked ditto -c -k --keepParent "$APP_PATH" "$APP_ZIP" || exit 1

printf 'RL-1 submitting app: %s\n' "$(format_masked_command xcrun notarytool submit "$APP_ZIP" --keychain-profile "$KEYCHAIN_PROFILE" --wait)"
run_masked xcrun notarytool submit "$APP_ZIP" --keychain-profile "$KEYCHAIN_PROFILE" --wait || exit 1

printf 'RL-1 stapling app: %s\n' "$(format_masked_command xcrun stapler staple "$APP_PATH")"
run_masked xcrun stapler staple "$APP_PATH" || exit 1
run_masked xcrun stapler validate "$APP_PATH" || exit 1
sh "$SCRIPT_DIR/check-mac-signature.sh" --mode notarized "$APP_PATH" || exit 1

DMG_STAGE_DIR="$WORK_DIR/dmg-stage"
mkdir -p "$DMG_STAGE_DIR"
APP_BASENAME="$(basename -- "$APP_PATH")"
run_masked ditto "$APP_PATH" "$DMG_STAGE_DIR/$APP_BASENAME" || exit 1
ln -s /Applications "$DMG_STAGE_DIR/Applications"

DMG_DIR="$(dirname -- "$DMG_PATH")"
DMG_BASE="$(basename -- "$DMG_PATH")"
mkdir -p "$DMG_DIR"
rm -f "$DMG_PATH"

printf 'RL-2 creating dmg: %s\n' "$(format_masked_command hdiutil create -volname AgentFlow -srcfolder "$DMG_STAGE_DIR" -ov -format UDZO "$DMG_PATH")"
run_masked hdiutil create -volname "AgentFlow" -srcfolder "$DMG_STAGE_DIR" -ov -format UDZO "$DMG_PATH" || exit 1

printf 'RL-2 signing dmg: %s\n' "$(format_masked_command codesign --force --timestamp --sign "$CODESIGN_IDENTITY" "$DMG_PATH")"
run_masked codesign --force --timestamp --sign "$CODESIGN_IDENTITY" "$DMG_PATH" || exit 1
run_masked codesign --verify --verbose=2 "$DMG_PATH" || exit 1

printf 'RL-2 submitting dmg: %s\n' "$(format_masked_command xcrun notarytool submit "$DMG_PATH" --keychain-profile "$KEYCHAIN_PROFILE" --wait)"
run_masked xcrun notarytool submit "$DMG_PATH" --keychain-profile "$KEYCHAIN_PROFILE" --wait || exit 1

printf 'RL-2 stapling dmg: %s\n' "$(format_masked_command xcrun stapler staple "$DMG_PATH")"
run_masked xcrun stapler staple "$DMG_PATH" || exit 1
run_masked xcrun stapler validate "$DMG_PATH" || exit 1

SHA_FILE="$DMG_PATH.sha256"
SHA_TMP="$WORK_DIR/dmg.sha256"
(cd "$DMG_DIR" && shasum -a 256 "$DMG_BASE") > "$SHA_TMP"
mv "$SHA_TMP" "$SHA_FILE"
printf 'RELEASE PASS: notarized and stapled %s and %s (sha256: %s)\n' "$APP_PATH" "$DMG_PATH" "$SHA_FILE" | mask_sensitive_text
