import AgentFlowDomain
import AgentFlowData
import Foundation
import XCTest

final class RoomReplyProgressTests: XCTestCase {
    private func make(_ all: Bool, _ complete: Bool, duplicate: Bool = false) throws -> RoomReplyProgress {
        let pairs: [[String: Any]] = [
            ["originMessageId": "q2", "recipientId": "a", "executed": true, "handedOff": false, "replyMessageId": "r2"],
            ["originMessageId": "q1", "recipientId": "a", "executed": true, "handedOff": false, "replyMessageId": "r1"],
            ["originMessageId": "q1", "recipientId": "b", "executed": true, "handedOff": true, "replyMessageId": all ? "r3" as Any : NSNull()],
            ["originMessageId": "q2", "recipientId": "b", "executed": true, "handedOff": false, "replyMessageId": all ? (duplicate ? "r2" : "r4") as Any : NSNull()]
        ]
        let body: [String: Any] = ["roomId": "r", "replyProgress": ["chainId": "c", "pairs": pairs, "complete": complete]]
        let data = try JSONSerialization.data(withJSONObject: body)
        return try XCTUnwrap(JSONDecoder().decode(RoomEnvelopeDTO.self, from: data).room.replyProgress)
    }

    func testOnlyDistinctVerifiedRepliesCount() throws {
        let progress = try make(false, false)
        XCTAssertTrue(progress.matches("c"))
        XCTAssertEqual(progress.label, "답장 2/4")
        XCTAssertEqual(progress.pairs.first { $0.replyMessageId == "r2" }?.originMessageId, "q2")
        XCTAssertEqual(progress.pairs[2].label(name: "B"), "B · 실행 확인 · 인계 확인 · 답장 미확인")
        XCTAssertEqual(try make(true, false).label, "답장 4/4")
        XCTAssertEqual(try make(true, true).label, "답장 완료 4/4")
        XCTAssertFalse(try make(false, true).matches("c"))
        XCTAssertFalse(try make(true, true, duplicate: true).matches("c"))
        XCTAssertFalse(progress.matches("another"))
    }

    func testLegacyCompletionReloadsOnlyCurrentChain() throws {
        let frame = #"{"type":"room.chain_completed","payload":{"roomId":"r","chainId":"c","turnSeq":1}}"#
        var room = RoomSummary(id: "r", name: "room", mode: "normal", state: "ACTIVE", memberCount: 2, maxHops: 8, turnSeq: 1, activeChainId: "c")
        room.replyProgress = try make(false, false)
        let reducer = RoomDetailReducer()
        let state = RoomDetailState(roomId: "r", room: room)
        let older = frame.replacingOccurrences(of: #""c""#, with: #""old""#)
        let old = try XCTUnwrap(DeskRealtimeFrameParser.parseRoomEvents(from: Data(older.utf8)).first)
        XCTAssertEqual(reducer.reduce(state: state, intent: .realtimeEvent(old, receivedAt: Date())).state, state)
        let event = try XCTUnwrap(DeskRealtimeFrameParser.parseRoomEvents(from: Data(frame.utf8)).first)
        let result = reducer.reduce(state: state, intent: .realtimeEvent(event, receivedAt: Date()))
        XCTAssertNil(result.state.room?.replyProgress)
        XCTAssertEqual(result.effects, [.fetchCompletedUsage(roomId: "r")])
        var snapshot = try XCTUnwrap(result.state.room)
        snapshot.replyProgress = try make(true, true)
        let refreshed = reducer.reduce(state: result.state, intent: .completedUsageLoaded(snapshot))
        XCTAssertEqual(refreshed.state.room?.replyProgress?.label, "답장 완료 4/4")
    }

    func testReconnectionAndMissingDetailClearProgress() throws {
        var room = RoomSummary(id: "r", name: "room", mode: "normal", state: "COMPLETED", memberCount: 2, maxHops: 8, activeChainId: "c")
        room.replyProgress = try make(true, true)
        let reducer = RoomDetailReducer()
        let state = RoomDetailState(roomId: "r", room: room)
        XCTAssertEqual(state.room?.replyProgress?.label, "답장 완료 4/4")
        let resync = reducer.reduce(state: state, intent: .realtimeEvent(.resync(roomId: "r"), receivedAt: Date()))
        XCTAssertNil(resync.state.room?.replyProgress)
        XCTAssertEqual(resync.effects, [.fetchRoom(roomId: "r")])
        XCTAssertNil(reducer.reduce(state: state, intent: .loadFailed("denied", roomId: "r")).state.room?.replyProgress)
        room.replyProgress = nil
        XCTAssertNil(reducer.reduce(state: state, intent: .loaded(room)).state.room?.replyProgress)
    }
}
