#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

private struct SilentRoomRealtimeClient: RoomRealtimeClient {
    func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> { AsyncStream { $0.finish() } }
}

@MainActor
final class RoomBotStopAndHaltCancelTests: XCTestCase {
    private let halt = "POST /api/bots/rooms/r1/halt"
    private let room = RoomSummary(id: "r1", name: "회의", mode: "normal", state: "ACTIVE", memberCount: 2, maxHops: 8, turnOwner: "b1", members: ["b1", "b2"])

    private func makeStore(_ desk: ScreenActionDesk) -> RoomDetailStore {
        let store = RoomDetailStore(
            initialState: RoomDetailState(roomId: "r1", room: room),
            reducer: RoomDetailReducer()
        ) { effect, dispatch in
            guard case .postStopBot(let roomId, let botId) = effect else { return }
            Task {
                do {
                    dispatch(.roomStopped(try await desk.repository.stopRoom(roomId: roomId, botId: botId), roomId: roomId))
                } catch {
                    dispatch(.stopFailed(error.localizedDescription, roomId: roomId))
                }
            }
        }
        store.send(.realtimeEvent(
            .roomProgress(RoomProgressEvent(roomId: "r1", botId: "b1", displayName: "도우미", label: "작성 중")),
            receivedAt: Date()
        ))
        return store
    }

    private func screen(_ store: RoomDetailStore, scope: MobileScope? = .standard, estopActive: Bool = false) -> HostedScreen {
        HostedScreen(
            RoomDetailView(
                roomId: "r1",
                initialRoomName: "회의",
                store: store,
                allBots: [],
                realtimeClient: SilentRoomRealtimeClient(),
                sessionScope: scope,
                estopActive: estopActive
            )
        )
    }

    func testWorkingCardStopsOnlyThatBot() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(halt, #"{"room":{"roomId":"r1","name":"회의","mode":"normal","state":"IDLE","members":["b1","b2"]}}"#)
        let store = makeStore(desk)
        XCTAssertEqual(store.state.liveProgress?.botId, "b1")
        let screen = screen(store)
        defer { screen.close() }

        XCTAssertTrue(screen.press("working-card-stop"))
        await waitForScreen("봇 정지") { store.state.liveProgress == nil && !store.state.isStopping }
        let sent = desk.server.requests(halt)
        XCTAssertEqual(sent.count, 1)
        XCTAssertEqual(
            try JSONSerialization.jsonObject(with: Data(XCTUnwrap(sent.first).body.utf8)) as? NSDictionary,
            ["botId": "b1"]
        )
        XCTAssertTrue(desk.server.requests("POST /api/bots/rooms/r1/stop").isEmpty)
    }

    func testReadonlyAndHaltedPhonesHaveNoStopAndServerRefusalAllowsRetry() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(halt, status: 409, #"{"error":{"code":"bot_not_turn_owner","message":"지금 말하는 봇이 아닙니다"}}"#)
        let store = makeStore(desk)
        for (scope, estop) in [(MobileScope.readonly, false), (.standard, true)] {
            let blocked = screen(store, scope: scope, estopActive: estop)
            XCTAssertFalse(blocked.press("working-card-stop"))
            blocked.close()
        }
        XCTAssertTrue(desk.server.requests(halt).isEmpty)

        let screen = screen(store)
        defer { screen.close() }
        XCTAssertTrue(screen.press("working-card-stop"))
        await waitForScreen("정지 거절") { store.state.errorMessage != nil }
        XCTAssertFalse(store.state.isStopping)
        XCTAssertNotNil(store.state.liveProgress)
        XCTAssertTrue(screen.press("working-card-stop"))
        await waitForScreen("다시 요청") { desk.server.requests(halt).count == 2 }
    }

    func testFirstReleaseStepCanBeCancelledBeforeBiometrics() {
        var effects: [GlobalHaltEffect] = []
        let store = HaltStore(
            initialState: GlobalHaltState(
                estop: EstopState(active: true, estopEpoch: 3),
                releaseStep: .step2Biometric,
                statusKnown: true
            ),
            reducer: GlobalHaltReducer()
        ) { effect, _ in effects.append(effect) }
        let screen = HostedScreen(GlobalHaltView(state: store.state) { store.send($0) })
        XCTAssertTrue(screen.press("halt-release-cancel"))
        screen.close()
        XCTAssertEqual(store.state.releaseStep, .idle)
        XCTAssertTrue(store.state.estop.active)
        XCTAssertEqual(effects, [])

        let before = HostedScreen(GlobalHaltView(state: store.state) { store.send($0) })
        XCTAssertNil(before.element("halt-release-cancel"))
        before.close()

        let submitting = HostedScreen(
            GlobalHaltView(
                state: GlobalHaltState(
                    estop: EstopState(active: true, estopEpoch: 3),
                    releaseStep: .step2Biometric,
                    isSubmitting: true,
                    statusKnown: true
                )
            ) { _ in XCTFail("보내는 중에는 취소할 수 없습니다") }
        )
        XCTAssertFalse(submitting.press("halt-release-cancel"))
        submitting.close()

        let sending = GlobalHaltState(
            estop: EstopState(active: true, estopEpoch: 3), releaseStep: .step2Biometric, isSubmitting: true, statusKnown: true
        )
        XCTAssertEqual(GlobalHaltReducer().reduce(state: sending, intent: .cancelRelease).state, sending)
    }

    func testDisconnectedLinkDisablesRoomComposerSendAndStop() {
        var roomState = RoomDetailState(roomId: "r1", room: room)
        roomState.composerText = "전송 대기"
        roomState.awaitingReplySince = Date()
        let roomStore = RoomDetailStore(initialState: roomState, reducer: RoomDetailReducer()) { _, _ in }
        let roomScreen = HostedScreen(
            RoomDetailView(
                roomId: "r1",
                initialRoomName: "회의",
                store: roomStore,
                allBots: [],
                realtimeClient: SilentRoomRealtimeClient(),
                sessionScope: .standard
            )
            .environment(\.naraMotionPausedAt, Date())
        )
        defer { roomScreen.close() }
        XCTAssertNil(roomScreen.element("composer-stop-button"))
        XCTAssertFalse(roomScreen.press("composer-send"))
    }
}
#endif
