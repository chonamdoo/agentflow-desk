import AgentFlowDomain
import AgentFlowData
import Foundation
import XCTest

final class RoomReplyProgressTests: XCTestCase {
    func testDecodesOptionalDegradationFieldsAndRejectsUnknownKeys() throws {
        let body: [String: Any] = [
            "roomId": "r",
            "replyProgress": [
                "chainId": "c",
                "complete": false,
                "settled": true,
                "result": "partial",
                "answeredCount": 1,
                "skippedCount": 1,
                "pairs": [
                    ["originMessageId": "q1", "recipientId": "a", "outcome": "answered", "executed": true, "handedOff": false, "replyMessageId": "r1", "resolvedAt": 1700000000000],
                    ["originMessageId": "q1", "recipientId": "b", "outcome": "skipped_quota", "executed": false, "handedOff": false, "replyMessageId": NSNull(), "retryAfter": "2026-12-30T00:00:00Z", "resolvedAt": 1700000000100]
                ]
            ]
        ]
        let decoded = try XCTUnwrap(JSONDecoder().decode(RoomEnvelopeDTO.self, from: JSONSerialization.data(withJSONObject: body)).room.replyProgress)
        XCTAssertEqual(decoded.settled, true)
        XCTAssertEqual(decoded.result, "partial")
        XCTAssertEqual(decoded.answeredCount, 1)
        XCTAssertEqual(decoded.skippedCount, 1)
        XCTAssertEqual(decoded.pairs[1].outcome, "skipped_quota")
        XCTAssertEqual(decoded.pairs[1].retryAfter, "2026-12-30T00:00:00Z")
        XCTAssertEqual(decoded.pairs[1].resolvedAt, 1700000000100)

        var unknown = body
        var progress = unknown["replyProgress"] as! [String: Any]
        progress["unexpected"] = true
        unknown["replyProgress"] = progress
        XCTAssertNil(try JSONDecoder().decode(RoomEnvelopeDTO.self, from: JSONSerialization.data(withJSONObject: unknown)).room.replyProgress)
    }
}
