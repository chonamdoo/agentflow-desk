#!/usr/bin/env sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT_DIR="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$ROOT_DIR/../.." && pwd)"
MANIFEST="$ROOT_DIR/Cargo.toml"
SERVER_MANIFEST="$REPO_ROOT/server-rs/Cargo.toml"
BIN_SRC="$ROOT_DIR/target/release/desk-gpui"
SERVER_BIN_SRC="$REPO_ROOT/server-rs/target/release/af-desk-server"
SKILLS_MCP_BIN_SRC="$REPO_ROOT/server-rs/target/release/desk-skills"
SKILLS_CLI_BIN_SRC="$REPO_ROOT/server-rs/target/release/af-skills"
SKILL_EVAL_LOOP_BIN_SRC="$REPO_ROOT/server-rs/target/release/af-skill-eval-loop"
APP_DIR="$ROOT_DIR/dist/AgentFlow.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"
PRIMARY_REPO_ROOT=""
if command -v git >/dev/null 2>&1; then
  GIT_COMMON_DIR="$(git -C "$REPO_ROOT" rev-parse --git-common-dir 2>/dev/null || true)"
  if [ -n "$GIT_COMMON_DIR" ]; then
    case "$GIT_COMMON_DIR" in
      /*) GIT_COMMON_ABS="$GIT_COMMON_DIR" ;;
      *) GIT_COMMON_ABS="$REPO_ROOT/$GIT_COMMON_DIR" ;;
    esac
    CANDIDATE_PRIMARY="$(CDPATH= cd -- "$GIT_COMMON_ABS/.." 2>/dev/null && pwd || true)"
    if [ -n "$CANDIDATE_PRIMARY" ] && [ "$CANDIDATE_PRIMARY" != "$REPO_ROOT" ]; then
      PRIMARY_REPO_ROOT="$CANDIDATE_PRIMARY"
    fi
  fi
fi

python3 "$REPO_ROOT/tools/dev-check.py" --wait 120 build --release --manifest-path "$MANIFEST"
python3 "$REPO_ROOT/tools/dev-check.py" --wait 120 build --release --manifest-path "$SERVER_MANIFEST" --offline --locked
python3 "$REPO_ROOT/tools/dev-check.py" --wait 120 build --release --manifest-path "$SERVER_MANIFEST" --offline --locked -p af-desk-tools --bin af-skill-eval-loop

rm -rf "$APP_DIR"
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR" "$RESOURCES_DIR/bin"
cp "$BIN_SRC" "$MACOS_DIR/desk-gpui"
chmod +x "$MACOS_DIR/desk-gpui"
cp "$SERVER_BIN_SRC" "$RESOURCES_DIR/bin/af-desk-server"
chmod +x "$RESOURCES_DIR/bin/af-desk-server"
if [ -f "$SKILLS_MCP_BIN_SRC" ]; then
  cp "$SKILLS_MCP_BIN_SRC" "$RESOURCES_DIR/bin/desk-skills"
  chmod +x "$RESOURCES_DIR/bin/desk-skills"
fi
if [ -f "$SKILLS_CLI_BIN_SRC" ]; then
  cp "$SKILLS_CLI_BIN_SRC" "$RESOURCES_DIR/bin/af-skills"
  chmod +x "$RESOURCES_DIR/bin/af-skills"
fi
cp "$SKILL_EVAL_LOOP_BIN_SRC" "$RESOURCES_DIR/bin/af-skill-eval-loop"
chmod +x "$RESOURCES_DIR/bin/af-skill-eval-loop"

cp "$REPO_ROOT/design/ui/agentflow/icons/macos/AgentFlow.icns" "$RESOURCES_DIR/AppIcon.icns"

cat > "$CONTENTS_DIR/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleExecutable</key>
  <string>desk-gpui</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>com.agentflow.desk.gpui</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleDisplayName</key>
  <string>AgentFlow</string>
  <key>CFBundleName</key>
  <string>AgentFlow</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.7.14</string>
  <key>CFBundleVersion</key>
  <string>6</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSDesktopFolderUsageDescription</key>
  <string>사용자가 데스크톱의 프로젝트 폴더나 첨부 파일을 직접 선택할 때만 접근합니다. Only accesses Desktop when you explicitly choose a project folder or attachment.</string>
  <key>NSDownloadsFolderUsageDescription</key>
  <string>사용자가 다운로드 폴더의 파일을 첨부하거나 내보내기 파일을 저장할 때만 접근합니다. Only accesses Downloads when you attach files or save exported files.</string>
  <key>NSDocumentsFolderUsageDescription</key>
  <string>사용자가 문서 폴더의 프로젝트나 파일을 직접 선택할 때만 접근합니다. Only accesses Documents when you explicitly choose a project or file.</string>
  <key>NSMicrophoneUsageDescription</key>
  <string>받아쓰기를 누를 때만 마이크로 음성을 입력합니다. Only records when you start dictation.</string>
  <key>NSSpeechRecognitionUsageDescription</key>
  <string>이 Mac에서 녹음한 음성을 초안으로 바꿉니다. Transcribes your dictation on this Mac.</string>
  <key>NSAppleEventsUsageDescription</key>
  <string>사용자가 터미널 실행 또는 앱 연동을 직접 요청할 때만 사용합니다. Only used when you explicitly request Terminal or app integration.</string>
</dict>
</plist>
PLIST

MACOSX_DEPLOYMENT_TARGET=14.0 xcrun swiftc -swift-version 5 -O "$ROOT_DIR/scripts/Dictation.swift" -o "$RESOURCES_DIR/bin/af-dictation"

DRIZZLE_DIR="$REPO_ROOT/server-rs/crates/af-desk-db/migrations"
if [ ! -d "$DRIZZLE_DIR" ] && [ -n "$PRIMARY_REPO_ROOT" ] && [ -d "$PRIMARY_REPO_ROOT/server-rs/crates/af-desk-db/migrations" ]; then
  DRIZZLE_DIR="$PRIMARY_REPO_ROOT/server-rs/crates/af-desk-db/migrations"
fi
if [ -d "$DRIZZLE_DIR" ]; then
  mkdir -p "$RESOURCES_DIR/drizzle"
  cp -R "$DRIZZLE_DIR/." "$RESOURCES_DIR/drizzle/"
else
  echo "Warning: $DRIZZLE_DIR not found; skipping $RESOURCES_DIR/drizzle" >&2
fi

WEB_DIST_DIR="$REPO_ROOT/app/apps/web/dist"
if [ ! -d "$WEB_DIST_DIR" ] && [ -n "$PRIMARY_REPO_ROOT" ] && [ -d "$PRIMARY_REPO_ROOT/app/apps/web/dist" ]; then
  WEB_DIST_DIR="$PRIMARY_REPO_ROOT/app/apps/web/dist"
fi
if [ ! -d "$WEB_DIST_DIR" ] && [ -d "$REPO_ROOT/app/node_modules" ] && command -v pnpm >/dev/null 2>&1; then
  echo "Building Web UI..."
  (cd "$REPO_ROOT/app/apps/web" && pnpm build)
  WEB_DIST_DIR="$REPO_ROOT/app/apps/web/dist"
fi
if [ -d "$WEB_DIST_DIR" ]; then
  mkdir -p "$RESOURCES_DIR/web"
  cp -R "$WEB_DIST_DIR/." "$RESOURCES_DIR/web/"
else
  echo "Warning: $WEB_DIST_DIR not found; skipping $RESOURCES_DIR/web" >&2
fi

ARCH_KEY="darwin-arm64"
if [ "$(uname -m)" = "x86_64" ]; then
  ARCH_KEY="darwin-x64"
fi

AF_SRC=""
for candidate_af in \
  "${AF_BIN:-}" \
  "$REPO_ROOT/vendor/af/$ARCH_KEY/af" \
  "${PRIMARY_REPO_ROOT:+$PRIMARY_REPO_ROOT/vendor/af/$ARCH_KEY/af}" \
  "$REPO_ROOT/../agentFlow/target/release/af" \
  "${PRIMARY_REPO_ROOT:+$PRIMARY_REPO_ROOT/../agentFlow/target/release/af}" \
  "/Applications/AgentFlow.app/Contents/Resources/bin/af"
do
  if [ -n "$candidate_af" ] && [ -f "$candidate_af" ] && [ -x "$candidate_af" ]; then
    AF_SRC="$candidate_af"
    break
  fi
done

if [ -n "$AF_SRC" ]; then
  mkdir -p "$RESOURCES_DIR/bin"
  cp "$AF_SRC" "$RESOURCES_DIR/bin/af"
  chmod 755 "$RESOURCES_DIR/bin/af"
  ln -sf af "$RESOURCES_DIR/bin/afx"
  echo "Bundled af binary from $AF_SRC"
else
  echo "Warning: af binary not found; skipping $RESOURCES_DIR/bin/af" >&2
fi

COMPUTER_USE_PKG_DIR="$REPO_ROOT/native/computer-use-macos"
if [ ! -f "$COMPUTER_USE_PKG_DIR/Package.swift" ] && [ -n "$PRIMARY_REPO_ROOT" ] && [ -f "$PRIMARY_REPO_ROOT/native/computer-use-macos/Package.swift" ]; then
  COMPUTER_USE_PKG_DIR="$PRIMARY_REPO_ROOT/native/computer-use-macos"
fi
if [ -f "$COMPUTER_USE_PKG_DIR/Package.swift" ] && command -v swift >/dev/null 2>&1; then
  swift build -c release --package-path "$COMPUTER_USE_PKG_DIR"
  COMPUTER_USE_BIN_DIR="$(swift build -c release --show-bin-path --package-path "$COMPUTER_USE_PKG_DIR")"
  COMPUTER_USE_BIN_SRC="$COMPUTER_USE_BIN_DIR/AgentFlowComputerUse"
  if [ ! -f "$COMPUTER_USE_BIN_SRC" ]; then
    COMPUTER_USE_BIN_SRC="$COMPUTER_USE_PKG_DIR/.build/release/AgentFlowComputerUse"
  fi
  if [ -f "$COMPUTER_USE_BIN_SRC" ]; then
    HELPER_APP_DIR="$CONTENTS_DIR/Helpers/AgentFlowComputerUse.app"
    HELPER_CONTENTS_DIR="$HELPER_APP_DIR/Contents"
    HELPER_MACOS_DIR="$HELPER_CONTENTS_DIR/MacOS"
    mkdir -p "$HELPER_MACOS_DIR"
    cp "$COMPUTER_USE_BIN_SRC" "$HELPER_MACOS_DIR/AgentFlowComputerUse"
    chmod 755 "$HELPER_MACOS_DIR/AgentFlowComputerUse"
    cat > "$HELPER_CONTENTS_DIR/Info.plist" <<'HELPER_PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleExecutable</key>
  <string>AgentFlowComputerUse</string>
  <key>CFBundleIdentifier</key>
  <string>com.agentflow.desk.computer-use</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleDisplayName</key>
  <string>AgentFlow Computer Use</string>
  <key>CFBundleName</key>
  <string>AgentFlowComputerUse</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.7.14</string>
  <key>CFBundleVersion</key>
  <string>6</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.0</string>
  <key>LSUIElement</key>
  <true/>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSScreenCaptureUsageDescription</key>
  <string>사용자가 컴퓨터 사용 기능을 켰을 때 화면 상태를 확인하기 위해 사용합니다. Used to inspect screen content only when you enable Computer Use.</string>
</dict>
</plist>
HELPER_PLIST
    echo "Bundled computer-use helper: $HELPER_APP_DIR"
  else
    echo "Warning: AgentFlowComputerUse binary not found after swift build" >&2
  fi
fi

WEB_APP_ROOT="$REPO_ROOT/app"
if [ -d "$WEB_DIST_DIR" ]; then
  WEB_APP_ROOT="${WEB_DIST_DIR%/apps/web/dist}"
fi
if ! sh "$SCRIPT_DIR/add-macos-notices.sh" "$APP_DIR" "$REPO_ROOT/server-rs/target/release/af-desk-tools" "$REPO_ROOT" "$WEB_APP_ROOT"; then
  rm -rf "$APP_DIR"
  echo "Error: license notices failed; removed $APP_DIR" >&2
  exit 1
fi

if command -v codesign >/dev/null 2>&1; then
  sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$APP_DIR"
elif [ "${SIGN_REQUIRE_DEVELOPER_ID:-0}" = "1" ] || [ -n "${CSC_NAME:-}" ]; then
  echo "Error: codesign is required when CSC_NAME or SIGN_REQUIRE_DEVELOPER_ID=1 is set" >&2
  exit 1
else
  echo "Built unsigned local bundle: $APP_DIR"
fi
