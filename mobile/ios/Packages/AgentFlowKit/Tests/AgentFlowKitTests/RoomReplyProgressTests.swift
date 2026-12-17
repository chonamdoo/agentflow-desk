import AgentFlowDomain
import AgentFlowData
@testable import AgentFlowFeatures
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

    func testUnknownProgressAndPairFieldsHideOnlyTheProgress() throws {
        for (field, pair) in [("", ",\"unexpected\":true"), (",\"unexpected\":true", "")] {
            let json = #"{"roomId":"r","name":"visible","replyProgress":{"chainId":"c","complete":false,"pairs":[{"originMessageId":"q","recipientId":"a","executed":true,"handedOff":false,"replyMessageId":null\#(pair)}]\#(field)}}"#
            let detail = try JSONDecoder().decode(RoomEnvelopeDTO.self, from: Data(json.utf8))
            XCTAssertEqual(detail.room.name, "visible")
            XCTAssertNil(detail.room.replyProgress)
        }
    }

    @MainActor
    func testDetailAndCompletionArriveInEitherOrder() throws {
        for usageFirst in [true, false] {
            let initial = RoomSummary(id: "r", name: "old", mode: "normal", state: "ACTIVE", memberCount: 2, maxHops: 8, turnSeq: 1, activeChainId: "c")
            let order = RoomReadOrder()
            let store = RoomDetailStore(initialState: RoomDetailState(roomId: "r", room: initial), reducer: RoomDetailReducer()) { _, _ in }
            order.store = store
            let detail = order.start(.fetchRoom(roomId: "r"))
            let event = DeskRoomEvent.roomCompleted(roomId: "r", chainId: "c", state: "COMPLETED", turnSeq: 2, hopCount: 2)
            store.send(.realtimeEvent(event, receivedAt: Date()))
            let usage = order.start(.fetchCompletedUsage(roomId: "r"))
            let message = RoomMessage(messageId: "r4", roomId: "r", senderRole: .assistant, content: "last", turnSeq: 2)
            let incoming = initial.applying(RoomSummaryPatch(roomId: "r", name: "new"))
            var completed = RoomSummary(id: "r", name: "old", mode: "normal", state: "COMPLETED", memberCount: 2, maxHops: 8, turnSeq: 2, activeChainId: "c", activeChainTokensUsed: 12, activeChainTokenBudget: 100)
            completed.replyProgress = try make(true, true)
            if usageFirst { store.send(.completedUsageLoaded(completed)) }
            let resolved = try XCTUnwrap(order.resolve(incoming, for: detail))
            store.send(.loadedPage(room: resolved, page: RoomMessagesPage(roomId: "r", messages: [message])))
            XCTAssertTrue(order.acceptsUsage(usage))
            if !usageFirst { store.send(.completedUsageLoaded(completed)) }
            XCTAssertEqual(store.state.room?.messages.last?.messageId, "r4")
            XCTAssertEqual(store.state.room?.name, "new")
            XCTAssertEqual(store.state.room?.activeChainTokensUsed, 12)
            XCTAssertEqual(store.state.room?.replyProgress?.label, "답장 완료 4/4")
            _ = order.start(.fetchRoom(roomId: "other"))
            XCTAssertFalse(order.acceptsUsage(usage))
            XCTAssertNil(order.resolve(incoming, for: detail))
        }
    }

    @MainActor
    func testLateDetailFromAnotherChainCannotUndoCompletion() throws {
        for turn in [1, 2] {
            let initial = RoomSummary(id: "r", name: "old", mode: "normal", state: "ACTIVE", memberCount: 2, maxHops: 8, turnSeq: 1, activeChainId: "a")
            let store = RoomDetailStore(initialState: RoomDetailState(roomId: "r", room: initial), reducer: RoomDetailReducer()) { _, _ in }
            let order = RoomReadOrder()
            order.store = store
            let detail = order.start(.fetchRoom(roomId: "r"))
            let event = DeskRoomEvent.roomCompleted(roomId: "r", chainId: "c", state: "COMPLETED", turnSeq: 2, hopCount: 2)
            store.send(.realtimeEvent(event, receivedAt: Date()))
            let usage = order.start(.fetchCompletedUsage(roomId: "r"))
            var completed = try XCTUnwrap(store.state.room)
            completed.replyProgress = try make(true, true)
            store.send(.completedUsageLoaded(completed))
            order.recordUsage(usage, snapshot: completed)
            XCTAssertNil(order.resolve(initial.applying(RoomSummaryPatch(roomId: "r", turnSeq: turn)), for: detail))
            XCTAssertEqual(store.state.room?.activeChainId, "c")
            XCTAssertEqual(store.state.room?.replyProgress?.label, "답장 완료 4/4")
            store.send(.resetForConnectionChange)
            XCTAssertNil(order.resolve(completed, for: detail))
        }
    }

    @MainActor
    func testCurrentDetailSurvivesEventButCannotRestoreMissingPermission() throws {
        var detail = RoomSummary(id: "r", name: "new", mode: "normal", state: "COMPLETED", memberCount: 2, maxHops: 8, turnSeq: 2, activeChainId: "c")
        let completed = detail
        detail.replyProgress = try make(true, true)
        let store = RoomDetailStore(initialState: RoomDetailState(roomId: "r", room: completed), reducer: RoomDetailReducer()) { _, _ in }
        let order = RoomReadOrder()
        order.store = store
        let ticket = order.start(.fetchRoom(roomId: "r"))
        let usage = order.start(.fetchCompletedUsage(roomId: "r"))
        XCTAssertEqual(order.resolve(detail, for: ticket)?.replyProgress?.label, "답장 완료 4/4")
        for patch in [
            RoomSummaryPatch(roomId: "r", activeChainId: "old"),
            RoomSummaryPatch(roomId: "r", turnSeq: 1),
            RoomSummaryPatch(roomId: "r", state: "ACTIVE")
        ] {
            let stale = completed.applying(patch)
            order.recordUsage(usage, snapshot: stale)
            store.send(.completedUsageLoaded(stale))
            XCTAssertEqual(order.resolve(detail, for: ticket)?.replyProgress?.label, "답장 완료 4/4")
        }
        order.recordUsage(usage, snapshot: completed)
        store.send(.completedUsageLoaded(completed))
        XCTAssertNil(try XCTUnwrap(order.resolve(detail, for: ticket)).replyProgress)
    }

    func testCompletionClearsActiveChainAndRejectsDifferentPinnedEvidence() throws {
        var completed = RoomSummary(id: "r", name: "old", mode: "normal", state: "COMPLETED", memberCount: 2, maxHops: 8, turnSeq: 2)
        let incoming = completed.applying(RoomSummaryPatch(roomId: "r", name: "new", activeChainId: "a"))
        let merged = try XCTUnwrap(incoming.preservingCompletion(from: completed, usageReceived: false))
        XCTAssertEqual(merged.name, "new")
        XCTAssertNil(merged.activeChainId)
        completed.replyProgress = try make(true, true)
        XCTAssertNil(incoming.preservingCompletion(from: completed, usageReceived: true))
        let state = RoomDetailState(roomId: "r", room: completed)
        let old = DeskRoomEvent.roomCompleted(roomId: "r", chainId: "a", state: "COMPLETED", turnSeq: 2, hopCount: 2)
        let reducer = RoomDetailReducer()
        XCTAssertEqual(reducer.reduce(state: state, intent: .realtimeEvent(old, receivedAt: Date())).state, state)
        XCTAssertEqual(reducer.reduce(state: state, intent: .completedUsageLoaded(incoming)).state, state)
    }

    func testMissingReplyIdFieldIsNotExplicitNull() throws {
        let json = #"{"roomId":"r","name":"visible","replyProgress":{"chainId":"c","complete":false,"pairs":[{"originMessageId":"q","recipientId":"a","executed":true,"handedOff":false}]}}"#
        let detail = try JSONDecoder().decode(RoomEnvelopeDTO.self, from: Data(json.utf8))
        XCTAssertEqual(detail.room.name, "visible")
        XCTAssertNil(detail.room.replyProgress)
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

    func testCompletionWithoutAnActiveChainKeepsPinnedEvidence() throws {
        let room = RoomSummary(id: "r", name: "room", mode: "normal", state: "COMPLETED", memberCount: 2, maxHops: 8)
        let state = RoomDetailState(roomId: "r", room: room)
        var snapshot = room
        snapshot.replyProgress = try make(true, true)
        let result = RoomDetailReducer().reduce(state: state, intent: .completedUsageLoaded(snapshot))
        XCTAssertEqual(result.state.room?.replyProgress?.label, "답장 완료 4/4")
        let stale = snapshot.applying(RoomSummaryPatch(roomId: "r", activeChainId: "other"))
        let ignored = RoomDetailReducer().reduce(state: state, intent: .completedUsageLoaded(stale))
        XCTAssertNil(ignored.state.room?.replyProgress)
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
