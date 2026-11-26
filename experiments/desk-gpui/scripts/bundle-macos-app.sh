#!/usr/bin/env sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT_DIR="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
MANIFEST="$ROOT_DIR/Cargo.toml"
BIN_SRC="$ROOT_DIR/target/release/desk-gpui"
ICON_SVG="$ROOT_DIR/assets/app-icon-macos.svg"
APP_DIR="$ROOT_DIR/dist/AgentFlow Desk GPUI.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"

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
  <key>CFBundleName</key>
  <string>AgentFlow Desk GPUI</string>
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

echo "Built unsigned local bundle: $APP_DIR"
