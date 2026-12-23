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

set -- \
  --require-licenses \
  --app-root "$WEB_APP_ROOT" \
  --out "$RESOURCES_DIR/THIRD_PARTY_NOTICES.txt" \
  --cargo-manifest "$REPO_ROOT/experiments/desk-gpui/Cargo.toml" \
  --cargo-manifest "$REPO_ROOT/server-rs/Cargo.toml" \
  --notice-file "$REPO_ROOT/THIRD_PARTY_NOTICES.md" \
  --own-assets "$REPO_ROOT/experiments/desk-gpui/assets" \
  --own-assets "$REPO_ROOT/design/ui/agentflow/icons" \
  --own-assets "$REPO_ROOT/design/ui/agentflow/assets/profiles" \
  --asset "$REPO_ROOT/design/ui/agentflow/icons/macos/AgentFlow.icns" \
  --dep-info "$REPO_ROOT/experiments/desk-gpui/target/release/desk-gpui.d"

for bundled in "$RESOURCES_DIR/bin/"*; do
  DEP_INFO="$REPO_ROOT/server-rs/target/release/$(basename -- "$bundled").d"
  if [ -f "$DEP_INFO" ]; then
    set -- "$@" --dep-info "$DEP_INFO"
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
  set -- "$@" --license-comments "$WEB_APP_ROOT/apps/web/src"
else
  set -- "$@" --without-web
fi

if [ ! -f "$RESOURCES_DIR/bin/af" ]; then
  set -- "$@" --without-agentflow
fi

cp "$WEB_APP_ROOT/LICENSE" "$RESOURCES_DIR/LICENSE"
"$TOOL" gen-third-party-notices "$@"
