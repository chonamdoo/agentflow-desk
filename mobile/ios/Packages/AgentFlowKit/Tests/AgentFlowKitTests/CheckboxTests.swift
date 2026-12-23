#if os(macOS)
import AppKit
#endif
import SwiftUI
import XCTest
@testable import AgentFlowDesignSystem

@MainActor
final class CheckboxTests: XCTestCase {
    private func size(_ view: some View) throws -> CGSize {
        let renderer = ImageRenderer(content: view)
        renderer.scale = 1
        let image = try XCTUnwrap(renderer.cgImage)
        return CGSize(width: image.width, height: image.height)
    }

    func testTheBoxIsTheSameSizeOnAndOff() throws {
        XCTAssertEqual(try size(SurfaceCheckbox(isOn: true)), CGSize(width: 20, height: 20))
        XCTAssertEqual(try size(SurfaceCheckbox(isOn: false)), CGSize(width: 20, height: 20))
        XCTAssertLessThanOrEqual(AgentFlowRadius.checkbox, 6)
    }

    private func pixels(_ view: some View, _ colorScheme: ColorScheme) throws -> [[UInt8]] {
        let renderer = ImageRenderer(content: view.environment(\.colorScheme, colorScheme))
        renderer.scale = 4
        let image = try XCTUnwrap(renderer.cgImage)
        var bytes = [UInt8](repeating: 0, count: image.width * image.height * 4)
        let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        try bytes.withUnsafeMutableBytes { buffer in
            let context = try XCTUnwrap(CGContext(
                data: buffer.baseAddress,
                width: image.width,
                height: image.height,
                bitsPerComponent: 8,
                bytesPerRow: image.width * 4,
                space: space,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ))
            context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        }
        return stride(from: 0, to: bytes.count, by: 4).map { Array(bytes[$0 ..< $0 + 4]) }
    }

    func testTheBoxUsesTheActionColorsWhenOnAndTheQuietTextColorWhenOff() throws {
        let row = 40 * 80
        for colorScheme in [ColorScheme.light, .dark] {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            func painted(_ color: Color) throws -> [UInt8] {
                try pixels(color.frame(width: 20, height: 20), colorScheme)[row + 40]
            }
            let on = try pixels(SurfaceCheckbox(isOn: true), colorScheme)
            let off = try pixels(SurfaceCheckbox(isOn: false), colorScheme)
            let ink = try painted(palette.actionInk)
            XCTAssertEqual(on[row + 10], try painted(palette.action))
            XCTAssertTrue(on.contains(ink))
            XCTAssertEqual(off[row + 2], try painted(palette.fg3))
            XCTAssertEqual(off[row + 40], [0, 0, 0, 0])
        }
    }

    func testAChecklistRowIsTallEnoughToTap() throws {
        let row = Toggle("항목", isOn: .constant(true)).toggleStyle(SurfaceCheckboxStyle()).frame(width: 280)
        XCTAssertGreaterThanOrEqual(try size(row).height, 44)
    }

    #if os(macOS)
    private struct Checklist: View {
        @State var isOn: Bool
        let enabled: Bool
        let changed: (Bool) -> Void

        var body: some View {
            Toggle("문구 확인", isOn: $isOn)
                .toggleStyle(SurfaceCheckboxStyle())
                .environment(\.isEnabled, enabled)
                .accessibilityIdentifier("item")
                .onChange(of: isOn) { changed($1) }
        }
    }

    private func click(_ row: Checklist, at positions: [CGFloat]) throws {
        let host = NSHostingView(rootView: row.frame(width: 320, height: 96))
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 96),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = host
        window.makeKeyAndOrderFront(nil)
        defer { window.close() }
        func settle() {
            host.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        }
        settle()
        for x in positions {
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                let event = try XCTUnwrap(NSEvent.mouseEvent(
                    with: type,
                    location: host.convert(NSPoint(x: x, y: 48), to: nil),
                    modifierFlags: [],
                    timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber,
                    context: nil,
                    eventNumber: 0,
                    clickCount: 1,
                    pressure: 1
                ))
                window.sendEvent(event)
                settle()
            }
        }
    }

    func testClickingTheWordsOrTheEmptyEndOfARowTurnsItOnAndOff() throws {
        var changes: [Bool] = []
        try click(Checklist(isOn: false, enabled: true) { changes.append($0) }, at: [40, 300])
        XCTAssertEqual(changes, [true, false])
        try click(Checklist(isOn: true, enabled: false) { changes.append($0) }, at: [40, 300])
        XCTAssertEqual(changes, [true, false])
    }

    func testPressingARowTurnsItOnAndOffAgain() {
        var changes: [Bool] = []
        let screen = RenderedScreen(Checklist(isOn: false, enabled: true) { changes.append($0) }, width: 320)
        defer { screen.close() }
        screen.press("item")
        screen.press("item")
        XCTAssertEqual(changes, [true, false])
    }

    func testARowThatIsTurnedOffCannotBePressed() {
        for colorScheme in [ColorScheme.light, .dark] {
            let screen = RenderedScreen(Checklist(isOn: true, enabled: false) { _ in XCTFail("바뀌었습니다") }, colorScheme: colorScheme, width: 320)
            screen.assertDisabled("item")
            screen.close()
        }
    }
    #endif
}
