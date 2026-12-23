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
}
