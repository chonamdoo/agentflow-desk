@testable import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

final class MarkdownAndRoomAwaitingReplyTests: XCTestCase {
    private func room(state: String) -> RoomSummary {
        RoomSummary(
            id: "room-1",
            name: "검토",
            mode: "coordinator",
            state: state,
            memberCount: 2,
            maxHops: 4,
            activeChainId: "chain-1",
            members: ["bot-a", "bot-b"]
        )
    }

    private let sentAt = Date(timeIntervalSince1970: 1_764_200_000)

    private func awaitingState(_ reducer: RoomDetailReducer) -> RoomDetailState {
        var state = reducer.reduce(state: RoomDetailState(), intent: .open(roomId: "room-1")).state
        state = reducer.reduce(state: state, intent: .loaded(room(state: "COMPLETED"))).state
        state = reducer.reduce(state: state, intent: .updateComposer("질문")).state
        state = reducer.reduce(state: state, intent: .sendMessage(now: sentAt)).state
        XCTAssertFalse(state.isAwaitingReply)
        state = reducer.reduce(state: state, intent: .messageSent(room(state: "TURN_ACTIVE"))).state
        XCTAssertEqual(state.awaitingReplySince, sentAt)
        return state
    }

    func testAwaitingReplySetOnSendUnlessReturnedRoomIsHaltedOrArchived() {
        let reducer = RoomDetailReducer()
        XCTAssertTrue(awaitingState(reducer).isAwaitingReply)

        func sent(returning state: String) -> RoomDetailState {
            let draft = RoomDetailState(roomId: "room-1", composerText: "질문")
            XCTAssertTrue(reducer.reduce(state: draft, intent: .sendMessage(now: sentAt)).effects.isEmpty)
            let loaded = reducer.reduce(state: draft, intent: .loaded(room(state: "IDLE"))).state
            let next = reducer.reduce(state: loaded, intent: .sendMessage(now: sentAt)).state
            return reducer.reduce(state: next, intent: .messageSent(room(state: state))).state
        }
        XCTAssertEqual(sent(returning: "COMPLETED").awaitingReplySince, sentAt)
        XCTAssertEqual(sent(returning: "IDLE").awaitingReplySince, sentAt)
        XCTAssertNil(sent(returning: "HALTED").awaitingReplySince)
        XCTAssertNil(sent(returning: "STOPPED").awaitingReplySince)
        XCTAssertNil(sent(returning: "ARCHIVED").awaitingReplySince)
    }

    func testAwaitingReplyClearedByProgressBotMessageAndTerminalEvents() {
        let reducer = RoomDetailReducer()
        let t0 = sentAt.addingTimeInterval(5)

        let progressed = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomProgress(RoomProgressEvent(roomId: "room-1", chainId: "chain-1", botId: "bot-a", label: "분석 중")), receivedAt: t0)
        ).state
        XCTAssertFalse(progressed.isAwaitingReply)
        XCTAssertNotNil(progressed.liveProgress)

        let userEcho = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomMessage(roomId: "room-1", chainId: "chain-1", state: "TURN_ACTIVE", turnSeq: 2, message: RoomMessage(messageId: "u1", roomId: "room-1", senderRole: .user, content: "질문")), receivedAt: t0)
        ).state
        XCTAssertTrue(userEcho.isAwaitingReply)

        let replied = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomMessage(roomId: "room-1", chainId: "chain-1", state: "TURN_ACTIVE", turnSeq: 2, message: RoomMessage(messageId: "a1", roomId: "room-1", senderRole: .assistant, senderBotId: "bot-a", content: "답변")), receivedAt: t0)
        ).state
        XCTAssertFalse(replied.isAwaitingReply)

        let completed = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomCompleted(roomId: "room-1", chainId: "chain-1", state: "COMPLETED", turnSeq: 3, hopCount: 1), receivedAt: t0)
        ).state
        XCTAssertFalse(completed.isAwaitingReply)

        let halted = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomHalted(roomId: "room-1", state: "HALTED", chainId: "chain-1", reason: "stopped_by_owner"), receivedAt: t0)
        ).state
        XCTAssertFalse(halted.isAwaitingReply)

        let ownerTurn = reducer.reduce(
            state: awaitingState(reducer),
            intent: .realtimeEvent(.roomUpdated(RoomSummaryPatch(roomId: "room-1", state: "AWAITING_OWNER")), receivedAt: t0)
        ).state
        XCTAssertFalse(ownerTurn.isAwaitingReply)

        let stopped = reducer.reduce(state: awaitingState(reducer), intent: .roomStopped(room(state: "STOPPED"))).state
        XCTAssertFalse(stopped.isAwaitingReply)

        let failed = reducer.reduce(state: awaitingState(reducer), intent: .sendFailed("전송 실패")).state
        XCTAssertFalse(failed.isAwaitingReply)
    }

    func testRefreshWhileRunningKeepsAwaitingReplyAndArrivedProgress() {
        let reducer = RoomDetailReducer()
        let t0 = sentAt.addingTimeInterval(5)

        var state = reducer.reduce(state: awaitingState(reducer), intent: .refresh).state
        state = reducer.reduce(state: state, intent: .loaded(room(state: "TURN_ACTIVE"))).state
        XCTAssertEqual(state.awaitingReplySince, sentAt)

        state = reducer.reduce(
            state: state,
            intent: .realtimeEvent(.roomProgress(RoomProgressEvent(roomId: "room-1", chainId: "chain-1", botId: "bot-a", label: "분석 중")), receivedAt: t0)
        ).state
        state = reducer.reduce(state: state, intent: .refresh).state
        state = reducer.reduce(state: state, intent: .loaded(room(state: "TURN_ACTIVE"))).state
        XCTAssertEqual(state.liveProgress?.label, "분석 중")
        XCTAssertFalse(state.isAwaitingReply)

        state = reducer.reduce(state: awaitingState(reducer), intent: .loaded(room(state: "COMPLETED"))).state
        XCTAssertEqual(state.awaitingReplySince, sentAt)
        XCTAssertNil(state.liveProgress)
    }

    func testLoadedSnapshotClearsAwaitingOnlyWhenBotRepliedAfterLastUserMessage() {
        let reducer = RoomDetailReducer()
        func snapshot(_ roles: [RoomSenderRole]) -> RoomSummary {
            RoomSummary(
                id: "room-1",
                name: "검토",
                mode: "coordinator",
                state: "TURN_ACTIVE",
                memberCount: 2,
                maxHops: 4,
                activeChainId: "chain-1",
                members: ["bot-a", "bot-b"],
                messages: roles.enumerated().map { index, role in
                    RoomMessage(
                        messageId: "m\(index)",
                        roomId: "room-1",
                        senderRole: role,
                        senderBotId: role == .assistant ? "bot-a" : nil,
                        content: "내용"
                    )
                }
            )
        }

        let pending = reducer.reduce(state: awaitingState(reducer), intent: .loaded(snapshot([.assistant, .user]))).state
        XCTAssertEqual(pending.awaitingReplySince, sentAt)

        let systemOnly = reducer.reduce(state: awaitingState(reducer), intent: .loaded(snapshot([.user, .system]))).state
        XCTAssertEqual(systemOnly.awaitingReplySince, sentAt)

        let replied = reducer.reduce(state: awaitingState(reducer), intent: .loaded(snapshot([.user, .assistant]))).state
        XCTAssertNil(replied.awaitingReplySince)

        let halted = reducer.reduce(state: awaitingState(reducer), intent: .loaded(room(state: "HALTED"))).state
        XCTAssertNil(halted.awaitingReplySince)
    }

    func testAwaitingReplyHardCapHidesAndTimeoutClearsOnlyMatchingWait() {
        let reducer = RoomDetailReducer()
        let state = awaitingState(reducer)
        let cap = RoomDetailState.awaitingReplyTimeoutSeconds
        XCTAssertEqual(cap, 600)
        XCTAssertTrue(state.showsAwaitingReply(at: sentAt.addingTimeInterval(cap - 1)))
        XCTAssertFalse(state.showsAwaitingReply(at: sentAt.addingTimeInterval(cap)))

        let stale = reducer.reduce(state: state, intent: .awaitingReplyTimedOut(since: sentAt.addingTimeInterval(-1))).state
        XCTAssertEqual(stale.awaitingReplySince, sentAt)

        let timedOut = reducer.reduce(state: state, intent: .awaitingReplyTimedOut(since: sentAt)).state
        XCTAssertNil(timedOut.awaitingReplySince)
        XCTAssertFalse(timedOut.showsAwaitingReply(at: sentAt.addingTimeInterval(1)))
    }
}
