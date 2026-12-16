import AgentFlowDesignSystem
import SwiftUI
import XCTest
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#elseif os(iOS)
import UIKit
#endif

final class ToolApprovalConfirmationLayoutTests: XCTestCase {
    private struct Screen {
        let name: String
        let size: CGSize
        let insets: EdgeInsets
    }

    private struct Measurement {
        let frames: [String: CGRect]
        let safeArea: CGRect
    }

    private static let screens: [Screen] = [
        Screen(name: "667x375", size: CGSize(width: 667, height: 375), insets: EdgeInsets()),
        Screen(name: "844x390", size: CGSize(width: 844, height: 390), insets: EdgeInsets(top: 0, leading: 47, bottom: 21, trailing: 47)),
        Screen(name: "932x430", size: CGSize(width: 932, height: 430), insets: EdgeInsets(top: 0, leading: 59, bottom: 21, trailing: 59)),
        Screen(name: "375x667", size: CGSize(width: 375, height: 667), insets: EdgeInsets(top: 20, leading: 0, bottom: 0, trailing: 0)),
        Screen(name: "390x844", size: CGSize(width: 390, height: 844), insets: EdgeInsets(top: 47, leading: 0, bottom: 34, trailing: 0)),
        Screen(name: "430x932", size: CGSize(width: 430, height: 932), insets: EdgeInsets(top: 59, leading: 0, bottom: 34, trailing: 0))
    ]

    private static let typeSizes: [DynamicTypeSize] = [.large, .accessibility2, .accessibility5]

    private static let longInput: String = {
        let lines = (0..<60).map { "  \"line\($0)\": \"/work/first/src/module\($0)/file.swift\"" }
        return "{\n" + lines.joined(separator: ",\n") + "\n}"
    }()

    @MainActor
    func testToolApprovalConfirmationButtonsStayInsideSafeArea() throws {
        var measured = 0
        for screen in Self.screens {
            for scheme in [ColorScheme.dark, .light] {
                for english in [false, true] {
                    for typeSize in Self.typeSizes {
                        for input in ["{\n  \"command\" : \"pwd\"\n}", Self.longInput] {
                            let context = "\(screen.name) \(scheme) en=\(english) type=\(typeSize) lines=\(input.split(separator: "\n").count)"
                            let result = Self.measure(screen: screen, scheme: scheme, english: english, typeSize: typeSize, input: input)
                            try Self.assertButtonsInsideSafeArea(result, screen: screen, context: context)
                            measured += 1
                        }
                    }
                }
            }
        }
        XCTAssertEqual(measured, Self.screens.count * 2 * 2 * Self.typeSizes.count * 2)
    }

    @MainActor
    private static func assertButtonsInsideSafeArea(_ result: Measurement, screen: Screen, context: String) throws {
        let expectedWidth = screen.size.width - screen.insets.leading - screen.insets.trailing
        let expectedHeight = screen.size.height - screen.insets.top - screen.insets.bottom
        XCTAssertLessThanOrEqual(result.safeArea.width, expectedWidth + 0.5, context)
        XCTAssertLessThanOrEqual(result.safeArea.height, expectedHeight + 0.5, context)
        let safe = try XCTUnwrap(result.frames[ToolApprovalConfirmationPanel.safeAreaFrameId], context)
        XCTAssertEqual(safe.width, result.safeArea.width, accuracy: 0.5, context)
        XCTAssertEqual(safe.height, result.safeArea.height, accuracy: 0.5, context)
        XCTAssertEqual(safe.minX, result.safeArea.minX, accuracy: 0.5, context)
        XCTAssertEqual(safe.minY, result.safeArea.minY, accuracy: 0.5, context)
        XCTAssertEqual(safe.maxX, result.safeArea.maxX, accuracy: 0.5, context)
        XCTAssertEqual(safe.maxY, result.safeArea.maxY, accuracy: 0.5, context)
        let approve = try XCTUnwrap(result.frames[ToolApprovalConfirmationPanel.approveId], context)
        let cancel = try XCTUnwrap(result.frames[ToolApprovalConfirmationPanel.cancelId], context)
        XCTAssertEqual(approve.height, cancel.height, accuracy: 0.5, context)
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

    @MainActor
    private static func panel(scheme: ColorScheme, english: Bool, typeSize: DynamicTypeSize, input: String, onFrames: @escaping @Sendable ([String: CGRect]) -> Void) -> some View {
        ToolApprovalConfirmationPanel(
            palette: AgentFlowPalette.resolved(for: scheme),
            english: english,
            summary: "Bash · s1\n프로젝트: public-first\n실행 폴더: /work/first/src",
            input: input,
            canConfirm: true,
            onApprove: {},
            onCancel: {}
        )
        .environment(\.colorScheme, scheme)
        .environment(\.dynamicTypeSize, typeSize)
        .onPreferenceChange(ToolApprovalConfirmationFrameKey.self, perform: onFrames)
    }

    private final class Box: @unchecked Sendable {
        var frames: [String: CGRect] = [:]
    }

    #if os(macOS)
    @MainActor
    private static func measure(screen: Screen, scheme: ColorScheme, english: Bool, typeSize: DynamicTypeSize, input: String) -> Measurement {
        let box = Box()
        let view = panel(scheme: scheme, english: english, typeSize: typeSize, input: input) { box.frames = $0 }
            .safeAreaPadding(screen.insets)
            .frame(width: screen.size.width, height: screen.size.height)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: screen.size)
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
        host.layoutSubtreeIfNeeded()
        let safeArea = CGRect(
            x: screen.insets.leading,
            y: screen.insets.top,
            width: screen.size.width - screen.insets.leading - screen.insets.trailing,
            height: screen.size.height - screen.insets.top - screen.insets.bottom
        )
        return Measurement(frames: box.frames, safeArea: safeArea)
    }
    #elseif os(iOS)
    @MainActor
    private static func measure(screen: Screen, scheme: ColorScheme, english: Bool, typeSize: DynamicTypeSize, input: String) -> Measurement {
        let box = Box()
        let host = UIHostingController(rootView: panel(scheme: scheme, english: english, typeSize: typeSize, input: input) { box.frames = $0 })
        host.additionalSafeAreaInsets = UIEdgeInsets(
            top: screen.insets.top,
            left: screen.insets.leading,
            bottom: screen.insets.bottom,
            right: screen.insets.trailing
        )
        let window = UIWindow(frame: CGRect(origin: .zero, size: screen.size))
        window.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
        window.rootViewController = host
        window.isHidden = false
        host.view.frame = window.bounds
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
        host.view.layoutIfNeeded()
        let safeArea = host.view.convert(host.view.safeAreaLayoutGuide.layoutFrame, to: window)
        window.isHidden = true
        window.rootViewController = nil
        return Measurement(frames: box.frames, safeArea: safeArea)
    }
    #endif
}
