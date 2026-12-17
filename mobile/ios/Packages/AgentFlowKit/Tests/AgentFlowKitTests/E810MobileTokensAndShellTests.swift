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

    func testPaletteMatchesSharedMobileTokens() {
        XCTAssertEqual(hex(AgentFlowPalette.dark.drawerSurface), "#161c26")
        XCTAssertEqual(hex(AgentFlowPalette.light.drawerSurface), "#f6f8fb")
        XCTAssertEqual(hex(AgentFlowPalette.dark.bg), "#10141c")
        XCTAssertEqual(hex(AgentFlowPalette.dark.s1), "#19212d")
        XCTAssertEqual(hex(AgentFlowPalette.dark.s2), "#202938")
        XCTAssertEqual(hex(AgentFlowPalette.dark.s3), "#23272e")
        XCTAssertEqual(hex(AgentFlowPalette.dark.line), "#394557")
        XCTAssertEqual(hex(AgentFlowPalette.dark.accent), "#95bcff")
        XCTAssertEqual(hex(AgentFlowPalette.dark.action), "#eceef2")
        XCTAssertEqual(hex(AgentFlowPalette.dark.actionInk), "#12151a")
        XCTAssertEqual(hex(AgentFlowPalette.dark.accentTint), "#21385d")
        XCTAssertEqual(hex(AgentFlowPalette.dark.accentTintInk), "#a4c8ff")
        XCTAssertEqual(hex(AgentFlowPalette.dark.userBubbleBg), "#202938")
        XCTAssertEqual(hex(AgentFlowPalette.dark.stopBg), "#452f38")
        XCTAssertEqual(hex(AgentFlowPalette.dark.stopFg), "#ffc3be")

        XCTAssertEqual(hex(AgentFlowPalette.light.bg), "#f6f8fb")
        XCTAssertEqual(hex(AgentFlowPalette.light.s1), "#ffffff")
        XCTAssertEqual(hex(AgentFlowPalette.light.line), "#d6dee9")
        XCTAssertEqual(hex(AgentFlowPalette.light.fg), "#181c23")
        XCTAssertEqual(hex(AgentFlowPalette.light.fg2), "#343a45")
        XCTAssertEqual(hex(AgentFlowPalette.light.fg3), "#505866")
        XCTAssertEqual(hex(AgentFlowPalette.light.fg4), "#606876")
        XCTAssertEqual(hex(AgentFlowPalette.light.hl2), "#ffffff")
        XCTAssertEqual(hex(AgentFlowPalette.light.stopBg), "#f6e2e4")
        XCTAssertEqual(hex(AgentFlowPalette.light.stopFg), "#b91c22")
        XCTAssertEqual(hex(AgentFlowPalette.light.accent), "#2a58ae")
        XCTAssertEqual(hex(AgentFlowPalette.light.action), "#21252b")
        XCTAssertEqual(hex(AgentFlowPalette.light.actionInk), "#ffffff")
        XCTAssertEqual(hex(AgentFlowPalette.light.accentTint), "#e3ecff")
        XCTAssertEqual(hex(AgentFlowPalette.light.accentTintInk), "#224b9b")
        XCTAssertEqual(
            AgentFlowPalette.light.agents.map { hex($0) },
            ["#4f6eb7", "#007a94", "#a23860", "#525c70", "#ab4111", "#4b7118", "#806300"]
        )
    }

    func testMobileShellGeometryAtCompactAndRegularWidths() {
        XCTAssertEqual(hex(AgentFlowPalette.dark.homeCanvas), "#10141c")
        XCTAssertEqual(hex(AgentFlowPalette.light.homeCanvas), "#ffffff")
        XCTAssertEqual(AgentFlowLayout.tabBarTopPadding + AgentFlowLayout.composerBottomInset, 11)
        XCTAssertEqual(AgentFlowLayout.tabBarItemHeight, 49)
        XCTAssertEqual(AgentFlowLayout.tabBarItemGap, 2)
        XCTAssertEqual(AgentFlowLayout.tabBarInset, 6)
        XCTAssertEqual(AgentFlowLayout.composerHeight, 111)
        XCTAssertEqual(AgentFlowLayout.composerHorizontalInset, 13)
        XCTAssertEqual(AgentFlowLayout.statusDotDiameter, 11)
        XCTAssertEqual(AgentFlowLayout.starterHeight, 60)
        XCTAssertEqual(AgentFlowLayout.startHeadingSize(width: 320), 20)
        XCTAssertEqual(AgentFlowLayout.startHeadingSize(width: 390), 21.45, accuracy: 0.01)
        XCTAssertEqual(AgentFlowLayout.startHeadingLineHeight(width: 390), 28.96, accuracy: 0.01)
        XCTAssertEqual(AgentFlowLayout.startHeadingSize(width: 768), 26)
    }

    @MainActor
    func testStartHeadingScalesAfterClampingAtBothViewportLimits() {
        for width in [CGFloat(320), 390, 768] {
            let base = AgentFlowFont.startHeading(width: width, scaledTitle: AgentFlowTypeSize.title)
            let enlarged = AgentFlowFont.startHeading(width: width, scaledTitle: AgentFlowTypeSize.title * 2)
            XCTAssertNotEqual(base.font, enlarged.font)
            XCTAssertGreaterThanOrEqual(enlarged.lineSpacing, 0)
            XCTAssertEqual(enlarged.lineHeight, base.lineHeight * 2, accuracy: 0.01)
        }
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
        XCTAssertEqual(AgentFlowLayout.tabBarBottomPadding, 12)
        XCTAssertEqual(AgentFlowLayout.controlMinHeight, 48)
    }

    #if os(macOS)
    @MainActor
    func testCommonShellComponentsMeasureAgainstE810MobileDimensions() {
        XCTAssertEqual(UserFacingCopy.conversationsTitle, "대화")
        for scheme in [ColorScheme.dark, ColorScheme.light] {
            let tabBar = AgentFlowTabBar(selection: .bots, confirmationsBadgeCount: 0) { _ in }
                .frame(width: 390)
                .fixedSize(horizontal: false, vertical: true)
                .environment(\.colorScheme, scheme)
            let tabBarSize = NSHostingController(rootView: tabBar)
                .sizeThatFits(in: CGSize(width: 390, height: CGFloat.greatestFiniteMagnitude))
            XCTAssertEqual(tabBarSize.width, 390, accuracy: 0.5)
            XCTAssertEqual(tabBarSize.height, 76, accuracy: 0.5)

            let header = AgentFlowMobileHeader(
                title: UserFacingCopy.conversationsTitle,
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
