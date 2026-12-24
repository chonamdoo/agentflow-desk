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

    func testStartHeadingClampingAtViewportLimits() {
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

    #if os(macOS)
    private struct PixelRow {
        let bytes: [UInt8]

        func extent(of color: Color) -> ClosedRange<Int>? {
            let resolved = color.resolve(in: EnvironmentValues())
            let target = [resolved.red, resolved.green, resolved.blue].map { Int((Double($0) * 255).rounded()) }
            let matches = (0..<(bytes.count / 4)).filter { x in
                (0..<3).allSatisfy { abs(Int(bytes[x * 4 + $0]) - target[$0]) <= 1 }
            }
            guard let first = matches.first, let last = matches.last else { return nil }
            return first...last
        }
    }

    private func pixelRow(_ image: CGImage, y: Int) throws -> PixelRow {
        let bytesPerRow = image.width * 4
        var bytes = [UInt8](repeating: 0, count: bytesPerRow * image.height)
        let colorSpace = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        try bytes.withUnsafeMutableBytes { buffer in
            let context = try XCTUnwrap(CGContext(
                data: buffer.baseAddress,
                width: image.width,
                height: image.height,
                bitsPerComponent: 8,
                bytesPerRow: bytesPerRow,
                space: colorSpace,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ))
            context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        }
        return PixelRow(bytes: Array(bytes[(y * bytesPerRow)..<((y + 1) * bytesPerRow)]))
    }

    @MainActor
    func testPhoneTabsShareTabBarWidthAtCompactAndRegularWidths() throws {
        let tabs = AgentFlowTabLayout.phone.destinations
        XCTAssertEqual(tabs, [.home, .confirmations, .projects])
        let scale: CGFloat = 2
        let leading = AgentFlowLayout.tabBarHorizontalMargin + AgentFlowLayout.tabBarInset
        let gap = AgentFlowLayout.tabBarItemGap
        let centerY = AgentFlowLayout.tabBarTopPadding + AgentFlowLayout.tabBarInset + AgentFlowLayout.tabBarItemHeight / 2

        for scheme in [ColorScheme.dark, .light] {
            let selectedFill = AgentFlowPalette.resolved(for: scheme).tileBg
            for width in [CGFloat(320), 360, 390] {
                let itemWidth = (width - 2 * leading - CGFloat(tabs.count - 1) * gap) / CGFloat(tabs.count)
                XCTAssertGreaterThanOrEqual(itemWidth, 44)
                for (index, tab) in tabs.enumerated() {
                    let name = "\(tab.rawValue) \(scheme) \(width)"
                    let renderer = ImageRenderer(
                        content: AgentFlowTabBar(selection: tab, confirmationsBadgeCount: 120) { _ in }
                            .frame(width: width)
                            .environment(\.colorScheme, scheme)
                    )
                    renderer.scale = scale
                    let image = try XCTUnwrap(renderer.cgImage, name)
                    XCTAssertEqual(CGFloat(image.width), width * scale, accuracy: 1, name)

                    let row = try pixelRow(image, y: Int(centerY * scale))
                    let extent = try XCTUnwrap(row.extent(of: selectedFill), name)
                    let expectedLeft = leading + CGFloat(index) * (itemWidth + gap) + AgentFlowBorder.hairline
                    let expectedRight = expectedLeft + itemWidth - 2 * AgentFlowBorder.hairline
                    XCTAssertEqual(CGFloat(extent.lowerBound) / scale, expectedLeft, accuracy: 1.5, name)
                    XCTAssertEqual(CGFloat(extent.upperBound + 1) / scale, expectedRight, accuracy: 1.5, name)
                }
            }
        }
    }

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
