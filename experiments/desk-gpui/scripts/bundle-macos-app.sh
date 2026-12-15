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
ICON_SVG="$ROOT_DIR/assets/app-icon-macos.svg"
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

TMP_ICON_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_ICON_DIR"' EXIT
ICONSET_DIR="$TMP_ICON_DIR/AppIcon.iconset"
mkdir -p "$ICONSET_DIR"
MASTER_PNG="$TMP_ICON_DIR/master-1024.png"

# Render vector SVG artwork cleanly to 1024x1024 PNG via CoreGraphics (exact #0B0D12 squircle + #F5A93C chevron)
swift - "$MASTER_PNG" "$REPO_ROOT/design/tokens/colors.json" <<'SWIFT'
import AppKit
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let outPath = CommandLine.arguments[1]
struct Palette: Decodable {
    struct Token: Decodable {
        let id: String
        let dark: [String: String]
    }
    let tokens: [Token]

    func color(_ id: String) -> CGColor {
        guard let hex = tokens.first(where: { $0.id == id })?.dark["gpui"],
              hex.count == 7, hex.first == "#", let rgb = UInt32(hex.dropFirst(), radix: 16) else { exit(1) }
        return CGColor(red: CGFloat(rgb >> 16) / 255, green: CGFloat((rgb >> 8) & 255) / 255,
                       blue: CGFloat(rgb & 255) / 255, alpha: 1)
    }
}

let palette = try JSONDecoder().decode(Palette.self, from: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[2])))
let size = 1024
let colorSpace = CGColorSpaceCreateDeviceRGB()
guard let ctx = CGContext(
    data: nil,
    width: size,
    height: size,
    bitsPerComponent: 8,
    bytesPerRow: 0,
    space: colorSpace,
    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
) else { exit(1) }

ctx.clear(CGRect(x: 0, y: 0, width: size, height: size))
ctx.translateBy(x: 0, y: CGFloat(size))
ctx.scaleBy(x: 1, y: -1)

let squircle = CGMutablePath()
squircle.move(to: CGPoint(x: 512, y: 0))
squircle.addCurve(to: CGPoint(x: 51.2, y: 51.2), control1: CGPoint(x: 204.8, y: 0), control2: CGPoint(x: 102.4, y: 0))
squircle.addCurve(to: CGPoint(x: 0, y: 512), control1: CGPoint(x: 0, y: 102.4), control2: CGPoint(x: 0, y: 204.8))
squircle.addCurve(to: CGPoint(x: 51.2, y: 972.8), control1: CGPoint(x: 0, y: 921.6), control2: CGPoint(x: 0, y: 921.6))
squircle.addCurve(to: CGPoint(x: 512, y: 1024), control1: CGPoint(x: 102.4, y: 1024), control2: CGPoint(x: 204.8, y: 1024))
squircle.addCurve(to: CGPoint(x: 972.8, y: 972.8), control1: CGPoint(x: 921.6, y: 1024), control2: CGPoint(x: 921.6, y: 1024))
squircle.addCurve(to: CGPoint(x: 1024, y: 512), control1: CGPoint(x: 1024, y: 921.6), control2: CGPoint(x: 1024, y: 819.2))
squircle.addCurve(to: CGPoint(x: 972.8, y: 51.2), control1: CGPoint(x: 1024, y: 102.4), control2: CGPoint(x: 1024, y: 102.4))
squircle.addCurve(to: CGPoint(x: 512, y: 0), control1: CGPoint(x: 921.6, y: 0), control2: CGPoint(x: 819.2, y: 0))
squircle.closeSubpath()

ctx.setFillColor(palette.color("tile_bg"))
ctx.addPath(squircle)
ctx.fillPath()

ctx.translateBy(x: 512, y: 512)
ctx.scaleBy(x: 0.72, y: 0.72)
ctx.translateBy(x: -512, y: -512)

ctx.setFillColor(palette.color("tile_fg"))

// Emblem A-chevron legs matching assets/app-icon-macos.svg
let stroke = CGPath(
    roundedRect: CGRect(x: 372, y: 588, width: 280, height: 90),
    cornerWidth: 45,
    cornerHeight: 45,
    transform: nil
)
ctx.addPath(stroke)
ctx.fillPath()

let leftLeg = CGMutablePath()
leftLeg.move(to: CGPoint(x: 478, y: 190))
leftLeg.addLine(to: CGPoint(x: 546, y: 190))
leftLeg.addQuadCurve(to: CGPoint(x: 587, y: 218), control: CGPoint(x: 576, y: 190))
leftLeg.addLine(to: CGPoint(x: 783, y: 738))
leftLeg.addQuadCurve(to: CGPoint(x: 746, y: 792), control: CGPoint(x: 796, y: 774))
leftLeg.addLine(to: CGPoint(x: 706, y: 792))
leftLeg.addQuadCurve(to: CGPoint(x: 665, y: 764), control: CGPoint(x: 678, y: 792))
leftLeg.addLine(to: CGPoint(x: 512, y: 400))
leftLeg.addLine(to: CGPoint(x: 359, y: 764))
leftLeg.addQuadCurve(to: CGPoint(x: 318, y: 792), control: CGPoint(x: 346, y: 792))
leftLeg.addLine(to: CGPoint(x: 278, y: 792))
leftLeg.addQuadCurve(to: CGPoint(x: 241, y: 738), control: CGPoint(x: 228, y: 774))
leftLeg.addLine(to: CGPoint(x: 437, y: 218))
leftLeg.addQuadCurve(to: CGPoint(x: 478, y: 190), control: CGPoint(x: 448, y: 190))
leftLeg.closeSubpath()
ctx.addPath(leftLeg)
ctx.fillPath()

guard let image = ctx.makeImage(),
      let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: outPath) as CFURL, UTType.png.identifier as CFString, 1, nil)
else { exit(1) }
CGImageDestinationAddImage(dest, image, nil)
if !CGImageDestinationFinalize(dest) { exit(1) }
SWIFT

if [ -f "$ICON_SVG" ] && [ -f "$MASTER_PNG" ]; then
  sips -z 16 16 "$MASTER_PNG" --out "$ICONSET_DIR/icon_16x16.png" >/dev/null
  sips -z 32 32 "$MASTER_PNG" --out "$ICONSET_DIR/icon_16x16@2x.png" >/dev/null
  sips -z 32 32 "$MASTER_PNG" --out "$ICONSET_DIR/icon_32x32.png" >/dev/null
  sips -z 64 64 "$MASTER_PNG" --out "$ICONSET_DIR/icon_32x32@2x.png" >/dev/null
  sips -z 128 128 "$MASTER_PNG" --out "$ICONSET_DIR/icon_128x128.png" >/dev/null
  sips -z 256 256 "$MASTER_PNG" --out "$ICONSET_DIR/icon_128x128@2x.png" >/dev/null
  sips -z 256 256 "$MASTER_PNG" --out "$ICONSET_DIR/icon_256x256.png" >/dev/null
  sips -z 512 512 "$MASTER_PNG" --out "$ICONSET_DIR/icon_256x256@2x.png" >/dev/null
  sips -z 512 512 "$MASTER_PNG" --out "$ICONSET_DIR/icon_512x512.png" >/dev/null
  cp "$MASTER_PNG" "$ICONSET_DIR/icon_512x512@2x.png"
  iconutil -c icns "$ICONSET_DIR" -o "$RESOURCES_DIR/AppIcon.icns"
fi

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
  <key>NSAppleEventsUsageDescription</key>
  <string>사용자가 터미널 실행 또는 앱 연동을 직접 요청할 때만 사용합니다. Only used when you explicitly request Terminal or app integration.</string>
</dict>
</plist>
PLIST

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

if command -v codesign >/dev/null 2>&1; then
  sh "$SCRIPT_DIR/sign-macos-app.sh" --app "$APP_DIR"
elif [ "${SIGN_REQUIRE_DEVELOPER_ID:-0}" = "1" ] || [ -n "${CSC_NAME:-}" ]; then
  echo "Error: codesign is required when CSC_NAME or SIGN_REQUIRE_DEVELOPER_ID=1 is set" >&2
  exit 1
else
  echo "Built unsigned local bundle: $APP_DIR"
fi
