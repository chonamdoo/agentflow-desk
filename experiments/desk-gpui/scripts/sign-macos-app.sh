#!/usr/bin/env sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT_DIR="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
. "$SCRIPT_DIR/codesign-identity.sh"

APP_DIR="$ROOT_DIR/dist/AgentFlow.app"
if [ "${APP_ENTITLEMENTS+set}" != "set" ]; then
  APP_ENTITLEMENTS="$ROOT_DIR/signing/AgentFlow.entitlements"
fi
if [ "${HELPER_ENTITLEMENTS+set}" != "set" ]; then
  HELPER_ENTITLEMENTS="$ROOT_DIR/signing/AgentFlowComputerUse.entitlements"
fi
REQUIRE_DEV_ID="${SIGN_REQUIRE_DEVELOPER_ID:-0}"

usage() {
  printf '%s\n' "Usage: sh sign-macos-app.sh [--app <AgentFlow.app>] [--app-entitlements <plist>] [--helper-entitlements <plist>] [--require-developer-id]"
}

AF_FORBIDDEN_CLI_HINT="use macOS keychain CSC_NAME only"
reject_forbidden_credential_cli_args "$@" || exit 1

while [ "$#" -gt 0 ]; do
  case "$1" in
    --app)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        printf '%s\n' "Error: --app requires a bundle path" >&2
        exit 2
      fi
      APP_DIR="$2"
      shift 2
      ;;
    --app-entitlements)
      if [ "$#" -lt 2 ]; then
        printf '%s\n' "Error: --app-entitlements requires a path argument" >&2
        exit 2
      fi
      APP_ENTITLEMENTS="$2"
      shift 2
      ;;
    --helper-entitlements)
      if [ "$#" -lt 2 ]; then
        printf '%s\n' "Error: --helper-entitlements requires a path argument" >&2
        exit 2
      fi
      HELPER_ENTITLEMENTS="$2"
      shift 2
      ;;
    --require-developer-id)
      REQUIRE_DEV_ID=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      print_unknown_cli_arg_error "$1"
      exit 2
      ;;
  esac
done

if [ ! -d "$APP_DIR" ] || [ ! -f "$APP_DIR/Contents/Info.plist" ] || [ ! -d "$APP_DIR/Contents/MacOS" ]; then
  printf 'Error: invalid macOS app bundle: %s\n' "$APP_DIR" >&2
  exit 1
fi

if ! command -v codesign >/dev/null 2>&1; then
  printf '%s\n' "Error: codesign tool is not available" >&2
  exit 1
fi

if [ "$REQUIRE_DEV_ID" = "1" ]; then
  resolve_release_codesign_identity || exit 1
else
  resolve_codesign_identity || exit 1
fi

printf 'Code signing identity: %s\n' "$CODESIGN_IDENTITY_LABEL" | mask_sensitive_text

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-sign-app.XXXXXX")"
chmod 700 "$WORK_DIR" 2>/dev/null || true
AF_SIGN_TMP_DIR="$WORK_DIR"
TMP_LIST="$WORK_DIR/sign-bins.txt"
trap 'rm -rf "$WORK_DIR"' EXIT
trap 'rm -rf "$WORK_DIR"; exit 130' INT
trap 'rm -rf "$WORK_DIR"; exit 143' TERM

CONTENTS_DIR="$APP_DIR/Contents"
RESOURCES_DIR="$CONTENTS_DIR/Resources"
HELPER_APP_DIR="$CONTENTS_DIR/Helpers/AgentFlowComputerUse.app"

if [ "$CODESIGN_IDENTITY" != "-" ]; then
  if [ -z "$APP_ENTITLEMENTS" ]; then
    printf '%s\n' "Error: non-adhoc signing requires --app-entitlements (missing entitlements path)" >&2
    exit 1
  fi
  validate_entitlements_plist "$APP_ENTITLEMENTS" app || exit 1
  if [ -d "$HELPER_APP_DIR" ]; then
    if [ -z "$HELPER_ENTITLEMENTS" ]; then
      printf '%s\n' "Error: non-adhoc signing requires --helper-entitlements when AgentFlowComputerUse.app is present" >&2
      exit 1
    fi
    validate_entitlements_plist "$HELPER_ENTITLEMENTS" helper || exit 1
  fi
else
  if [ -n "$APP_ENTITLEMENTS" ]; then
    validate_entitlements_plist "$APP_ENTITLEMENTS" app || exit 1
  fi
  if [ -d "$HELPER_APP_DIR" ] && [ -n "$HELPER_ENTITLEMENTS" ]; then
    validate_entitlements_plist "$HELPER_ENTITLEMENTS" helper || exit 1
  fi
fi

if command -v xattr >/dev/null 2>&1; then
  xattr -cr "$APP_DIR" 2>/dev/null || true
fi

if [ -d "$RESOURCES_DIR/bin" ]; then
  find "$RESOURCES_DIR/bin" -type f | sort > "$TMP_LIST"
  while IFS= read -r bundled_bin; do
    if [ -f "$bundled_bin" ] && [ ! -L "$bundled_bin" ]; then
      CODESIGN_REQUIRE_ENTITLEMENTS=0
      if [ "$bundled_bin" = "$RESOURCES_DIR/bin/af-dictation" ]; then
        codesign_target "$bundled_bin" "$ROOT_DIR/signing/AgentFlowDictation.entitlements" dictation || exit 1
      else
        codesign_target "$bundled_bin" || exit 1
      fi
    fi
  done < "$TMP_LIST"
fi

if [ -f "$CONTENTS_DIR/MacOS/af-notify" ]; then
  CODESIGN_REQUIRE_ENTITLEMENTS=0
  codesign_target "$CONTENTS_DIR/MacOS/af-notify" || exit 1
fi

if [ -d "$CONTENTS_DIR/Frameworks" ]; then
  find "$CONTENTS_DIR/Frameworks" -type f | sort > "$TMP_LIST"
  while IFS= read -r fw_file; do
    if [ -L "$fw_file" ]; then
      continue
    fi
    fw_desc="$(file -b "$fw_file" 2>/dev/null || true)"
    case "$fw_desc" in
      *Mach-O*)
        CODESIGN_REQUIRE_ENTITLEMENTS=0
        codesign_target "$fw_file" || exit 1
        ;;
    esac
  done < "$TMP_LIST"
fi

if [ -d "$HELPER_APP_DIR" ]; then
  if [ "$CODESIGN_IDENTITY" != "-" ]; then
    CODESIGN_REQUIRE_ENTITLEMENTS=1
  else
    CODESIGN_REQUIRE_ENTITLEMENTS=0
  fi
  codesign_target "$HELPER_APP_DIR" "$HELPER_ENTITLEMENTS" helper || exit 1
fi

if [ "$CODESIGN_IDENTITY" != "-" ]; then
  CODESIGN_REQUIRE_ENTITLEMENTS=1
else
  CODESIGN_REQUIRE_ENTITLEMENTS=0
fi
codesign_target "$APP_DIR" "$APP_ENTITLEMENTS" app || exit 1

run_check_signature() {
  set -- "$SCRIPT_DIR/check-mac-signature.sh" "$@"
  if [ -n "$APP_ENTITLEMENTS" ]; then
    set -- "$@" --app-entitlements "$APP_ENTITLEMENTS"
  fi
  if [ -d "$HELPER_APP_DIR" ] && [ -n "$HELPER_ENTITLEMENTS" ]; then
    set -- "$@" --helper-entitlements "$HELPER_ENTITLEMENTS"
  fi
  set -- "$@" "$APP_DIR"
  sh "$@"
}

if [ "$CODESIGN_IDENTITY" = "-" ]; then
  run_check_signature --mode adhoc || exit 1
elif [ "${CODESIGN_TIMESTAMP_SKIPPED:-0}" = "1" ]; then
  run_check_signature --mode developer-id --allow-no-timestamp || exit 1
else
  run_check_signature --mode developer-id || exit 1
fi

printf 'Built and signed bundle (%s): %s\n' "$(codesign_result_label)" "$APP_DIR" | mask_sensitive_text
