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

    func testThemeDelegatesToGeneratedTokens() {
        XCTAssertEqual(AgentFlowRadius.xs, GeneratedAgentFlowRadius.xs)
        XCTAssertEqual(AgentFlowRadius.sm, GeneratedAgentFlowRadius.sm)
        XCTAssertEqual(AgentFlowRadius.md, GeneratedAgentFlowRadius.md)
        XCTAssertEqual(AgentFlowRadius.lg, GeneratedAgentFlowRadius.lg)
        XCTAssertEqual(AgentFlowRadius.xl, GeneratedAgentFlowRadius.xl)
        XCTAssertEqual(AgentFlowRadius.xl2, GeneratedAgentFlowRadius.xl2)
        XCTAssertEqual(AgentFlowRadius.pill, GeneratedAgentFlowRadius.pill)

        XCTAssertEqual(AgentFlowBorder.hairline, GeneratedAgentFlowBorder.hairline)
        XCTAssertEqual(AgentFlowBorder.focus, GeneratedAgentFlowBorder.focus)
        XCTAssertEqual(AgentFlowBorder.thick, GeneratedAgentFlowBorder.thick)

        XCTAssertEqual(AgentFlowOpacity.tintBg, GeneratedAgentFlowOpacity.tintBg)
        XCTAssertEqual(AgentFlowOpacity.tintBorder, GeneratedAgentFlowOpacity.tintBorder)
        let disabledOpacity = AgentFlowOpacity.disabled
        let generatedDisabledOpacity = GeneratedAgentFlowOpacity.disabled
        XCTAssertEqual(disabledOpacity, generatedDisabledOpacity)
        XCTAssertEqual(AgentFlowOpacity.muted, GeneratedAgentFlowOpacity.muted)
        XCTAssertEqual(AgentFlowOpacity.scrim, GeneratedAgentFlowOpacity.scrim)

        XCTAssertEqual(AgentFlowComponentSize.iconSm, GeneratedAgentFlowComponentSize.iconSm)
        XCTAssertEqual(AgentFlowComponentSize.iconMd, GeneratedAgentFlowComponentSize.iconMd)
        XCTAssertEqual(AgentFlowComponentSize.iconLg, GeneratedAgentFlowComponentSize.iconLg)
        XCTAssertEqual(AgentFlowComponentSize.controlSm, GeneratedAgentFlowComponentSize.controlSm)
        XCTAssertEqual(AgentFlowComponentSize.controlMd, GeneratedAgentFlowComponentSize.controlMd)
        XCTAssertEqual(AgentFlowComponentSize.controlLg, GeneratedAgentFlowComponentSize.controlLg)
        XCTAssertEqual(AgentFlowComponentSize.avatarSm, GeneratedAgentFlowComponentSize.avatarSm)
        XCTAssertEqual(AgentFlowComponentSize.avatarMd, GeneratedAgentFlowComponentSize.avatarMd)

        XCTAssertEqual(AgentFlowDuration.d1, GeneratedAgentFlowDuration.d1)
        XCTAssertEqual(AgentFlowDuration.d2, GeneratedAgentFlowDuration.d2)
        XCTAssertEqual(AgentFlowDuration.d3, GeneratedAgentFlowDuration.d3)
        XCTAssertEqual(AgentFlowDuration.d4, GeneratedAgentFlowDuration.d4)

        XCTAssertEqual(AgentFlowMotion.pressScale, GeneratedAgentFlowMotion.pressScale)
        XCTAssertEqual(AgentFlowLayout.controlMinHeight, GeneratedAgentFlowComponentSize.controlMd)

        XCTAssertEqual(hex(AgentFlowPalette.dark.bg), hex(GeneratedAgentFlowDarkColors.bg))
        XCTAssertEqual(hex(AgentFlowPalette.dark.s1), hex(GeneratedAgentFlowDarkColors.s1))
        XCTAssertEqual(hex(AgentFlowPalette.dark.action), hex(GeneratedAgentFlowDarkColors.action))
        XCTAssertEqual(hex(AgentFlowPalette.dark.done), hex(GeneratedAgentFlowDarkColors.done))
        XCTAssertEqual(hex(AgentFlowPalette.dark.line), hex(GeneratedAgentFlowDarkColors.line))

        XCTAssertEqual(hex(AgentFlowPalette.light.bg), hex(GeneratedAgentFlowLightColors.bg))
        XCTAssertEqual(hex(AgentFlowPalette.light.s1), hex(GeneratedAgentFlowLightColors.s1))
        XCTAssertEqual(hex(AgentFlowPalette.light.action), hex(GeneratedAgentFlowLightColors.action))
        XCTAssertEqual(hex(AgentFlowPalette.light.done), hex(GeneratedAgentFlowLightColors.done))
        XCTAssertEqual(hex(AgentFlowPalette.light.line), hex(GeneratedAgentFlowLightColors.line))
    }

    @MainActor
    func testDecoupledSemanticRolesPreserveExpectedValuesAndCutoff() {
        XCTAssertEqual(hex(AgentFlowPalette.dark.accent), "#95bcff")
        XCTAssertEqual(hex(AgentFlowPalette.light.accent), "#2a58ae")
        XCTAssertEqual(hex(AgentFlowPalette.dark.accentTintInk), "#a4c8ff")
        XCTAssertEqual(hex(AgentFlowPalette.light.accentTintInk), "#224b9b")
        XCTAssertEqual(hex(AgentFlowPalette.dark.stopFg), "#ffc3be")
        XCTAssertEqual(hex(AgentFlowPalette.light.stopFg), "#b91c22")

        XCTAssertEqual(hex(AgentFlowPalette.dark.ring), hex(GeneratedAgentFlowDarkColors.ring))
        XCTAssertEqual(hex(AgentFlowPalette.light.ring), hex(GeneratedAgentFlowLightColors.ring))
        XCTAssertEqual(hex(AgentFlowPalette.dark.tileFg), hex(GeneratedAgentFlowDarkColors.tileFg))
        XCTAssertEqual(hex(AgentFlowPalette.light.tileFg), hex(GeneratedAgentFlowLightColors.tileFg))
        XCTAssertEqual(hex(AgentFlowPalette.dark.failed), hex(GeneratedAgentFlowDarkColors.failed))
        XCTAssertEqual(hex(AgentFlowPalette.light.failed), hex(GeneratedAgentFlowLightColors.failed))

        let darkLift3 = AgentFlowElevation.lift3.shadowColor(isDark: true).resolve(in: EnvironmentValues())
        XCTAssertEqual(Double(darkLift3.opacity), 0.68, accuracy: 0.001)
        let lightLift3 = AgentFlowElevation.lift3.shadowColor(isDark: false).resolve(in: EnvironmentValues())
        XCTAssertEqual(Double(lightLift3.opacity), 0.18, accuracy: 0.001)

        XCTAssertEqual(AgentFlowComponentSize.avatarOpticalCutoff, 20)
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

    private func writePNG(_ image: CGImage, to url: URL) throws {
        let rep = NSBitmapImageRep(cgImage: image)
        guard let data = rep.representation(using: .png, properties: [:]) else {
            return
        }
        try data.write(to: url)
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

    @MainActor
    func testRenderedDesignTokenPropagationProbe() throws {
        let probeDirPath = ProcessInfo.processInfo.environment["AF_DS6_PROBE_OUT"]
        var report: [String: Any] = [:]

        for (schemeName, scheme) in [("dark", ColorScheme.dark), ("light", ColorScheme.light)] {
            let palette = AgentFlowPalette.resolved(for: scheme)

            let buttonView = ResultButton(title: "승인", phase: .idle) {}
                .frame(width: 240)
                .fixedSize(horizontal: false, vertical: true)
            let buttonSize = NSHostingController(
                rootView: buttonView.environment(\.colorScheme, scheme)
            ).sizeThatFits(in: CGSize(width: 240, height: CGFloat.greatestFiniteMagnitude))
            let buttonImage = try XCTUnwrap(renderImage(buttonView, colorScheme: scheme))
            let buttonBgHex = sampleHex(buttonImage, x: 16, y: buttonImage.height / 2)

            let cardView = WorkingCardView(
                model: WorkingCardModel(
                    id: "probe-card",
                    botName: "Review Bot",
                    stage: .thinking,
                    state: .running,
                    elapsedSeconds: 3
                )
            )
            .frame(width: 320)
            .fixedSize(horizontal: false, vertical: true)
            let cardSize = NSHostingController(
                rootView: cardView.environment(\.colorScheme, scheme)
            ).sizeThatFits(in: CGSize(width: 320, height: CGFloat.greatestFiniteMagnitude))
            let cardImage = try XCTUnwrap(renderImage(cardView, colorScheme: scheme))
            let cardBgHex = sampleHex(cardImage, x: cardImage.width - 10, y: cardImage.height / 2)

            let avatarView = BotCharacterView(seed: "ds6-probe", state: .working)
            let avatarSize = NSHostingController(
                rootView: avatarView.environment(\.colorScheme, scheme)
            ).sizeThatFits(in: CGSize(width: 200, height: 200))
            let avatarImage = try XCTUnwrap(renderImage(avatarView, colorScheme: scheme))

            let pillView = StatusPill(text: "완료", tone: .done)
            let pillSize = NSHostingController(
                rootView: pillView.environment(\.colorScheme, scheme)
            ).sizeThatFits(in: CGSize(width: 200, height: 100))

            XCTAssertEqual(buttonSize.height, AgentFlowComponentSize.controlMd, accuracy: 0.5)
            XCTAssertEqual(avatarSize.width, AgentFlowComponentSize.avatarMd, accuracy: 0.5)
            XCTAssertEqual(avatarSize.height, AgentFlowComponentSize.avatarMd, accuracy: 0.5)
            XCTAssertGreaterThan(cardSize.height, 40)
            XCTAssertGreaterThan(pillSize.width, 20)

            if let probeDirPath, !probeDirPath.isEmpty {
                let dirURL = URL(fileURLWithPath: probeDirPath, isDirectory: true)
                try FileManager.default.createDirectory(at: dirURL, withIntermediateDirectories: true)
                try writePNG(buttonImage, to: dirURL.appendingPathComponent("result-button-\(schemeName).png"))
                try writePNG(cardImage, to: dirURL.appendingPathComponent("working-card-\(schemeName).png"))
                try writePNG(avatarImage, to: dirURL.appendingPathComponent("bot-avatar-\(schemeName).png"))
            }

            report[schemeName] = [
                "token_action_hex": hex(palette.action),
                "token_s1_hex": hex(palette.s1),
                "token_done_hex": hex(palette.done),
                "token_avatar_md": Double(AgentFlowComponentSize.avatarMd),
                "token_control_md": Double(AgentFlowComponentSize.controlMd),
                "rendered_result_button_bg_hex": buttonBgHex,
                "rendered_result_button_width": Double(buttonSize.width),
                "rendered_result_button_height": Double(buttonSize.height),
                "rendered_working_card_bg_hex": cardBgHex,
                "rendered_working_card_height": Double(cardSize.height),
                "rendered_bot_avatar_width": Double(avatarSize.width),
                "rendered_bot_avatar_height": Double(avatarSize.height),
                "rendered_bot_avatar_png_width": avatarImage.width,
                "rendered_bot_avatar_png_height": avatarImage.height,
                "rendered_status_pill_width": Double(pillSize.width),
                "rendered_status_pill_height": Double(pillSize.height)
            ]
        }

        if let probeDirPath, !probeDirPath.isEmpty {
            let outURL = URL(fileURLWithPath: probeDirPath, isDirectory: true)
                .appendingPathComponent("probe-metrics.json")
            let data = try JSONSerialization.data(
                withJSONObject: report,
                options: [.prettyPrinted, .sortedKeys]
            )
            try data.write(to: outURL)
        }
    }
    #endif
}
