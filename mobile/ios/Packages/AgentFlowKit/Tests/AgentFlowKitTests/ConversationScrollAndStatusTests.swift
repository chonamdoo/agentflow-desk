#if os(macOS)
@testable import AgentFlowAGUI
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import Factory
import SwiftUI
import XCTest

private struct ConnectedAgUiStreamClient: AgUiStreamingClient {
    func stream(url: URL, bearerToken: String?) -> AsyncStream<AgUiStreamOutput> {
        AsyncStream { continuation in
            continuation.yield(.status(.connected))
            continuation.onTermination = { _ in }
        }
    }
}

private struct SilentDeskProgressClient: DeskProgressStreamingClient {
    func streamProgressEvents(botId: String, runId: String?) -> AsyncStream<AgUiEvent> {
        AsyncStream { _ in }
    }
}

@MainActor
@Observable
private final class ConversationScene {
    var isDecisionPending = true
    var connection = ConversationConnection.connecting
}

private struct ConversationWithDecision: View {
    static let decisionHeight: CGFloat = 90
    let tracker: ScrollToEndTracker
    let scene: ConversationScene

    var body: some View {
        VStack(spacing: 0) {
            Color.clear
            Text("정할 카드")
                .frame(maxWidth: .infinity)
                .frame(height: Self.decisionHeight)
                .hidesScrollToEndPill(id: "card", while: scene.isDecisionPending)
        }
        .scrollToEndPill(tracker)
        .safeAreaInset(edge: .bottom, spacing: 0) {
            Color.clear
                .frame(height: 60)
                .accessibilityElement()
                .accessibilityIdentifier("composer")
        }
    }
}

private struct ConnectionScene: View {
    let scene: ConversationScene

    var body: some View {
        ConversationConnectionLine(connection: scene.connection)
    }
}

@MainActor
final class ConversationScrollAndStatusTests: XCTestCase {
    func testPillAppearsFarFromTheEndAndStaysUntilTheEndIsNear() {
        let tracker = ScrollToEndTracker()
        let steps: [(distance: CGFloat, height: CGFloat, shown: Bool)] = [
            (0, 600, false), (159, 600, false), (160, 600, true), (49, 600, true), (48, 600, false),
            (100, 600, false), (400, 600, true), (400, 159, false), (400, 160, true)
        ]
        for step in steps {
            tracker.scrolled(distanceFromEnd: step.distance, viewportHeight: step.height)
            XCTAssertEqual(tracker.isShown, step.shown, "\(step)")
        }
    }

    func testPillGivesWayToAPendingDecisionAndJumpsWhenPressed() throws {
        for (scheme, width) in [(ColorScheme.light, CGFloat(320)), (.dark, 320), (.light, 430)] {
            let tracker = ScrollToEndTracker()
            let scene = ConversationScene()
            var jumps = 0
            tracker.jump = { jumps += 1 }
            let screen = HostedScreen(
                ConversationWithDecision(tracker: tracker, scene: scene),
                colorScheme: scheme,
                width: width,
                height: 640
            )
            defer { screen.close() }

            tracker.scrolled(distanceFromEnd: 400, viewportHeight: 580)
            screen.settle()
            XCTAssertFalse(screen.press(ScrollToEndPill.accessibilityId))

            scene.isDecisionPending = false
            screen.settle()
            XCTAssertTrue(screen.shows("맨 아래로"))
            XCTAssertTrue(screen.press(ScrollToEndPill.accessibilityId))
            XCTAssertEqual(jumps, 1)

            let pill = try XCTUnwrap(screen.frame(ScrollToEndPill.accessibilityId))
            let composer = try XCTUnwrap(screen.frame("composer"))
            XCTAssertGreaterThanOrEqual(pill.height, 44)
            XCTAssertEqual(pill.midX, composer.midX, accuracy: 1)
            let visibleGap = pill.minY + (pill.height - ScrollToEndPill.height) / 2 - composer.maxY
            XCTAssertEqual(visibleGap, 8, accuracy: 1)
            XCTAssertGreaterThanOrEqual(pill.minX - composer.minX, 8)

            tracker.scrolled(distanceFromEnd: 0, viewportHeight: 580)
            screen.settle()
            XCTAssertFalse(screen.press(ScrollToEndPill.accessibilityId))
            XCTAssertEqual(jumps, 1)
        }
    }

    func testOpeningAConversationNeverLooksEmptyAndGoingOfflineKeepsTheDraft() {
        let store = ProjectSessionStore(
            initialState: ProjectSessionState(sessionId: "s", isLoading: true),
            reducer: ProjectSessionReducer()
        ) { _, _ in }
        let screen = HostedScreen(ProjectSessionView(sessionId: "s", projectName: "", initialTitle: "", store: store))
        defer { screen.close() }

        XCTAssertNotNil(screen.element("conversation-loading"))
        XCTAssertFalse(screen.shows("아직 대화 내용이 없어요"))

        store.send(.updateComposer("쓰던 글"))
        store.send(.loadFailed("The Internet connection appears to be offline.", generation: store.state.loadGeneration))
        screen.settle()
        XCTAssertNil(screen.element("conversation-loading"))
        XCTAssertNotNil(screen.element("conversation-reconnect"))
        XCTAssertEqual(store.state.composerText, "쓰던 글")
        XCTAssertTrue(screen.shows("쓰던 글"))

        XCTAssertTrue(screen.press("conversation-reconnect"))
        screen.settle()
        XCTAssertTrue(store.state.isFetching)
        XCTAssertFalse(store.state.isLoading)
        XCTAssertNotNil(screen.element("conversation-loading"))
        XCTAssertFalse(screen.shows("아직 대화 내용이 없어요"))
        XCTAssertEqual(store.state.composerText, "쓰던 글")
        XCTAssertTrue(screen.shows("쓰던 글"))
    }

    func testHomeDecisionCardHidesPillAndEmptyOrLoadingTransitionResetsTracker() {
        let profile = RemoteHostProfile(
            id: "host-1",
            label: "Mac",
            baseURL: URL(string: "http://127.0.0.1:4190")!,
            scope: .standard
        )
        let connection = ConnectionStore(
            initialState: ConnectionState(profiles: [profile], activeProfileId: profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let board = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let choiceJson = #"[{"blockId":"b-home","fenceIndex":0,"block":{"kind":"choice_list","title":"진행 방향","options":[{"id":"o1","title":"계속 진행"}]}}]"#
        let message = OrchestratorMessage(
            id: "m-home-1",
            role: .orchestrator,
            text: "골라 주세요.\n```a2ui\n{}\n```",
            timestamp: Date(),
            genuiBlocksJson: choiceJson
        )
        let orchestrator = OrchestratorStore(
            initialState: OrchestratorState(messages: [message]),
            reducer: OrchestratorReducer()
        ) { _, _ in }
        let tracker = ScrollToEndTracker()
        let screen = HostedScreen(
            BriefingView(board: board, orchestrator: orchestrator, connection: connection)
                .environment(\.scrollToEndTrackerOverride, tracker),
            width: 320,
            height: 280
        )
        defer { screen.close() }

        tracker.scrolled(distanceFromEnd: 400, viewportHeight: 500)
        screen.settle()
        XCTAssertFalse(tracker.isShown)
        XCTAssertFalse(screen.press(ScrollToEndPill.accessibilityId))

        orchestrator.send(.submitChoice("계속 진행", blockId: "b-home"))
        screen.settle()
        XCTAssertTrue(tracker.isShown)
        XCTAssertTrue(screen.press(ScrollToEndPill.accessibilityId))

        orchestrator.send(.resetForConnectionChange)
        screen.settle()
        XCTAssertFalse(tracker.isShown)
        XCTAssertFalse(screen.press(ScrollToEndPill.accessibilityId))

        tracker.scrolled(distanceFromEnd: 400, viewportHeight: 500)
        orchestrator.send(.load)
        screen.settle()
        XCTAssertTrue(orchestrator.state.isLoading)
        XCTAssertNotNil(screen.element("conversation-loading"))
        XCTAssertFalse(tracker.isShown)
    }

    func testProjectSessionMeasuresOnlyDecisionCardNotWholeLongReply() {
        let choiceJson = #"[{"blockId":"b-session","fenceIndex":0,"block":{"kind":"choice_list","title":"선택해 주세요","options":[{"id":"o1","title":"첫째 안"},{"id":"o2","title":"둘째 안"}]}}]"#
        let longProse = (1...32).map { "긴 답변 문단 \($0)입니다. 충분한 높이를 만들어 선택 카드를 아래로 밀어냅니다." }.joined(separator: "\n\n")
        let longMessage = ProjectSessionMessage(
            id: "m-long",
            role: .assistant,
            content: "\(longProse)\n\n```a2ui\n{}\n```",
            genuiBlocksJson: choiceJson
        )
        let longStore = ProjectSessionStore(
            initialState: ProjectSessionState(sessionId: "s-narrow", messages: [longMessage]),
            reducer: ProjectSessionReducer()
        ) { _, _ in }
        let longTracker = ScrollToEndTracker()
        let longScreen = HostedScreen(
            ProjectSessionView(sessionId: "s-narrow", projectName: "", initialTitle: "", store: longStore)
                .environment(\.scrollToEndTrackerOverride, longTracker),
            width: 320,
            height: 360
        )
        defer { longScreen.close() }

        longTracker.scrolled(distanceFromEnd: 400, viewportHeight: 300)
        longScreen.settle()
        XCTAssertTrue(longTracker.isShown)

        let shortMessage = ProjectSessionMessage(
            id: "m-short",
            role: .assistant,
            content: "골라 주세요.\n```a2ui\n{}\n```",
            genuiBlocksJson: choiceJson
        )
        let shortStore = ProjectSessionStore(
            initialState: ProjectSessionState(sessionId: "s-overlap", messages: [shortMessage]),
            reducer: ProjectSessionReducer()
        ) { _, _ in }
        let shortTracker = ScrollToEndTracker()
        let shortScreen = HostedScreen(
            ProjectSessionView(sessionId: "s-overlap", projectName: "", initialTitle: "", store: shortStore)
                .environment(\.scrollToEndTrackerOverride, shortTracker),
            width: 320,
            height: 260
        )
        defer { shortScreen.close() }

        shortTracker.scrolled(distanceFromEnd: 400, viewportHeight: 300)
        shortScreen.settle()
        XCTAssertFalse(shortTracker.isShown)
    }

    func testBotApprovalActionsHidePillAndDisconnectedDoesNotSpin() async throws {
        XCTAssertEqual(BotLiveRunView.connection(.disconnected), .disconnected(reason: nil))
        let disconnectedScreen = HostedScreen(
            ConversationConnectionLine(connection: BotLiveRunView.connection(.disconnected))
        )
        XCTAssertFalse(disconnectedScreen.shows("연결 중…"))
        XCTAssertNil(disconnectedScreen.element("conversation-connection-line"))
        disconnectedScreen.close()

        let pendingTracker = ScrollToEndTracker()
        let pendingScreen = HostedScreen(
            BotLiveRunView(
                botId: "bot-a",
                botName: "기획자",
                runId: nil,
                hasPendingApproval: true,
                onSendPrompt: { _, _, _, _ in },
                onSubmitForm: { _, _ in },
                onOpenApproval: { _ in },
                onOpenApprovals: {}
            )
            .environment(\.scrollToEndTrackerOverride, pendingTracker),
            width: 320,
            height: 320
        )
        pendingTracker.scrolled(distanceFromEnd: 400, viewportHeight: 300)
        pendingScreen.settle()
        XCTAssertFalse(pendingTracker.isShown)
        XCTAssertFalse(pendingScreen.press(ScrollToEndPill.accessibilityId))
        pendingScreen.close()

        let desk = try await ScreenActionDesk()
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.agUiStreamClient.register { ConnectedAgUiStreamClient() }
        Container.shared.deskProgressStreamClient.register { SilentDeskProgressClient() }
        defer { Container.shared.reset() }

        let runningMessage = BotChatMessage(
            messageId: "msg-run",
            conversationId: "conv-1",
            botId: "bot-a",
            role: .assistant,
            content: "작업 중",
            linkedRunId: "run-1",
            statusCode: "running",
            phase: .pass1,
            isFinal: false
        )
        let onlineDraftBot = HostedScreen(
            BotLiveRunView(
                botId: "bot-a",
                botName: "기획자",
                runId: "run-1",
                storedDraft: ComposerDraftSnapshot(text: "전송 대기"),
                activeConversationId: "conv-1",
                chatMessages: [runningMessage],
                hasPendingApproval: false,
                onStopConversation: { _ in },
                onSendPrompt: { _, _, _, _ in },
                onSubmitForm: { _, _ in },
                onOpenApproval: { _ in },
                onOpenApprovals: {}
            ),
            width: 390,
            height: 640
        )
        XCTAssertTrue(onlineDraftBot.isEnabled("bot-composer-send"))
        onlineDraftBot.close()

        let pausedDraftBot = HostedScreen(
            BotLiveRunView(
                botId: "bot-a",
                botName: "기획자",
                runId: "run-1",
                storedDraft: ComposerDraftSnapshot(text: "전송 대기"),
                activeConversationId: "conv-1",
                chatMessages: [runningMessage],
                hasPendingApproval: false,
                onStopConversation: { _ in XCTFail("단절 중 멈춤 불가") },
                onSendPrompt: { _, _, _, _ in XCTFail("단절 중 전송 불가") },
                onSubmitForm: { _, _ in },
                onOpenApproval: { _ in },
                onOpenApprovals: {}
            )
            .environment(\.naraMotionPausedAt, Date()),
            width: 390,
            height: 640
        )
        XCTAssertFalse(pausedDraftBot.isEnabled("bot-composer-send"))
        XCTAssertFalse(pausedDraftBot.press("bot-composer-send"))
        pausedDraftBot.close()

        let onlineRunningBot = HostedScreen(
            BotLiveRunView(
                botId: "bot-a",
                botName: "기획자",
                runId: "run-1",
                activeConversationId: "conv-1",
                chatMessages: [runningMessage],
                hasPendingApproval: false,
                onStopConversation: { _ in },
                onSendPrompt: { _, _, _, _ in },
                onSubmitForm: { _, _ in },
                onOpenApproval: { _ in },
                onOpenApprovals: {}
            ),
            width: 390,
            height: 640
        )
        XCTAssertNotNil(onlineRunningBot.element("composer-stop-button"))
        onlineRunningBot.close()

        let pausedRunningBot = HostedScreen(
            BotLiveRunView(
                botId: "bot-a",
                botName: "기획자",
                runId: "run-1",
                activeConversationId: "conv-1",
                chatMessages: [runningMessage],
                hasPendingApproval: false,
                onStopConversation: { _ in XCTFail("단절 중 멈춤 불가") },
                onSendPrompt: { _, _, _, _ in XCTFail("단절 중 전송 불가") },
                onSubmitForm: { _, _ in },
                onOpenApproval: { _ in },
                onOpenApprovals: {}
            )
            .environment(\.naraMotionPausedAt, Date()),
            width: 390,
            height: 640
        )
        XCTAssertNil(pausedRunningBot.element("composer-stop-button"))
        pausedRunningBot.close()
    }

    func testTrackerResetClearsShownStateAndPreservesPillOverlapDetection() {
        let tracker = ScrollToEndTracker()
        let pillRect = CGRect(x: 100, y: 500, width: 100, height: 44)
        tracker.pillMoved(to: pillRect)
        tracker.scrolled(distanceFromEnd: 400, viewportHeight: 580)
        XCTAssertTrue(tracker.isShown)

        tracker.reset()
        XCTAssertFalse(tracker.isShown)

        tracker.decisionMoved("card", to: CGRect(x: 80, y: 490, width: 140, height: 60))
        tracker.scrolled(distanceFromEnd: 400, viewportHeight: 580)
        XCTAssertFalse(tracker.isShown)

        tracker.decisionMoved("card", to: nil)
        XCTAssertTrue(tracker.isShown)
    }

    func testRoomOlderMessagesLoadFailedResetsOnRefreshLoadedAndPageReplace() {
        let reducer = RoomDetailReducer()
        let message1 = RoomMessage(messageId: "m1", roomId: "r1", senderRole: .user, content: "첫 메시지", turnSeq: 1)
        let message2 = RoomMessage(messageId: "m2", roomId: "r1", senderRole: .user, content: "둘째 메시지", turnSeq: 2)
        let message9 = RoomMessage(messageId: "m9", roomId: "r1", senderRole: .user, content: "새 페이지 메시지", turnSeq: 9)
        let room = RoomSummary(id: "r1", name: "점검방", mode: "coordinator", state: "idle", memberCount: 1, maxHops: 2, messages: [message1, message2])

        var failed = RoomDetailState(roomId: "r1", room: room, hasMoreMessages: true, nextBeforeSeq: "1")
        failed = reducer.reduce(state: failed, intent: .olderMessagesLoadFailed(roomId: "r1", message: "실패")).state
        XCTAssertTrue(failed.olderMessagesLoadFailed)

        let refreshed = reducer.reduce(state: failed, intent: .refresh).state
        XCTAssertFalse(refreshed.olderMessagesLoadFailed)

        let loaded = reducer.reduce(state: failed, intent: .loaded(room)).state
        XCTAssertFalse(loaded.olderMessagesLoadFailed)

        let replacedPage = RoomMessagesPage(roomId: "r1", messages: [message9], hasMore: false, nextBeforeSeq: nil)
        let replaced = reducer.reduce(state: failed, intent: .loadedPage(room: room, page: replacedPage)).state
        XCTAssertFalse(replaced.olderMessagesLoadFailed)
    }

    func testFirstConnectionIsAnnouncedOnlyWhenItTakesLong() async {
        let scene = ConversationScene()
        let screen = HostedScreen(ConnectionScene(scene: scene))
        defer { screen.close() }

        XCTAssertFalse(screen.shows("연결 중…"))
        await waitForScreen("오래 걸리는 첫 연결") { screen.shows("연결 중…") }

        scene.connection = .reconnecting
        screen.settle()
        XCTAssertTrue(screen.shows("다시 연결하는 중…"))

        scene.connection = .connected
        screen.settle()
        XCTAssertNil(screen.element("conversation-connection-line"))
    }

    func testRefusalsAndConfirmationsUseColorOnlyForTheFailureIcon() throws {
        for scheme in [ColorScheme.light, .dark] {
            let confirm = NaraAlert(
                model: NaraAlertModel(id: "stop", title: "모두 멈출까요?", message: "진행 중인 일을 멈춰요.", primaryLabel: "모두 멈추기", secondaryLabel: "취소"),
                onPrimary: {},
                onSecondary: {}
            )
            XCTAssertNil(try coloredColumns(confirm, scheme), "확인 창에 색이 있습니다")

            let refusal = RefusalNoticeBanner(title: "보내지 못했습니다", detail: "호스트가 답하지 않았습니다.")
            let colored = try XCTUnwrap(try coloredColumns(refusal, scheme), "실패 아이콘이 보이지 않습니다")
            XCTAssertLessThanOrEqual(colored.upperBound, 12 + 20 + 1)
        }
    }

    private func coloredColumns(_ view: some View, _ scheme: ColorScheme) throws -> ClosedRange<Int>? {
        let renderer = ImageRenderer(
            content: view
                .frame(width: 320)
                .background(AgentFlowPalette.resolved(for: scheme).bg)
                .environment(\.colorScheme, scheme)
        )
        renderer.scale = 1
        let image = NSBitmapImageRep(cgImage: try XCTUnwrap(renderer.cgImage))
        let columns = (0..<image.pixelsWide).filter { x in
            (0..<image.pixelsHigh).contains { y in
                guard let color = image.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { return false }
                let parts = [color.redComponent, color.greenComponent, color.blueComponent]
                return parts.max()! - parts.min()! > 0.08
            }
        }
        guard let first = columns.first, let last = columns.last else { return nil }
        return first...last
    }
}
#endif
