import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

final class E810MobileTokensAndShellTests: XCTestCase {
    private func hex(_ color: Color) -> String {
        let resolved = color.resolve(in: EnvironmentValues())
        let r = Int((Double(resolved.red) * 255).rounded())
        let g = Int((Double(resolved.green) * 255).rounded())
        let b = Int((Double(resolved.blue) * 255).rounded())
        return String(format: "#%02x%02x%02x", r, g, b)
    }

    func testE810PaletteMatchesMobileHtmlAndUpdatesCssSpec() {
        XCTAssertEqual(hex(AgentFlowPalette.dark.bg), "#1b1a21")
        XCTAssertEqual(hex(AgentFlowPalette.dark.s1), "#27262f")
        XCTAssertEqual(hex(AgentFlowPalette.dark.s2), "#2b2a35")
        XCTAssertEqual(hex(AgentFlowPalette.dark.s3), "#34323f")
        XCTAssertEqual(hex(AgentFlowPalette.dark.line), "#393741")
        XCTAssertEqual(hex(AgentFlowPalette.dark.accent), "#c9afff")
        XCTAssertEqual(hex(AgentFlowPalette.dark.action), "#bb9af9")
        XCTAssertEqual(hex(AgentFlowPalette.dark.actionInk), "#241932")
        XCTAssertEqual(hex(AgentFlowPalette.dark.accentTint), "#403359")
        XCTAssertEqual(hex(AgentFlowPalette.dark.accentTintInk), "#c9afff")
        XCTAssertEqual(hex(AgentFlowPalette.dark.userBubbleBg), "#483665")
        XCTAssertEqual(hex(AgentFlowPalette.dark.stopBg), "#452f38")
        XCTAssertEqual(hex(AgentFlowPalette.dark.stopFg), "#ffc3be")

        XCTAssertEqual(hex(AgentFlowPalette.light.bg), "#f5f4fa")
        XCTAssertEqual(hex(AgentFlowPalette.light.s1), "#ffffff")
        XCTAssertEqual(hex(AgentFlowPalette.light.line), "#dedbe9")
        XCTAssertEqual(hex(AgentFlowPalette.light.fg), "#231e30")
        XCTAssertEqual(hex(AgentFlowPalette.light.fg2), "#353044")
        XCTAssertEqual(hex(AgentFlowPalette.light.fg3), "#5f5a70")
        XCTAssertEqual(hex(AgentFlowPalette.light.fg4), "#706c80")
        XCTAssertEqual(hex(AgentFlowPalette.light.hl2), "#ffffff")
        XCTAssertEqual(hex(AgentFlowPalette.light.stopBg), "#f6e2e4")
        XCTAssertEqual(hex(AgentFlowPalette.light.stopFg), "#b91c22")
        XCTAssertEqual(hex(AgentFlowPalette.light.accent), "#6945aa")
        XCTAssertEqual(hex(AgentFlowPalette.light.action), "#6745bf")
        XCTAssertEqual(hex(AgentFlowPalette.light.actionInk), "#ffffff")
        XCTAssertEqual(hex(AgentFlowPalette.light.accentTint), "#e2d6fc")
        XCTAssertEqual(hex(AgentFlowPalette.light.accentTintInk), "#4c2e86")
        XCTAssertEqual(
            AgentFlowPalette.light.agents.map { hex($0) },
            ["#00768f", "#6f49b5", "#9a5a10", "#ad3b67", "#375bb5", "#0d6e3b", "#6945aa"]
        )
    }

    func testE810RadiusAndLayoutShellConstants() {
        XCTAssertEqual(AgentFlowRadius.xs, 8)
        XCTAssertEqual(AgentFlowRadius.sm, 10)
        XCTAssertEqual(AgentFlowRadius.md, 15)
        XCTAssertEqual(AgentFlowRadius.lg, 18)
        XCTAssertEqual(AgentFlowRadius.xl, 20)
        XCTAssertEqual(AgentFlowRadius.xl2, 28)
        XCTAssertEqual(AgentFlowLayout.headerMinHeight, 74)
        XCTAssertEqual(AgentFlowLayout.headerHorizontalPadding, 18)
        XCTAssertEqual(AgentFlowLayout.headerVerticalPadding, 12)
        XCTAssertEqual(AgentFlowLayout.screenHorizontalPadding, 20)
        XCTAssertEqual(AgentFlowLayout.tabBarHorizontalMargin, 14)
        XCTAssertEqual(AgentFlowLayout.tabBarBottomPadding, 14)
        XCTAssertEqual(AgentFlowLayout.controlMinHeight, 48)
    }

    #if os(macOS)
    @MainActor
    func testCommonShellComponentsMeasureAgainstE810MobileDimensions() {
        for scheme in [ColorScheme.dark, ColorScheme.light] {
            let tabBar = AgentFlowTabBar(selection: .bots, confirmationsBadgeCount: 0) { _ in }
                .frame(width: 390)
                .fixedSize(horizontal: false, vertical: true)
                .environment(\.colorScheme, scheme)
            let tabBarSize = NSHostingController(rootView: tabBar)
                .sizeThatFits(in: CGSize(width: 390, height: CGFloat.greatestFiniteMagnitude))
            XCTAssertEqual(tabBarSize.width, 390, accuracy: 0.5)
            XCTAssertEqual(tabBarSize.height, 88, accuracy: 0.5)

            let header = AgentFlowMobileHeader(
                title: "내 봇",
                subtitle: "PR 리뷰 · UI 디자인",
                leading: { AgentFlowCircleIconButton(systemName: "arrow.left", accessibilityLabel: "뒤로") {} },
                trailing: { AgentFlowCircleIconButton(systemName: "plus", accessibilityLabel: "추가") {} }
            )
            .frame(width: 390)
            .fixedSize(horizontal: false, vertical: true)
            .environment(\.colorScheme, scheme)
            let headerSize = NSHostingController(rootView: header)
                .sizeThatFits(in: CGSize(width: 390, height: CGFloat.greatestFiniteMagnitude))
            XCTAssertEqual(headerSize.width, 390, accuracy: 0.5)
            XCTAssertGreaterThanOrEqual(headerSize.height, 74)

            let primaryButton = Button("그룹 만들기") {}
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .frame(width: 350)
                .fixedSize(horizontal: false, vertical: true)
                .environment(\.colorScheme, scheme)
            let buttonSize = NSHostingController(rootView: primaryButton)
                .sizeThatFits(in: CGSize(width: 350, height: CGFloat.greatestFiniteMagnitude))
            XCTAssertEqual(buttonSize.width, 350, accuracy: 0.5)
            XCTAssertGreaterThanOrEqual(buttonSize.height, 48)

            let groupedBox = AgentFlowGroupedBox {
                VStack(alignment: .leading, spacing: 0) {
                    Text("딥 드릴").padding(.vertical, 11).padding(.horizontal, 13).frame(minHeight: 68, alignment: .leading)
                    AgentFlowGroupedRowDivider()
                    Text("PR 리뷰").padding(.vertical, 11).padding(.horizontal, 13).frame(minHeight: 68, alignment: .leading)
                }
            }
            .frame(width: 350)
            .fixedSize(horizontal: false, vertical: true)
            .environment(\.colorScheme, scheme)
            let boxSize = NSHostingController(rootView: groupedBox)
                .sizeThatFits(in: CGSize(width: 350, height: CGFloat.greatestFiniteMagnitude))
            XCTAssertEqual(boxSize.width, 350, accuracy: 0.5)
            XCTAssertGreaterThanOrEqual(boxSize.height, 137)
        }
    }
    #endif
}
