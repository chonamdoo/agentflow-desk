@testable import AgentFlowFeatures
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

@MainActor
final class QuietHoursFootnoteTests: XCTestCase {
    func testTheNoteSaysAlertsFromTheComputerCanStillSound() {
        XCTAssertEqual(
            QuietHoursFootnote.text,
            "이 시간에는 이 iPhone이 스스로 만드는 알림을 울리지 않고 대기함에만 쌓습니다. "
                + "컴퓨터가 보내는 알림은 앱을 보고 있어도 이 시간에 소리와 함께 올 수 있습니다."
        )
    }

    func testTheNoteWrapsInsideANarrowPhoneWithLargeText() {
        #if canImport(AppKit)
        let note = NSHostingController(
            rootView: QuietHoursFootnote().environment(\.dynamicTypeSize, .accessibility5).frame(width: 320)
        ).sizeThatFits(in: CGSize(width: 320, height: 2400))
        let oneLine = NSHostingController(
            rootView: Text("조용한 시간").environment(\.dynamicTypeSize, .accessibility5)
        ).sizeThatFits(in: CGSize(width: 320, height: 2400))
        XCTAssertLessThanOrEqual(note.width, 320.5)
        XCTAssertGreaterThan(note.height, oneLine.height * 2)
        #endif
    }
}
