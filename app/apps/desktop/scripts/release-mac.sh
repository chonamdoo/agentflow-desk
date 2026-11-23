#!/bin/sh
set -eu

dry_run=0
profile=""

usage() {
  printf '%s\n' "Usage: sh apps/desktop/scripts/release-mac.sh [--dry-run] <keychain-profile> <artifact> [artifact ...]" >&2
}

reject_credentials() {
  printf '%s\n' "error: release-mac.sh does not accept credentials as arguments; store them with 'xcrun notarytool store-credentials' and pass only a keychain profile name" >&2
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      dry_run=1
      shift
      ;;
    --help|-h)
      usage
      exit 0
      ;;
    --apple-id|--apple-id=*|--password|--password=*|-p|--team-id|--team-id=*|--key|--key=*|--key-id|--key-id=*|--issuer|--issuer=*|--p12|--p12=*|--csc-link|--csc-link=*|--csc-key-password|--csc-key-password=*|--token|--token=*)
      reject_credentials
      ;;
    --)
      shift
      break
      ;;
    -*)
      printf '%s\n' "error: unknown option: ${1%%=*}" >&2
      usage
      exit 2
      ;;
    *)
      break
      ;;
  esac
done

if [ "$#" -lt 2 ]; then
  usage
  exit 2
fi

profile="$1"
shift

case "$profile" in
  ""|-*)
    printf '%s\n' "error: invalid keychain profile name" >&2
    exit 2
    ;;
esac

if ! printf '%s' "$profile" | grep -Eq '^[A-Za-z0-9._:@+-]+$'; then
  printf '%s\n' "error: keychain profile name contains unsupported characters" >&2
  exit 2
fi

artifact_count=0
for arg in "$@"; do
  case "$arg" in
    --apple-id|--apple-id=*|--password|--password=*|-p|--team-id|--team-id=*|--key|--key=*|--key-id|--key-id=*|--issuer|--issuer=*|--p12|--p12=*|--csc-link|--csc-link=*|--csc-key-password|--csc-key-password=*|--token|--token=*)
      reject_credentials
      ;;
    --dry-run)
      dry_run=1
      continue
      ;;
    -*)
      printf '%s\n' "error: unknown option: ${arg%%=*}" >&2
      usage
      exit 2
      ;;
  esac
  if [ ! -f "$arg" ]; then
    printf '%s\n' "error: artifact file not found: $arg" >&2
    exit 2
  fi
  case "$arg" in
    *.dmg|*.zip|*.pkg)
      ;;
    *)
      printf '%s\n' "error: unsupported artifact extension (expected .dmg, .zip, or .pkg): $arg" >&2
      exit 2
      ;;
  esac
  artifact_count=$((artifact_count + 1))
done

if [ "$artifact_count" -eq 0 ]; then
  usage
  exit 2
fi

xcrun_bin="${AFDESK_XCRUN_BIN:-xcrun}"
if [ "$dry_run" -eq 0 ] && ! command -v "$xcrun_bin" > /dev/null 2>&1; then
  printf '%s\n' "error: xcrun is required for macOS notarization and stapling" >&2
  exit 1
fi

run_xcrun() {
  env \
    -u CSC_LINK \
    -u CSC_KEY_PASSWORD \
    -u CSC_NAME \
    -u APPLE_ID \
    -u APPLE_APP_SPECIFIC_PASSWORD \
    -u APPLE_TEAM_ID \
    -u NOTARY_PASSWORD \
    -u KEYCHAIN_PASSWORD \
    -u AC_PASSWORD \
    -u GITHUB_TOKEN \
    -u GH_TOKEN \
    "$xcrun_bin" "$@"
}

for artifact in "$@"; do
  if [ "$artifact" = "--dry-run" ]; then
    continue
  fi
  if [ "$dry_run" -eq 1 ]; then
    printf '%s\n' "[dry-run] xcrun notarytool submit $artifact --keychain-profile $profile --wait"
  else
    printf '%s\n' "Submitting $artifact for notarization with keychain profile $profile..."
    run_xcrun notarytool submit "$artifact" --keychain-profile "$profile" --wait
  fi

  case "$artifact" in
    *.dmg|*.pkg)
      if [ "$dry_run" -eq 1 ]; then
        printf '%s\n' "[dry-run] xcrun stapler staple $artifact"
        printf '%s\n' "[dry-run] xcrun stapler validate $artifact"
      else
        printf '%s\n' "Stapling notarization ticket to $artifact..."
        run_xcrun stapler staple "$artifact"
        printf '%s\n' "Validating stapled ticket on $artifact..."
        run_xcrun stapler validate "$artifact"
      fi
      ;;
    *.zip)
      if [ "$dry_run" -eq 1 ]; then
        printf '%s\n' "[dry-run] skipping stapler for .zip artifact: $artifact"
      else
        printf '%s\n' "Skipping stapler for .zip artifact: $artifact"
      fi
      ;;
  esac
done
