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
