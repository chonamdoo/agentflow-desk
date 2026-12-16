import AgentFlowDesignSystem
import SwiftUI
import XCTest
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

final class ToolApprovalConfirmationLayoutTests: XCTestCase {
    private struct Screen {
        let name: String
        let size: CGSize
        let insets: EdgeInsets
    }

    private static let screens: [Screen] = [
        Screen(name: "667x375", size: CGSize(width: 667, height: 375), insets: EdgeInsets()),
        Screen(name: "844x390", size: CGSize(width: 844, height: 390), insets: EdgeInsets(top: 0, leading: 47, bottom: 21, trailing: 47)),
        Screen(name: "932x430", size: CGSize(width: 932, height: 430), insets: EdgeInsets(top: 0, leading: 59, bottom: 21, trailing: 59)),
        Screen(name: "375x667", size: CGSize(width: 375, height: 667), insets: EdgeInsets(top: 20, leading: 0, bottom: 0, trailing: 0)),
        Screen(name: "390x844", size: CGSize(width: 390, height: 844), insets: EdgeInsets(top: 47, leading: 0, bottom: 34, trailing: 0)),
        Screen(name: "430x932", size: CGSize(width: 430, height: 932), insets: EdgeInsets(top: 59, leading: 0, bottom: 34, trailing: 0))
    ]

    private static let longInput: String = {
        let lines = (0..<60).map { "  \"line\($0)\": \"/work/first/src/module\($0)/file.swift\"" }
        return "{\n" + lines.joined(separator: ",\n") + "\n}"
    }()

    @MainActor
    func testToolApprovalConfirmationButtonsStayInsideSafeArea() throws {
        #if os(macOS)
        for screen in Self.screens {
            for scheme in [ColorScheme.dark, .light] {
                for english in [false, true] {
                    for input in ["{\n  \"command\" : \"pwd\"\n}", Self.longInput] {
                        let context = "\(screen.name) \(scheme) en=\(english) lines=\(input.split(separator: "\n").count)"
                        let frames = Self.measure(screen: screen, scheme: scheme, english: english, input: input)
                        let safe = try XCTUnwrap(frames[ToolApprovalConfirmationPanel.safeAreaFrameId], context)
                        XCTAssertEqual(safe.width, screen.size.width - screen.insets.leading - screen.insets.trailing, accuracy: 0.5, context)
                        XCTAssertEqual(safe.height, screen.size.height - screen.insets.top - screen.insets.bottom, accuracy: 0.5, context)
                        let approve = try XCTUnwrap(frames[ToolApprovalConfirmationPanel.approveId], context)
                        let cancel = try XCTUnwrap(frames[ToolApprovalConfirmationPanel.cancelId], context)
                        for (name, button) in [("approve", approve), ("cancel", cancel)] {
                            XCTAssertGreaterThanOrEqual(button.height, 44, "\(context) \(name)")
                            XCTAssertGreaterThanOrEqual(button.width, 44, "\(context) \(name)")
                            XCTAssertGreaterThanOrEqual(button.minX, safe.minX - 0.5, "\(context) \(name)")
                            XCTAssertLessThanOrEqual(button.maxX, safe.maxX + 0.5, "\(context) \(name)")
                            XCTAssertGreaterThanOrEqual(button.minY, safe.minY - 0.5, "\(context) \(name)")
                            XCTAssertLessThanOrEqual(button.maxY, safe.maxY + 0.5, "\(context) \(name)")
                        }
                        XCTAssertFalse(approve.insetBy(dx: 0.5, dy: 0.5).intersects(cancel.insetBy(dx: 0.5, dy: 0.5)), context)
                    }
                }
            }
        }
        #endif
    }

    #if os(macOS)
    @MainActor
    private static func measure(screen: Screen, scheme: ColorScheme, english: Bool, input: String) -> [String: CGRect] {
        final class Box: @unchecked Sendable {
            var frames: [String: CGRect] = [:]
        }
        let box = Box()
        let view = ToolApprovalConfirmationPanel(
            palette: AgentFlowPalette.resolved(for: scheme),
            english: english,
            summary: "Bash · s1\n프로젝트: public-first\n실행 폴더: /work/first/src",
            input: input,
            canConfirm: true,
            onApprove: {},
            onCancel: {}
        )
        .safeAreaPadding(screen.insets)
        .frame(width: screen.size.width, height: screen.size.height)
        .environment(\.colorScheme, scheme)
        .onPreferenceChange(ToolApprovalConfirmationFrameKey.self) { next in
            box.frames = next
        }
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: screen.size)
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
        host.layoutSubtreeIfNeeded()
        return box.frames
    }
    #endif
}
