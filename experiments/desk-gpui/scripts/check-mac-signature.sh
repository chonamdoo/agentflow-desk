#!/usr/bin/env sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
. "$SCRIPT_DIR/codesign-identity.sh"

MODE="developer-id"
ALLOW_NO_TIMESTAMP=0
COPIED_AF=""
APP_PATH=""

usage() {
  printf '%s\n' "Usage: sh check-mac-signature.sh [--mode adhoc|developer-id|notarized] [--allow-no-timestamp] [--copied-af <path>] <AgentFlow.app>"
}

while [ "$#" -gt 0 ]; do
  if is_forbidden_credential_cli_flag "$1"; then
    flag_name="${1%%=*}"
    printf 'Error: forbidden credential argument %s\n' "$flag_name" >&2
    exit 1
  fi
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
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      printf 'Error: unknown option %s\n' "${1%%=*}" >&2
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

if [ ! -d "$APP_PATH" ] || [ ! -f "$APP_PATH/Contents/Info.plist" ] || [ ! -d "$APP_PATH/Contents/MacOS" ]; then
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
trap 'rm -rf "$TMP_DIR"' EXIT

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
  return 0
}

if ! run_masked codesign --verify --deep --strict --verbose=2 "$APP_PATH"; then
  printf 'Error: bundle deep signature verification failed: %s\n' "$APP_PATH" >&2
  exit 1
fi

FILE_LIST="$TMP_DIR/files.txt"
find "$APP_PATH" -type f | sort > "$FILE_LIST"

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

if [ "$MODE" = "notarized" ]; then
  run_masked spctl --assess --type execute --verbose=4 "$APP_PATH" || {
    printf 'Error: spctl Gatekeeper assessment failed for %s\n' "$APP_PATH" >&2
    exit 1
  }
  run_masked xcrun stapler validate "$APP_PATH" || {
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
