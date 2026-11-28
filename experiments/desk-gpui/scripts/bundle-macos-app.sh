#!/usr/bin/env sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT_DIR="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$ROOT_DIR/../.." && pwd)"
MANIFEST="$ROOT_DIR/Cargo.toml"
BIN_SRC="$ROOT_DIR/target/release/desk-gpui"
ICON_SVG="$ROOT_DIR/assets/app-icon-macos.svg"
APP_DIR="$ROOT_DIR/dist/AgentFlow.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"
CLI_DIR="$REPO_ROOT/app/apps/cli"
CLI_DIST_DIR="$CLI_DIR/dist"
DESK_SERVER_DIR="$RESOURCES_DIR/desk-server"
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

cargo build --release --manifest-path "$MANIFEST"

rm -rf "$APP_DIR"
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"
cp "$BIN_SRC" "$MACOS_DIR/desk-gpui"
chmod +x "$MACOS_DIR/desk-gpui"

TMP_ICON_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_ICON_DIR"' EXIT
ICONSET_DIR="$TMP_ICON_DIR/AppIcon.iconset"
mkdir -p "$ICONSET_DIR"
MASTER_PNG="$TMP_ICON_DIR/master-1024.png"

# Render vector SVG artwork cleanly to 1024x1024 PNG via CoreGraphics (exact #0B0D12 squircle + #F5A93C chevron)
swift - "$MASTER_PNG" <<'SWIFT'
import AppKit
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let outPath = CommandLine.arguments[1]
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

// Rounded squircle tile matching assets/app-icon-macos.svg (#0B0D12)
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

ctx.setFillColor(CGColor(red: 11/255.0, green: 13/255.0, blue: 18/255.0, alpha: 1.0))
ctx.addPath(squircle)
ctx.fillPath()

ctx.translateBy(x: 512, y: 512)
ctx.scaleBy(x: 0.72, y: 0.72)
ctx.translateBy(x: -512, y: -512)

ctx.setFillColor(CGColor(red: 245/255.0, green: 169/255.0, blue: 60/255.0, alpha: 1.0))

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
  <string>0.2.0</string>
  <key>CFBundleVersion</key>
  <string>2</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
PLIST

if [ ! -f "$CLI_DIST_DIR/cli.js" ] && [ -n "$PRIMARY_REPO_ROOT" ] && [ -f "$PRIMARY_REPO_ROOT/app/apps/cli/dist/cli.js" ]; then
  CLI_DIR="$PRIMARY_REPO_ROOT/app/apps/cli"
  CLI_DIST_DIR="$CLI_DIR/dist"
fi

if [ ! -f "$CLI_DIST_DIR/cli.js" ]; then
  if [ -d "$REPO_ROOT/app/node_modules" ] && command -v pnpm >/dev/null 2>&1; then
    echo "Building standalone Desk server in $CLI_DIR..."
    if [ ! -d "$REPO_ROOT/app/apps/web/dist" ]; then
      (cd "$REPO_ROOT/app" && pnpm --filter @codeden/web build)
    fi
    (cd "$REPO_ROOT/app" && pnpm --filter codeden build)
  else
    echo "Warning: $CLI_DIST_DIR/cli.js not found; skipping bundled Desk server (build with: pnpm --dir app build)" >&2
  fi
fi

if [ -f "$CLI_DIST_DIR/cli.js" ]; then
  mkdir -p "$DESK_SERVER_DIR/dist"
  cp -R "$CLI_DIST_DIR/." "$DESK_SERVER_DIR/dist/"
  find "$DESK_SERVER_DIR/dist" -name '*.map' -delete

  CLI_PKG_VERSION="0.0.0"
  if [ -f "$CLI_DIR/package.json" ]; then
    PARSED_VER="$(sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$CLI_DIR/package.json" | head -n 1)"
    if [ -n "$PARSED_VER" ]; then
      CLI_PKG_VERSION="$PARSED_VER"
    fi
  fi

  if command -v node >/dev/null 2>&1 && [ -f "$CLI_DIR/package.json" ]; then
    node - "$CLI_DIR/package.json" "$DESK_SERVER_DIR/package.json" <<'NODE'
const fs = require("node:fs");
const [srcPath, dstPath] = process.argv.slice(2);
const src = JSON.parse(fs.readFileSync(srcPath, "utf8"));
const runtimePkg = {
  name: "agentflow-desk-server",
  private: true,
  version: typeof src.version === "string" && src.version.trim() ? src.version.trim() : "0.0.0",
  type: "module",
  dependencies: src.dependencies || {},
};
fs.writeFileSync(dstPath, `${JSON.stringify(runtimePkg, null, 2)}\n`, "utf8");
NODE
  else
    cat > "$DESK_SERVER_DIR/package.json" <<PKG
{
  "name": "agentflow-desk-server",
  "private": true,
  "version": "${CLI_PKG_VERSION}",
  "type": "module",
  "dependencies": {
    "@napi-rs/keyring": "^2.1.2",
    "node-pty": "1.1.0",
    "playwright-core": "1.64.1"
  }
}
PKG
  fi

  PREBUILT_NM=""
  for candidate_nm in \
    "$REPO_ROOT/app/apps/desktop/release/mac-arm64/AgentFlow.app/Contents/Resources/app/node_modules" \
    "$REPO_ROOT/app/apps/desktop/release/mac/AgentFlow.app/Contents/Resources/app/node_modules" \
    "${PRIMARY_REPO_ROOT:+$PRIMARY_REPO_ROOT/app/apps/desktop/release/mac-arm64/AgentFlow.app/Contents/Resources/app/node_modules}" \
    "${PRIMARY_REPO_ROOT:+$PRIMARY_REPO_ROOT/app/apps/desktop/release/mac/AgentFlow.app/Contents/Resources/app/node_modules}" \
    "/Applications/AgentFlow.app/Contents/Resources/app/node_modules"
  do
    if [ -n "$candidate_nm" ] && [ -d "$candidate_nm/@napi-rs/keyring" ] && [ -d "$candidate_nm/node-pty" ] && [ -d "$candidate_nm/playwright-core" ]; then
      PREBUILT_NM="$candidate_nm"
      break
    fi
  done

  if [ -n "$PREBUILT_NM" ]; then
    cp -R "$PREBUILT_NM" "$DESK_SERVER_DIR/node_modules"
    echo "Bundled Desk server runtime dependencies from $PREBUILT_NM"
  elif command -v npm >/dev/null 2>&1; then
    echo "Installing Desk server runtime dependencies in $DESK_SERVER_DIR..."
    (cd "$DESK_SERVER_DIR" && npm install --omit=dev --no-audit --no-fund --no-package-lock)
  else
    echo "Warning: Desk server runtime dependencies (@napi-rs/keyring, node-pty, playwright-core) were not staged in $DESK_SERVER_DIR/node_modules" >&2
  fi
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
  "$REPO_ROOT/app/apps/desktop/release/mac-arm64/AgentFlow.app/Contents/Resources/bin/af" \
  "$REPO_ROOT/app/apps/desktop/release/mac/AgentFlow.app/Contents/Resources/bin/af" \
  "${PRIMARY_REPO_ROOT:+$PRIMARY_REPO_ROOT/app/apps/desktop/release/mac-arm64/AgentFlow.app/Contents/Resources/bin/af}" \
  "${PRIMARY_REPO_ROOT:+$PRIMARY_REPO_ROOT/app/apps/desktop/release/mac/AgentFlow.app/Contents/Resources/bin/af}" \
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

echo "Built unsigned local bundle: $APP_DIR"
