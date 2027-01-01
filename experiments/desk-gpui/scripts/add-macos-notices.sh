#!/usr/bin/env sh
set -eu

if [ "$#" -ne 4 ]; then
  echo "Usage: sh add-macos-notices.sh <AgentFlow.app> <af-desk-tools> <repo-root> <web-app-root>" >&2
  exit 2
fi
APP_DIR="$1"
TOOL="$2"
REPO_ROOT="$3"
WEB_APP_ROOT="$4"
RESOURCES_DIR="$APP_DIR/Contents/Resources"
WEB_REPO_ROOT="$(dirname -- "$WEB_APP_ROOT")"

if [ -d "$APP_DIR/Contents/Helpers/AgentFlowComputerUse.app" ]; then
  SWIFT_MANIFEST="$REPO_ROOT/native/computer-use-macos/Package.swift"
  if [ ! -f "$SWIFT_MANIFEST" ]; then
    echo "ERROR: unknown license, cannot bundle: AgentFlowComputerUse ($SWIFT_MANIFEST not found)" >&2
    exit 1
  fi
  if SWIFT_PACKAGES="$(grep -F '.package(' "$SWIFT_MANIFEST")"; then
    printf 'ERROR: unknown license, cannot bundle Swift packages of AgentFlowComputerUse:\n%s\n' "$SWIFT_PACKAGES" >&2
    exit 1
  fi
fi

INFO_PLIST="$APP_DIR/Contents/Info.plist"
if [ -L "$INFO_PLIST" ] || [ ! -f "$INFO_PLIST" ] || [ ! -r "$INFO_PLIST" ]; then
  printf 'ERROR: missing readable bundle Info.plist (%s)\n' "$INFO_PLIST" >&2
  exit 1
fi

DISTRIBUTION_VERSION="$(python3 -I - "$INFO_PLIST" <<'PY'
import plistlib
import re
import sys
import xml.parsers.expat

with open(sys.argv[1], "rb") as f:
    try:
        info = plistlib.load(f)
    except (ValueError, plistlib.InvalidFileException, xml.parsers.expat.ExpatError):
        sys.exit("ERROR: invalid Info.plist")
if not isinstance(info, dict):
    sys.exit("ERROR: invalid Info.plist")

def version(key, default=None):
    value = info.get(key, default)
    if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9._+-]+", value):
        sys.exit(f"ERROR: missing or invalid {key} in Info.plist")
    return value

release = version("CFBundleShortVersionString")
build = version("CFBundleVersion", release)
print(release if release == build else f"{release} ({build})")
PY
)"

case "$(uname -m)" in
  x86_64) TARGET=x86_64-apple-darwin ;;
  *) TARGET=aarch64-apple-darwin ;;
esac

OUT_NOTICES="$RESOURCES_DIR/THIRD_PARTY_NOTICES.txt"
mkdir -p "$RESOURCES_DIR"
TMP_NOTICES="$(mktemp "$RESOURCES_DIR/.THIRD_PARTY_NOTICES.tmp.XXXXXX")"
TMP_STAMPED=""
cleanup_notices_tmp() {
  rm -f "$TMP_NOTICES" "$TMP_STAMPED"
}
trap cleanup_notices_tmp EXIT
TMP_STAMPED="$(mktemp "$RESOURCES_DIR/.THIRD_PARTY_NOTICES.stamped.XXXXXX")"
trap 'cleanup_notices_tmp; exit 130' INT
trap 'cleanup_notices_tmp; exit 143' TERM

set -- \
  --require-licenses \
  --target "$TARGET" \
  --app-root "$WEB_APP_ROOT" \
  --agentflow-dir "$REPO_ROOT/core" \
  --out "$TMP_NOTICES" \
  --cargo-manifest "$REPO_ROOT/experiments/desk-gpui/Cargo.toml" \
  --cargo-manifest "$REPO_ROOT/server-rs/Cargo.toml" \
  --notice-file "$REPO_ROOT/THIRD_PARTY_NOTICES.md" \
  --license-supplement "$REPO_ROOT/experiments/desk-gpui/third-party-licenses/sources.json" \
  --own-assets "$REPO_ROOT/experiments/desk-gpui/assets" \
  --own-assets "$REPO_ROOT/design/ui/agentflow/icons" \
  --own-assets "$REPO_ROOT/design/ui/agentflow/assets/profiles" \
  --asset "$REPO_ROOT/design/ui/agentflow/icons/macos/AgentFlow.icns" \
  --dep-info "$REPO_ROOT/experiments/desk-gpui/target/release/desk-gpui.d"

for program in "$APP_DIR/Contents/MacOS/"* "$RESOURCES_DIR/bin/"*; do
  if [ ! -f "$program" ] || [ -L "$program" ]; then
    continue
  fi
  NAME="$(basename -- "$program")"
  if [ "$NAME" != af-dictation ]; then
    set -- "$@" --binary "$NAME"
  fi
  if [ "$program" = "$APP_DIR/Contents/MacOS/desk-gpui" ]; then
    continue
  fi
  DEP_INFO="$REPO_ROOT/server-rs/target/dist/$NAME.d"
  if [ -f "$DEP_INFO" ]; then
    set -- "$@" --dep-info "$DEP_INFO"
  elif [ "$NAME" != af ] && [ "$NAME" != af-dictation ]; then
    echo "ERROR: missing dep-info for bundled binary $NAME ($DEP_INFO)" >&2
    exit 1
  fi
done

if [ -d "$RESOURCES_DIR/web" ]; then
  for web_assets in \
    "$WEB_APP_ROOT/apps/web/public" \
    "$WEB_APP_ROOT/apps/web/src" \
    "$WEB_REPO_ROOT/design/ui/agentflow/assets/profiles"
  do
    set -- "$@" --asset "$web_assets" --own-assets "$web_assets"
  done
  set -- "$@" \
    --web-source "$WEB_APP_ROOT/apps/web/src" \
    --web-runtime-package vite \
    --web-runtime-package rolldown
else
  set -- "$@" --without-web
fi

if [ ! -f "$RESOURCES_DIR/bin/af" ]; then
  set -- "$@" --without-agentflow
fi

RUST_DOC_DIR="$(cd "$REPO_ROOT" && rustc --print sysroot)/share/doc/rust"
RUST_NOTICE_DIR="$RESOURCES_DIR/rust-standard-library"
mkdir -p "$RUST_NOTICE_DIR"
for notice in COPYRIGHT-library.html licenses/MIT.txt licenses/Apache-2.0.txt licenses/Unicode-3.0.txt; do
  if [ ! -s "$RUST_DOC_DIR/$notice" ]; then
    echo "ERROR: unknown license, cannot bundle: Rust standard library ($RUST_DOC_DIR/$notice not found)" >&2
    exit 1
  fi
  cp "$RUST_DOC_DIR/$notice" "$RUST_NOTICE_DIR/"
done

cp "$WEB_APP_ROOT/LICENSE" "$RESOURCES_DIR/LICENSE"
"$TOOL" gen-third-party-notices "$@"
awk -v dist_ver="$DISTRIBUTION_VERSION" '
  NR == 1 {
    if ($0 != "Nara Third-Party Notices") {
      exit 11
    }
    print
    next
  }
  NR == 2 {
    if ($0 != "==================================") {
      exit 12
    }
    print
    printf "Distribution version: %s\n", dist_ver
    next
  }
  NR <= 24 && $0 ~ /^[ \t]*Distribution version:/ {
    exit 13
  }
  { print }
  END {
    if (NR < 2) {
      exit 14
    }
  }
' "$TMP_NOTICES" > "$TMP_STAMPED" || {
  printf '%s\n' "ERROR: failed to stamp Distribution version into generated notices" >&2
  exit 1
}
chmod 0644 "$TMP_STAMPED"
mv "$TMP_STAMPED" "$OUT_NOTICES"
rm -f "$TMP_NOTICES"
