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
    func testDetailDuringEditKeepsProgressAndPreventsReplacingObservedMembers() throws {
        let base = RoomSummary(
            id: "r", name: "방", mode: "normal", state: "COMPLETED", memberCount: 2, maxHops: 8,
            turnSeq: 7, activeChainId: "c", members: ["a", "b"],
            messages: [RoomMessage(messageId: "one", roomId: "r", senderRole: .user, content: "진행 중")]
        )
        let store = RoomDetailStore(initialState: RoomDetailState(roomId: "r", room: base), reducer: RoomDetailReducer()) { _, _ in }
        let order = RoomReadOrder()
        order.store = store
        let ticket = order.start(.fetchRoom(roomId: "r"))
        let request = UUID()
        store.send(.readMembers(roomId: "r", request: request))
        store.send(.receivedMembers(request: request, room: base))
        store.send(.updateMembers(name: base.name, botIds: ["a", "b", "d"], mode: base.mode, request: request))
        XCTAssertTrue(store.state.canReplaceMembers(request: request, snapshot: base))
        _ = order.start(.fetchCompletedUsage(roomId: "r"))
        var extra = base.applying(RoomSummaryPatch(roomId: "r", members: ["a", "b", "c"]))
        extra.replyProgress = try make(true, true)
        order.observe(extra)
        let detail = try XCTUnwrap(order.resolve(extra, for: ticket))
        store.send(.loaded(detail))
        XCTAssertEqual(store.state.room?.replyProgress?.label, "답장 완료 4/4")
        XCTAssertFalse(store.state.canReplaceMembers(request: request, snapshot: base))
        XCTAssertEqual(store.state.memberRead?.changed, true)
        XCTAssertEqual(store.state.memberRead?.source, base)
        store.send(.closeMembers(request: request))
        store.send(.updateFailed("다시 확인", request: request, conflict: true))
        let slow = order.start(.fetchRoom(roomId: "r"))
        order.observe(base)
        let fresh = UUID()
        store.send(.readMembers(roomId: "r", request: fresh))
        order.observe(extra)
        store.send(.refresh)
        store.send(.receivedMembers(request: fresh, room: extra))
        XCTAssertEqual(store.state.memberRead?.source, extra)
        let late = try XCTUnwrap(order.resolve(base, for: slow))
        store.send(.loaded(late))
        XCTAssertEqual(store.state.room?.members, extra.members)
        XCTAssertEqual(store.state.memberRead?.changed, false)
        let card = RoomCardCommitResult(room: base)
        store.send(.ownerCardCommitted(cardId: "approval", result: card, detailObserved: true))
        store.send(.messageSent(base, roomId: base.id, detailObserved: true))
        XCTAssertEqual(store.state.room?.members, extra.members)
        XCTAssertEqual(store.state.memberRead?.changed, false)
        XCTAssertEqual(order.listAfterDetail(base, atReceipt: base, current: base)?.members, extra.members)
        store.send(.updateMembers(name: extra.name, botIds: extra.members + ["d"], mode: extra.mode, request: fresh))
        store.send(.open(roomId: "other"))
        store.send(.ownerCardCommitted(cardId: "approval", result: card, detailObserved: true))
        XCTAssertTrue(store.state.canReplaceMembers(request: fresh, snapshot: extra))
        XCTAssertEqual(order.listAfterDetail(base, atReceipt: base, current: extra)?.members, extra.members)
        XCTAssertNil(order.listAfterDetail(base, atReceipt: base, current: nil))
        store.send(.open(roomId: base.id))
        store.send(.ownerCardCommitted(cardId: "approval", result: card, detailObserved: true))
        store.send(.messageSent(base, roomId: base.id, detailObserved: true))
        order.observe(extra)
        XCTAssertTrue(store.state.canReplaceMembers(request: fresh, snapshot: extra))
        XCTAssertEqual(store.state.room?.members, extra.members)
        store.send(.ownerCardCommitted(cardId: "direct", result: card))
        XCTAssertFalse(store.state.canReplaceMembers(request: fresh, snapshot: extra))
    }

    @MainActor
    func testActionReceiptKeepsMembershipAndSettlementAfterInterveningRead() {
        let base = RoomSummary(
            id: "r", name: "방", mode: "normal", state: "IDLE", memberCount: 2, maxHops: 8,
            turnSeq: 7, members: ["a", "b"],
            ownerCards: [RoomOwnerCard(cardId: "approval", roomId: "r")]
        )
        let store = RoomDetailStore(initialState: RoomDetailState(roomId: "r", room: base), reducer: RoomDetailReducer()) { _, _ in }
        let order = RoomReadOrder()
        order.store = store
        let request = UUID()
        store.send(.readMembers(roomId: "r", request: request))
        store.send(.receivedMembers(request: request, room: nil))
        let extra = base.applying(RoomSummaryPatch(roomId: "r", members: ["a", "b", "c"]))
        order.observe(extra)
        store.send(.messageSent(extra, roomId: "r", detailObserved: true))
        XCTAssertEqual(store.state.room?.members, extra.members)
        XCTAssertEqual(store.state.memberRead?.failed, true)
        XCTAssertEqual(order.listAfterDetail(extra, atReceipt: nil, current: base)?.members, extra.members)
        XCTAssertEqual(order.listAfterDetail(base, atReceipt: nil, current: extra)?.members, extra.members)
        store.send(.closeMembers(request: request))
        let newer = extra.applying(RoomSummaryPatch(roomId: "r", turnSeq: 8))
        store.send(.loaded(newer))
        let sent = RoomMessage(messageId: "sent", roomId: "r", senderRole: .user, content: "보냈어요")
        store.send(.messageSent(base.withMessages([sent]), roomId: "r"))
        XCTAssertEqual(store.state.room?.messages.map(\.messageId), ["sent"])
        store.send(.ownerCardCommitted(cardId: "approval", result: RoomCardCommitResult(room: base)))
        XCTAssertFalse(store.state.room?.ownerCards.contains { $0.cardId == "approval" && $0.status == .pending } == true)
        XCTAssertEqual(store.state.room?.members, extra.members)
        XCTAssertEqual(store.state.room?.turnSeq, 8)
        store.send(.messageSent(newer, roomId: "r", detailObserved: true))
        XCTAssertTrue(store.state.room?.ownerCards.isEmpty == true)
        let other = RoomOwnerCard(cardId: "next", roomId: "r")
        let prior = RoomSummary(
            id: "r", name: "방", mode: "normal", state: "IDLE", memberCount: 3, maxHops: 8,
            turnSeq: 8, members: extra.members, ownerCards: [other]
        )
        store.send(.loaded(prior))
        store.send(.messageSent(newer, roomId: "r", detailObserved: true))
        XCTAssertEqual(store.state.room?.ownerCards.map(\.cardId), ["next"])
        store.send(.resetForConnectionChange)
        XCTAssertEqual(store.state.displayedResult(base).members, base.members)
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
