@testable import AgentFlowDesignSystem
import AgentFlowDomain
import AgentFlowFeatures
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

final class CommonDesignTokensWiringTests: XCTestCase {
    private func hex(_ color: Color) -> String {
        let resolved = color.resolve(in: EnvironmentValues())
        let r = Int((Double(resolved.red) * 255).rounded())
        let g = Int((Double(resolved.green) * 255).rounded())
        let b = Int((Double(resolved.blue) * 255).rounded())
        return String(format: "#%02x%02x%02x", r, g, b)
    }

    @MainActor
    func testAvatarOpticalCutoffBoundary() {
        XCTAssertTrue(BotCharacterView(seed: "optical-cutoff", size: 20).isSmallOpticalMaster)
        XCTAssertFalse(BotCharacterView(seed: "optical-cutoff", size: 21).isSmallOpticalMaster)
    }

    #if os(macOS)
    @MainActor
    private func renderImage<Content: View>(
        _ view: Content,
        colorScheme: ColorScheme
    ) -> CGImage? {
        let renderer = ImageRenderer(
            content: view.environment(\.colorScheme, colorScheme)
        )
        renderer.scale = 1.0
        return renderer.cgImage
    }

    private func sampleHex(_ image: CGImage, x: Int, y: Int) -> String {
        let clampedX = max(0, min(image.width - 1, x))
        let clampedY = max(0, min(image.height - 1, y))
        var pixel = [UInt8](repeating: 0, count: 4)
        let colorSpace = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
        guard let ctx = CGContext(
            data: &pixel,
            width: 1,
            height: 1,
            bitsPerComponent: 8,
            bytesPerRow: 4,
            space: colorSpace,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else {
            return "#000000"
        }
        ctx.draw(
            image,
            in: CGRect(
                x: -CGFloat(clampedX),
                y: -CGFloat(image.height - 1 - clampedY),
                width: CGFloat(image.width),
                height: CGFloat(image.height)
            )
        )
        return String(format: "#%02x%02x%02x", pixel[0], pixel[1], pixel[2])
    }

    @MainActor
    func testUpdateNoticeAndPrimaryActionColorsAcrossThemes() throws {
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        for scheme in [ColorScheme.light, .dark] {
            let palette = AgentFlowPalette.resolved(for: scheme)
            let notice = AppUpdateNoticeBanner(version: "1.1.0") {}.frame(width: 350)
            let noticeImage = try XCTUnwrap(renderImage(notice, colorScheme: scheme))
            XCTAssertEqual(sampleHex(noticeImage, x: 200, y: noticeImage.height / 2), hex(palette.tileBg))

            let retry = AppUpdateCardView(
                state: AppUpdateState(installed: installed, phase: .error(.offline)),
                onToggleReleaseNotes: {},
                onOpenGuide: {},
                onToggleDefer: {},
                onCheckForUpdates: {}
            ).frame(width: 350)
            let retryImage = try XCTUnwrap(renderImage(retry, colorScheme: scheme))
            let retryY = retryImage.height - Int(AgentFlowSpace.u5 + AgentFlowSpace.u8 / 2)
            XCTAssertEqual(sampleHex(retryImage, x: 60, y: retryY), hex(palette.action))

            let guide = AppUpdateGuideSheet(channel: .appStore, targetVersion: "1.1.0", onClose: {})
                .frame(width: 390, height: 420)
            let guideImage = try XCTUnwrap(renderImage(guide, colorScheme: scheme))
            let guideY = guideImage.height - Int(AgentFlowSpace.u4 + AgentFlowSpace.u8 / 2)
            XCTAssertEqual(sampleHex(guideImage, x: 60, y: guideY), hex(palette.action))
        }
    }
    #endif
}
