@testable import AgentFlowFeatures
import Foundation
import XCTest

final class TurnTimingHarnessTests: XCTestCase {
    func testTheClockLineShowsOnlyWithAUsableTurnAndCanBeSwitchedOff() {
        let renderer = SessionSupplementRenderer()
        let now = Date(timeIntervalSince1970: 1_000 + 12 * 60)
        let running = #"{"turnId":"t-1","startedAtMs":1000000,"budgetMs":3600000}"#

        XCTAssertEqual(
            renderer.turnTimingLine(json: running, now: now, isIsolated: false),
            "이번 답 12분 경과 · 시간 한도까지 48분 남음"
        )
        XCTAssertEqual(
            renderer.turnTimingLine(json: #"{"turnId":"t-1","startedAtMs":1000000,"budgetSource":"queued_not_started"}"#, now: now, isIsolated: false),
            "차례를 기다리는 중 · 아직 시작 전"
        )
        XCTAssertNil(renderer.turnTimingLine(json: #"{"turnId":"t-1","startedAtMs":1000000}"#, now: now, isIsolated: false))
        XCTAssertNil(renderer.turnTimingLine(json: #"{"turnId":" ","startedAtMs":1000000}"#, now: now, isIsolated: false))
        XCTAssertNil(renderer.turnTimingLine(json: "{}", now: now, isIsolated: false))
        XCTAssertNil(renderer.turnTimingLine(json: running, now: now, isIsolated: true))
    }
}
