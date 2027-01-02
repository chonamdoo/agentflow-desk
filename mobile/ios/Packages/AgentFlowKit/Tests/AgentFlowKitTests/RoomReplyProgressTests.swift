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
        store.send(.observedDetail(extra))
        let detail = try XCTUnwrap(order.resolve(extra, for: ticket))
        store.send(.loaded(detail))
        XCTAssertEqual(store.state.room?.replyProgress?.label, "답장 완료 4/4")
        XCTAssertFalse(store.state.canReplaceMembers(request: request, snapshot: base))
        XCTAssertEqual(store.state.memberRead?.changed, true)
        XCTAssertEqual(store.state.memberRead?.source, base)
        store.send(.closeMembers(request: request))
        store.send(.updateFailed("다시 확인", request: request, conflict: true))
        let slow = order.start(.fetchRoom(roomId: "r"))
        order.observe(base, from: .fetchRoom(roomId: base.id), ticket: slow)
        let fresh = UUID()
        store.send(.readMembers(roomId: "r", request: fresh))
        store.send(.observedDetail(extra))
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
        store.send(.observedDetail(extra))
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
        store.send(.observedDetail(extra))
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
    func testReadOrderPreservesRealDetailAcrossLiveMessagesAndDiscardedReads() throws {
        let base = RoomSummary(
            id: "r", name: "방", mode: "normal", state: "ACTIVE", memberCount: 2, maxHops: 8,
            turnSeq: 7, activeChainId: "c", members: ["a", "b"],
            ownerCards: [RoomOwnerCard(cardId: "x", roomId: "r")]
        )
        let store = RoomDetailStore(initialState: RoomDetailState(roomId: "r", room: base), reducer: RoomDetailReducer()) { _, _ in }
        let order = RoomReadOrder()
        order.store = store
        let effect = RoomDetailEffect.fetchRoom(roomId: "r")
        let old = order.start(effect)
        let current = order.start(effect)
        let extra = base.applying(RoomSummaryPatch(roomId: "r", members: ["a", "b", "c"]))
        order.observe(extra, from: effect, ticket: current)
        order.observe(base, from: effect, ticket: old)
        XCTAssertNil(order.resolve(base, for: old))
        XCTAssertEqual(order.resolve(extra, for: current)?.members, extra.members)
        let updated = RoomSummary(
            id: "r", name: "방", mode: "normal", state: "ACTIVE", memberCount: 3, maxHops: 8,
            turnSeq: 8, activeChainId: "c", members: extra.members, ownerCards: [RoomOwnerCard(cardId: "y", roomId: "r")]
        )
        store.send(.observedDetail(updated))
        let message = RoomMessage(messageId: "latest", roomId: "r", senderRole: .user, content: "다음")
        store.send(.realtimeEvent(.roomMessage(
            roomId: "r", chainId: "c", state: "ACTIVE", turnSeq: 8, message: message
        ), receivedAt: Date()))
        store.send(.ownerCardCommitted(cardId: "x", result: RoomCardCommitResult(room: updated), detailObserved: true))
        XCTAssertEqual(store.state.room?.members, extra.members)
        XCTAssertEqual(store.state.room?.ownerCards.map(\.cardId), ["y"])
        XCTAssertEqual(store.state.room?.messages.map(\.messageId), ["latest"])
        let pending = order.start(effect)
        let recovered = RoomMessage(messageId: "missing", roomId: "r", senderRole: .user, content: "이전")
        order.observe(updated.withMessages([recovered]), from: effect, ticket: pending)
        store.send(.realtimeEvent(.roomCompleted(
            roomId: "r", chainId: "c", state: "COMPLETED", turnSeq: 9, hopCount: 2
        ), receivedAt: Date()))
        _ = order.start(.fetchCompletedUsage(roomId: "r"))
        let completed = try XCTUnwrap(order.resolve(updated.withMessages([recovered]), for: pending))
        store.send(.loaded(completed, detailObserved: true))
        XCTAssertTrue(store.state.room?.isCompleted == true)
        XCTAssertEqual(Set(store.state.room?.messages.map(\.messageId) ?? []), ["latest", "missing"])
    }

    @MainActor
    func testMemberReadCannotReopenClosedCardOrKeepRemovedRecipient() {
        let base = RoomSummary(
            id: "r", name: "방", mode: "normal", state: "ACTIVE", memberCount: 2, maxHops: 8,
            turnSeq: 7, activeChainId: "c", members: ["a", "b"],
            ownerCards: [RoomOwnerCard(cardId: "x", roomId: "r")]
        )
        let extra = base.applying(RoomSummaryPatch(roomId: "r", members: ["a", "b", "c"]))
        let store = RoomDetailStore(initialState: RoomDetailState(roomId: "r", room: base), reducer: RoomDetailReducer()) { _, _ in }
        let order = RoomReadOrder()
        order.store = store
        let cardRead = order.beginRead()
        let latest = RoomSummary(
            id: "r", name: "방", mode: "normal", state: "ACTIVE", memberCount: 3, maxHops: 8,
            turnSeq: 7, activeChainId: "c", members: ["a", "b", "c"]
        )
        let token = UUID()
        store.send(.readMembers(roomId: "r", request: token))
        order.observe(latest, from: .fetchMembers(roomId: "r", request: token), ticket: order.start(.fetchRoom(roomId: "r")), started: order.beginRead())
        store.send(.observedDetail(base, stamp: cardRead))
        XCTAssertEqual(store.state.displayedResult(base).members, latest.members)
        XCTAssertEqual(store.state.displayedResult(base).ownerCards, base.ownerCards)
        store.send(.closeMembers(request: token))
        let list = order.beginRead()
        let editor = order.beginRead()
        let pending = UUID()
        store.send(.readMembers(roomId: "r", request: pending))
        let effect = RoomDetailEffect.fetchRoom(roomId: "r")
        let current = order.start(effect)
        order.observe(extra, from: effect, ticket: current, started: order.beginRead())
        XCTAssertEqual(order.finishList([base], started: list).first?.members, extra.members)
        order.observe(base, from: .fetchMembers(roomId: "r", request: pending), ticket: current, started: editor)
        store.send(.receivedMembers(request: pending, room: base, detailObserved: true))
        XCTAssertNil(store.state.memberRead?.source)
        XCTAssertEqual(store.state.displayedResult(extra).members, extra.members)
        store.send(.closeMembers(request: pending))
        store.send(.roomStopped(base, roomId: "r", stamp: cardRead))
        XCTAssertEqual(store.state.room?.members, extra.members)
        store.send(.loaded(extra))
        store.send(.updateComposer("수정 중"))
        store.send(.selectReplyTarget(.bot(botId: "c", displayName: "C")))
        XCTAssertNotEqual(store.state.replyTarget, .auto)
        let request = UUID()
        store.send(.readMembers(roomId: "r", request: request))
        store.send(.ownerCardCommitted(cardId: "x", result: RoomCardCommitResult(room: extra)))
        store.send(.observedDetail(extra))
        store.send(.receivedMembers(request: request, room: extra, detailObserved: true))
        store.send(.closeMembers(request: request))
        let message = RoomMessage(messageId: "latest", roomId: "r", senderRole: .user, content: "다음")
        store.send(.realtimeEvent(.roomMessage(
            roomId: "r", chainId: "c", state: "ACTIVE", turnSeq: 7, message: message
        ), receivedAt: Date()))
        XCTAssertFalse(store.state.room?.ownerCards.contains { $0.cardId == "x" && $0.status == .pending } == true)
        let fewer = RoomSummary(
            id: "r", name: "방", mode: "normal", state: "ACTIVE", memberCount: 2, maxHops: 8,
            turnSeq: 8, activeChainId: "c", members: base.members, ownerCards: [RoomOwnerCard(cardId: "y", roomId: "r")]
        )
        for action in [
            RoomDetailIntent.roomStopped(fewer),
            .ownerCardCommitted(cardId: "x", result: RoomCardCommitResult(room: fewer))
        ] {
            let session = RoomDetailStore(initialState: store.state, reducer: RoomDetailReducer()) { _, _ in }
            session.send(action)
            XCTAssertEqual(session.state.replyTarget, .auto)
            XCTAssertEqual(session.state.draftsByRoomId["r"]?.replyTarget, .auto)
            XCTAssertEqual(session.state.draftsByRoomId["r"]?.composerText, "수정 중")
        }
        store.send(.observedDetail(fewer))
        store.send(.realtimeEvent(.roomMessage(
            roomId: "r", chainId: "c", state: "ACTIVE", turnSeq: 8, message: message
        ), receivedAt: Date()))
        XCTAssertEqual(store.state.room?.members, base.members)
        XCTAssertEqual(store.state.room?.ownerCards.map(\.cardId), ["y"])
        XCTAssertEqual(store.state.replyTarget, .auto)
        XCTAssertEqual(store.state.draftsByRoomId["r"]?.replyTarget, .auto)
        XCTAssertEqual(store.state.draftsByRoomId["r"]?.composerText, "수정 중")
    }

    @MainActor
    func testMemberReadHonorsExplicitPatchesAndRemoteCardSettlement() {
        let base = RoomSummary(
            id: "r", name: "방", mode: "normal", state: "IDLE", memberCount: 2, maxHops: 8,
            turnSeq: 7, members: ["a", "b"], ownerCards: [RoomOwnerCard(cardId: "x", roomId: "r")]
        )
        let extra = base.applying(RoomSummaryPatch(roomId: "r", members: ["a", "b", "c"]))
        let store = RoomDetailStore(initialState: RoomDetailState(roomId: "r", room: base), reducer: RoomDetailReducer()) { _, _ in }
        let request = UUID()
        store.send(.readMembers(roomId: "r", request: request))
        store.send(.observedDetail(extra))
        let patch = RoomSummaryPatch(roomId: "r", turnSeq: 7, members: base.members)
        store.send(.realtimeEvent(.roomUpdated(patch), receivedAt: Date()))
        store.send(.receivedMembers(request: request, room: extra, detailObserved: true))
        XCTAssertNil(store.state.memberRead?.source)
        for expired in [true, false] {
            store.send(.loaded(base))
            let retry = UUID()
            store.send(.readMembers(roomId: "r", request: retry))
            store.send(.observedDetail(extra))
            if expired {
                store.send(.ownerCardCommitSettledRemotely(cardId: "x", status: .expired, message: "만료"))
            } else {
                store.send(.ownerCardAlreadySettled(cardId: "x", roomId: "r"))
            }
            store.send(.receivedMembers(request: retry, room: extra, detailObserved: true))
            XCTAssertEqual(store.state.memberRead?.source?.members, extra.members)
            XCTAssertFalse(store.state.room?.ownerCards.contains { $0.cardId == "x" && $0.status == .pending } == true)
            XCTAssertFalse(store.state.displayedResult(extra).ownerCards.contains { $0.cardId == "x" && $0.status == .pending })
        }
        let save = UUID()
        store.send(.readMembers(roomId: "r", request: save))
        store.send(.receivedMembers(request: save, room: extra))
        store.send(.updateMembers(name: base.name, botIds: base.members, mode: base.mode, request: save))
        store.send(.open(roomId: "other"))
        store.send(.roomUpdated(base, request: save))
        store.send(.open(roomId: "r"))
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
