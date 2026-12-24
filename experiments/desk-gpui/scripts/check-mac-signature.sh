#!/usr/bin/env sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
. "$SCRIPT_DIR/codesign-identity.sh"

MODE="developer-id"
ALLOW_NO_TIMESTAMP=0
COPIED_AF=""
APP_PATH=""
APP_ENTITLEMENTS=""
HELPER_ENTITLEMENTS=""

usage() {
  printf '%s\n' "Usage: sh check-mac-signature.sh [--mode adhoc|developer-id|notarized] [--allow-no-timestamp] [--copied-af <path>] [--app-entitlements <plist>] [--helper-entitlements <plist>] <AgentFlow.app>"
}

AF_FORBIDDEN_CLI_HINT=""
reject_forbidden_credential_cli_args "$@" || exit 1

while [ "$#" -gt 0 ]; do
  case "$1" in
    --mode)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        printf '%s\n' "Error: --mode requires one of adhoc, developer-id, notarized" >&2
        exit 2
      fi
      MODE="$2"
      shift 2
      ;;
    --allow-no-timestamp)
      ALLOW_NO_TIMESTAMP=1
      shift
      ;;
    --copied-af)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        printf '%s\n' "Error: --copied-af requires a file path" >&2
        exit 2
      fi
      COPIED_AF="$2"
      shift 2
      ;;
    --app-entitlements)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        printf '%s\n' "Error: --app-entitlements requires a plist path" >&2
        exit 2
      fi
      APP_ENTITLEMENTS="$2"
      shift 2
      ;;
    --helper-entitlements)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        printf '%s\n' "Error: --helper-entitlements requires a plist path" >&2
        exit 2
      fi
      HELPER_ENTITLEMENTS="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      print_unknown_cli_arg_error "$1"
      exit 2
      ;;
    *)
      if [ -n "$APP_PATH" ]; then
        printf '%s\n' "Error: expected exactly one .app bundle path" >&2
        exit 2
      fi
      APP_PATH="$1"
      shift
      ;;
  esac
done

case "$MODE" in
  adhoc|developer-id|notarized)
    ;;
  *)
    printf 'Error: unsupported --mode %s (expected adhoc, developer-id, or notarized)\n' "$MODE" >&2
    exit 2
    ;;
esac

if [ "$MODE" = "notarized" ] && [ "$ALLOW_NO_TIMESTAMP" -eq 1 ]; then
  printf '%s\n' "Error: --allow-no-timestamp is forbidden in notarized mode" >&2
  exit 2
fi

if [ -z "$APP_PATH" ]; then
  printf '%s\n' "Error: missing .app bundle path" >&2
  usage >&2
  exit 2
fi

APP_PATH_NORM="${APP_PATH%/}"
if [ -z "$APP_PATH_NORM" ]; then
  APP_PATH_NORM="/"
fi

if [ ! -d "$APP_PATH_NORM" ] || [ ! -f "$APP_PATH_NORM/Contents/Info.plist" ] || [ ! -d "$APP_PATH_NORM/Contents/MacOS" ]; then
  printf 'Error: invalid macOS app bundle: %s\n' "$APP_PATH" >&2
  exit 1
fi

for required_cmd in codesign file find sort mktemp grep; do
  if ! command -v "$required_cmd" >/dev/null 2>&1; then
    printf 'Error: required tool not found: %s\n' "$required_cmd" >&2
    exit 1
  fi
done

if [ "$MODE" = "notarized" ]; then
  for required_cmd in spctl xcrun; do
    if ! command -v "$required_cmd" >/dev/null 2>&1; then
      printf 'Error: required tool for notarized verification not found: %s\n' "$required_cmd" >&2
      exit 1
    fi
  done
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-check-sig.XXXXXX")"
chmod 700 "$TMP_DIR" 2>/dev/null || true
AF_SIGN_TMP_DIR="$TMP_DIR"
trap 'rm -rf "$TMP_DIR"' EXIT
trap 'rm -rf "$TMP_DIR"; exit 130' INT
trap 'rm -rf "$TMP_DIR"; exit 143' TERM

EXPECTED_APP_ENT_KEYS=""
if [ -n "$APP_ENTITLEMENTS" ]; then
  validate_entitlements_plist "$APP_ENTITLEMENTS" app || exit 1
  EXPECTED_APP_ENT_KEYS="$(extract_plist_keys "$APP_ENTITLEMENTS")" || exit 1
fi

EXPECTED_HELPER_ENT_KEYS=""
if [ -n "$HELPER_ENTITLEMENTS" ]; then
  validate_entitlements_plist "$HELPER_ENTITLEMENTS" helper || exit 1
  EXPECTED_HELPER_ENT_KEYS="$(extract_plist_keys "$HELPER_ENTITLEMENTS")" || exit 1
fi

read_bundle_executable() {
  plist_file="$1"
  awk_bin="$(find_awk_bin)" || return 1
  "$awk_bin" '
    /<key>CFBundleExecutable<\/key>/ { found = 1; next }
    found && /<string>/ {
      line = $0
      sub(/^.*<string>/, "", line)
      sub(/<\/string>.*$/, "", line)
      print line
      exit
    }
  ' "$plist_file"
}

MAIN_EXECUTABLE="$(read_bundle_executable "$APP_PATH_NORM/Contents/Info.plist" || true)"
if [ -z "$MAIN_EXECUTABLE" ]; then
  printf 'Error: CFBundleExecutable missing in %s/Contents/Info.plist\n' "$APP_PATH_NORM" >&2
  exit 1
fi

MAIN_EXE_VERIFIED=0
HELPER_EXE_VERIFIED=0

verify_macho_file() {
  macho_path="$1"
  if ! run_masked codesign --verify --strict "$macho_path"; then
    printf 'Error: Mach-O signature verification failed: %s\n' "$macho_path" >&2
    return 1
  fi
  info_file="$TMP_DIR/dvv.txt"
  ent_file="$TMP_DIR/ent.xml"
  if ! codesign -dvv "$macho_path" >"$info_file" 2>&1; then
    mask_sensitive_text < "$info_file" >&2 || true
    printf 'Error: failed to inspect signature details for %s\n' "$macho_path" >&2
    return 1
  fi
  if [ "$MODE" = "developer-id" ] || [ "$MODE" = "notarized" ]; then
    if grep -Eq '(^Signature=adhoc|flags=.*adhoc)' "$info_file"; then
      printf 'Error: ad-hoc signature is not allowed in %s mode: %s\n' "$MODE" "$macho_path" >&2
      return 1
    fi
    if ! grep -Eq '^CodeDirectory.*runtime' "$info_file"; then
      printf 'Error: hardened runtime flag missing on %s\n' "$macho_path" >&2
      return 1
    fi
    if ! grep -Eq '^Authority=Developer ID Application:' "$info_file"; then
      printf 'Error: Developer ID Application authority missing on %s\n' "$macho_path" >&2
      return 1
    fi
    if [ "$ALLOW_NO_TIMESTAMP" -eq 0 ] && ! grep -Eq '^Timestamp=' "$info_file"; then
      printf 'Error: secure timestamp missing on %s\n' "$macho_path" >&2
      return 1
    fi
  fi
  : > "$ent_file"
  ent_err="$TMP_DIR/ent.err"
  if ! codesign -d --entitlements - --xml "$macho_path" >"$ent_file" 2>"$ent_err"; then
    mask_sensitive_text < "$ent_err" >&2 || true
    printf 'Error: failed to inspect entitlements for %s\n' "$macho_path" >&2
    return 1
  fi
  if [ -s "$ent_file" ] && grep -Eq "$FORBIDDEN_ENTITLEMENTS_REGEX" "$ent_file"; then
    printf 'Error: forbidden entitlement detected on %s\n' "$macho_path" >&2
    return 1
  fi
  macho_role="binary"
  if [ "$macho_path" = "$APP_PATH_NORM/Contents/MacOS/$MAIN_EXECUTABLE" ]; then
    macho_role="app"
    MAIN_EXE_VERIFIED=1
  else
    case "$macho_path" in
      "$APP_PATH_NORM/Contents/Resources/bin/af-dictation")
        macho_role="dictation"
        ;;
      "$APP_PATH_NORM/Contents/Helpers/AgentFlowComputerUse.app/"*)
        macho_role="helper"
        HELPER_EXE_VERIFIED=1
        ;;
    esac
  fi
  actual_ent_keys=""
  if [ -s "$ent_file" ]; then
    actual_ent_keys="$(extract_plist_keys "$ent_file")" || return 1
  fi
  if [ -n "$actual_ent_keys" ]; then
    while IFS= read -r ent_key; do
      [ -z "$ent_key" ] && continue
      if ! is_approved_s31_entitlement_key "$macho_role" "$ent_key"; then
        printf 'Error: unapproved entitlement key %s on %s (role=%s)\n' "$ent_key" "$macho_path" "$macho_role" >&2
        return 1
      fi
    done <<EOF
$actual_ent_keys
EOF
  fi
  if [ "$macho_role" = "dictation" ] && ! dictation_entitlements_valid "$ent_file"; then
    printf 'Error: dictation entitlements mismatch on %s\n' "$macho_path" >&2
    return 1
  fi
  if [ "$macho_role" = "app" ] && [ -n "$APP_ENTITLEMENTS" ]; then
    if [ "$actual_ent_keys" != "$EXPECTED_APP_ENT_KEYS" ]; then
      printf 'Error: main app entitlements mismatch on %s (expected keys from %s)\n' "$macho_path" "$APP_ENTITLEMENTS" >&2
      return 1
    fi
  fi
  if [ "$macho_role" = "helper" ] && [ -n "$HELPER_ENTITLEMENTS" ]; then
    if [ "$actual_ent_keys" != "$EXPECTED_HELPER_ENT_KEYS" ]; then
      printf 'Error: helper entitlements mismatch on %s (expected keys from %s)\n' "$macho_path" "$HELPER_ENTITLEMENTS" >&2
      return 1
    fi
  fi
  return 0
}

if ! run_masked codesign --verify --deep --strict --verbose=2 "$APP_PATH_NORM"; then
  printf 'Error: bundle deep signature verification failed: %s\n' "$APP_PATH" >&2
  exit 1
fi

if [ -n "$(find "$APP_PATH_NORM" \( -iname '*.py' -o -iname '*.pyc' \))" ]; then
  printf 'Error: Python files are not allowed inside the app bundle (ADR-0019): %s\n' "$APP_PATH" >&2
  exit 1
fi

FILE_LIST="$TMP_DIR/files.txt"
find "$APP_PATH_NORM" -type f | sort > "$FILE_LIST"

MACHO_COUNT=0
while IFS= read -r candidate_file; do
  if [ -L "$candidate_file" ]; then
    continue
  fi
  file_desc="$(file -b "$candidate_file" 2>/dev/null || true)"
  case "$file_desc" in
    *Mach-O*)
      MACHO_COUNT=$((MACHO_COUNT + 1))
      verify_macho_file "$candidate_file" || exit 1
      ;;
  esac
done < "$FILE_LIST"

if [ "$MACHO_COUNT" -eq 0 ]; then
  printf 'Error: no Mach-O binaries found inside %s\n' "$APP_PATH" >&2
  exit 1
fi

if [ -n "$APP_ENTITLEMENTS" ] && [ "$MAIN_EXE_VERIFIED" -eq 0 ]; then
  printf 'Error: main app executable not found or not Mach-O: %s/Contents/MacOS/%s\n' "$APP_PATH_NORM" "$MAIN_EXECUTABLE" >&2
  exit 1
fi

if [ -n "$HELPER_ENTITLEMENTS" ] && [ -d "$APP_PATH_NORM/Contents/Helpers/AgentFlowComputerUse.app" ] && [ "$HELPER_EXE_VERIFIED" -eq 0 ]; then
  printf 'Error: helper executable not found or not Mach-O inside %s/Contents/Helpers/AgentFlowComputerUse.app\n' "$APP_PATH_NORM" >&2
  exit 1
fi

if [ "$MODE" = "notarized" ]; then
  run_masked spctl --assess --type execute --verbose=4 "$APP_PATH_NORM" || {
    printf 'Error: spctl Gatekeeper assessment failed for %s\n' "$APP_PATH" >&2
    exit 1
  }
  run_masked xcrun stapler validate "$APP_PATH_NORM" || {
    printf 'Error: stapler ticket validation failed for %s\n' "$APP_PATH" >&2
    exit 1
  }
fi

if [ -n "$COPIED_AF" ]; then
  if [ -L "$COPIED_AF" ] || [ ! -f "$COPIED_AF" ]; then
    printf 'Error: --copied-af must be an existing regular file: %s\n' "$COPIED_AF" >&2
    exit 1
  fi
  copied_desc="$(file -b "$COPIED_AF" 2>/dev/null || true)"
  case "$copied_desc" in
    *Mach-O*) ;;
    *)
      printf 'Error: --copied-af is not a Mach-O executable: %s\n' "$COPIED_AF" >&2
      exit 1
      ;;
  esac
  verify_macho_file "$COPIED_AF" || exit 1
fi

printf 'PASS: verified %s Mach-O binaries in %s (mode=%s)\n' "$MACHO_COUNT" "$APP_PATH" "$MODE" | mask_sensitive_text
