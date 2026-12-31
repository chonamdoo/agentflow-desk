#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import SwiftUI
import XCTest

@MainActor
@Observable
private final class ParityProbe {
    var taps = 0
    var selection: ComposerModel?
}

private struct ButtonUnderPill: View {
    let tracker: ScrollToEndTracker
    let probe: ParityProbe

    var body: some View {
        Button { probe.taps += 1 } label: {
            Color.gray.contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .scrollToEndPill(tracker)
    }
}

private struct PickerScene: View {
    let probe: ParityProbe
    let models: [ComposerModel]
    let autonomy: SessionAutonomy?

    var body: some View {
        ComposerModelSheet(
            target: .session("s1"),
            currentProvider: "synthetic-a",
            currentModel: "a-1",
            autonomy: autonomy,
            selection: Binding(get: { probe.selection }, set: { probe.selection = $0 }),
            models: models,
            error: nil,
            onClose: {}
        )
    }
}

@MainActor
final class IosChatParityTests: XCTestCase {
    private let models = [
        ComposerModel(accountId: "one", provider: "synthetic-a", model: "a-1", label: "Alpha", efforts: ["low", "high"], defaultEffort: "low"),
        ComposerModel(accountId: "two", provider: "synthetic-b", model: "b-1", label: "Beta")
    ]

    func testHiddenScrollPillLetsTouchesReachWhatIsUnderIt() {
        let tracker = ScrollToEndTracker()
        let probe = ParityProbe()
        var jumps = 0
        tracker.jump = { jumps += 1 }
        let screen = HostedScreen(ButtonUnderPill(tracker: tracker, probe: probe), width: 320, height: 400)
        defer { screen.close() }
        screen.show()
        let pillCenter = NSPoint(x: 160, y: 8 + ScrollToEndPill.height / 2)

        XCTAssertNil(screen.element(ScrollToEndPill.accessibilityId))
        XCTAssertFalse(screen.shows("맨 아래로"))
        screen.click(pillCenter)
        XCTAssertEqual(probe.taps, 1)
        XCTAssertEqual(jumps, 0)

        tracker.scrolled(distanceFromEnd: 400, viewportHeight: 400)
        screen.settle()
        XCTAssertNotNil(screen.element(ScrollToEndPill.accessibilityId))
        screen.click(pillCenter)
        XCTAssertEqual(jumps, 1)
        XCTAssertEqual(probe.taps, 1)
    }

    func testPickerChangesOnlyTheModelAndNeverThePermission() throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "IosChatParityTests"))
        defaults.removePersistentDomain(forName: "IosChatParityTests")
        defer { defaults.removePersistentDomain(forName: "IosChatParityTests") }
        let probe = ParityProbe()
        let screen = HostedScreen(
            PickerScene(probe: probe, models: models, autonomy: SessionAutonomy(requested: "full", effective: "read_only"))
                .defaultAppStorage(defaults),
            width: 320,
            height: 700
        )
        defer { screen.close() }

        XCTAssertNotNil(screen.element("composer-model-row-a-1"))
        XCTAssertNil(screen.element("composer-model-row-b-1"))
        XCTAssertTrue(screen.press("composer-option-permission"))
        XCTAssertNil(probe.selection)
        XCTAssertTrue(screen.shows("읽기 전용"))
        XCTAssertTrue(screen.texts().contains { $0.contains(ComposerPermissionDisplay.phoneNotice) })

        XCTAssertTrue(screen.press("composer-model-row-a-1"))
        XCTAssertTrue(screen.press("composer-model-apply"))
        XCTAssertEqual(probe.selection?.model, "a-1")
        XCTAssertEqual(probe.selection?.effort, "low")

        XCTAssertTrue(screen.press("composer-model-rail-synthetic-b"))
        XCTAssertTrue(screen.press("composer-model-star-b-1"))
        XCTAssertTrue(screen.press("composer-model-favorites"))
        XCTAssertNotNil(screen.element("composer-model-row-b-1"))
        XCTAssertNil(screen.element("composer-model-row-a-1"))
        XCTAssertEqual(probe.selection?.model, "a-1")
    }

    func testQuestionCardsKeepTheirDistanceInEveryLayout() throws {
        let json = #"""
        {"session":{"id":"s1","projectId":"p1","title":"배포 대화","status":"running","role":"agent"},
         "items":[
          {"sessionId":"s1","turnId":"t1","position":1,"item":{"id":"m1","kind":"assistant_message","text":"배포 전에 확인할게요."}},
          {"sessionId":"s1","turnId":"t1","position":2,"item":{"id":"q1","kind":"user_question","requestId":"req-1","status":"in_progress",
            "questions":[{"id":"where","header":"위치","question":"어디에 배포할까요? 운영에 올리면 모두에게 바로 보여요.","options":[{"id":"a","label":"운영"},{"id":"b","label":"시험"}],"multiSelect":false,"allowFreeText":true}]}},
          {"sessionId":"s1","turnId":"t1","position":3,"item":{"id":"q2","kind":"user_question","requestId":"req-2","status":"in_progress",
            "questions":[{"id":"when","header":"시간","question":"언제 할까요?","options":[{"id":"c","label":"지금"},{"id":"d","label":"내일"}],"multiSelect":false,"allowFreeText":false}]}}
         ]}
        """#
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s1")
        let layouts: [(CGFloat, CGFloat, DynamicTypeSize)] = [(320, 1600, .large), (844, 1600, .large), (320, 2400, .accessibility3)]
        for (width, height, typeSize) in layouts {
            let initial = ProjectSessionState(sessionId: "s1")
            let state = ProjectSessionReducer().reduce(state: initial, intent: .loaded(detail, generation: initial.loadGeneration)).state
            let store = ProjectSessionStore(initialState: state, reducer: ProjectSessionReducer()) { _, _ in }
            let screen = HostedScreen(
                ProjectSessionView(sessionId: "s1", projectName: "앱", initialTitle: "배포 대화", store: store, sessionScope: .standard, hostId: "desk")
                    .environment(\.dynamicTypeSize, typeSize),
                width: width,
                height: height
            )
            defer { screen.close() }
            let first = try XCTUnwrap(screen.frame("session-question-req-1"))
            let second = try XCTUnwrap(screen.frame("session-question-req-2"))
            XCTAssertGreaterThanOrEqual(first.minY - second.maxY, 12, "\(width) \(typeSize)")
            XCTAssertLessThanOrEqual(first.width, width)
        }
    }

    func testTodoLeavesTheTranscriptButOpensInTheInfoSheet() {
        let state = ProjectSessionState(
            sessionId: "s1",
            session: ProjectSessionSummary(id: "s1", projectId: "p1", title: "배포 대화", status: "idle", autonomy: SessionAutonomy(effective: "read_only")),
            reportedTodoLists: [SessionReportedTodoList(id: "td", todos: [SessionReportedTodoEntry(id: "1", text: "시험 돌리기", status: .pending)])]
        )
        let store = ProjectSessionStore(initialState: state, reducer: ProjectSessionReducer()) { _, _ in }
        let screen = HostedScreen(
            ProjectSessionView(
                sessionId: "s1", projectName: "앱", initialTitle: "배포 대화", store: store,
                sessionScope: .readonly, hostId: "desk", workItemsIsExpired: true
            )
            .environment(\.naraSheetCoordinator, NaraSheetCoordinator()),
            height: 800
        )
        defer { screen.close() }
        screen.show()

        XCTAssertNil(screen.element("session-autonomy"))
        XCTAssertNil(screen.element("session-work-items-toggle"))
        XCTAssertTrue(screen.press("session-card-deck-summary"))
        XCTAssertNotNil(screen.element("session-autonomy"))
        XCTAssertNotNil(screen.element("session-work-items-toggle"))
    }

    func testHostRowSaysWhetherTheComputerIsLocalOrRemote() throws {
        for (transport, expected) in [(TransportKind.loopback, "로컬 · 작업실 맥"), (.tailscaleMagicDNS, "원격 · 작업실 맥"), (.lan, "원격 · 작업실 맥")] {
            let profile = RemoteHostProfile(
                id: "h", label: "저장된 이름", baseURL: try XCTUnwrap(URL(string: "https://desk.example")),
                environmentId: "env", scope: .readonly, transport: transport
            )
            let identity = HostIdentityLine.text(profile: profile, hostName: "작업실 맥")
            XCTAssertEqual(identity, expected)
            let screen = HostedScreen(
                HostResourcesSheetView(
                    state: HostResourcesState(hostId: "h"), currentProjectId: nil, hostIdentity: identity,
                    onSnooze: { _ in }, onShowAgain: {}, onClose: {}
                )
            )
            defer { screen.close() }
            XCTAssertNotNil(screen.element("host-identity-row"))
            XCTAssertTrue(screen.texts().contains { $0.contains(expected) })
        }
    }

    func testWorkItemsInsideInfoSheetUsesPushCallbackAndPreservesDrafts() async {
        let vm = SessionWorkItemsViewModel()
        let item = SessionWorkItem(
            id: "w-1",
            sessionId: "s1",
            projectId: "p1",
            originTurnSeq: 1,
            title: "배포 확인",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .open,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-28T00:00:00Z",
            updatedAt: "2026-12-28T00:00:00Z"
        )
        await vm.load(sessionId: "s1", hostId: "desk", authContextKey: "desk:rw", repository: nil)
        vm.setEvidenceDraft("commit 1234", forItemId: item.id)

        var destinations: [SessionWorkItemsDestination] = []
        let first = HostedScreen(
            SessionWorkItemsSectionView(
                sessionId: "s1",
                hostId: "desk",
                canMutate: true,
                initiallyExpanded: true,
                repository: nil,
                viewModel: vm,
                onOpenDestination: { destinations.append($0) }
            )
        )
        first.show()
        XCTAssertTrue(first.press("session-work-items-add"))
        XCTAssertTrue(first.press("session-work-items-history-button"))
        XCTAssertEqual(destinations, [.create, .history(workItemId: nil)])
        first.close()

        let reopenedSection = HostedScreen(
            SessionWorkItemsSectionView(
                sessionId: "s1",
                hostId: "desk",
                canMutate: true,
                initiallyExpanded: true,
                repository: nil,
                viewModel: vm,
                onOpenDestination: { destinations.append($0) }
            )
        )
        reopenedSection.show()
        reopenedSection.settle()
        reopenedSection.close()

        let reopened = HostedScreen(
            SessionWorkItemsDestinationView(
                destination: .verify(item),
                viewModel: vm,
                sessionId: "s1",
                hostId: "desk",
                authContextKey: nil,
                isExpired: false,
                canMutate: true,
                repository: nil,
                showsCancelButton: false,
                onClose: {}
            )
        )
        defer { reopened.close() }
        XCTAssertEqual(vm.evidenceDraft(for: item), "commit 1234")
        XCTAssertNotNil(reopened.element("session-work-items-verify-evidence-input"))

        let infoState = ProjectSessionState(
            sessionId: "s1",
            session: ProjectSessionSummary(id: "s1", projectId: "p1", title: "배포 대화", status: "idle"),
            reportedTodoLists: [SessionReportedTodoList(id: "td", todos: [SessionReportedTodoEntry(id: "1", text: "시험 돌리기", status: .pending)])]
        )
        let store = ProjectSessionStore(initialState: infoState, reducer: ProjectSessionReducer()) { _, _ in }
        let coordinator = NaraSheetCoordinator()
        let sessionScreen = HostedScreen(
            ProjectSessionView(
                sessionId: "s1", projectName: "앱", initialTitle: "배포 대화", store: store,
                sessionScope: .standard, hostId: "desk", workItemsIsExpired: true
            )
            .environment(\.naraSheetCoordinator, coordinator),
            height: 800
        )
        defer { sessionScreen.close() }
        sessionScreen.show()
        XCTAssertTrue(sessionScreen.press("session-card-deck-summary"))
        XCTAssertEqual(coordinator.activeSheetId, "session-info")
        XCTAssertTrue(sessionScreen.press("session-work-items-history-button"))
        XCTAssertEqual(coordinator.activeSheetId, "session-info")
        XCTAssertEqual(coordinator.rejectedNestedSheetCount, 0)
    }

    func testFocusedSessionInfoDoesNotBypassSheetCoordinator() {
        let coordinator = NaraSheetCoordinator()
        XCTAssertTrue(coordinator.presentSheet(id: "session-recall-search"))
        var state = ProjectSessionState(
            sessionId: "s1",
            session: ProjectSessionSummary(id: "s1", projectId: "p1", title: "검색 대화", status: "idle"),
            reportedTodoLists: [SessionReportedTodoList(id: "td", todos: [SessionReportedTodoEntry(id: "1", text: "확인", status: .pending)])]
        )
        state.queuedMessages = [
            QueuedSessionMessage(id: "q-1", sessionId: "s1", text: "첫 대기"),
            QueuedSessionMessage(id: "q-2", sessionId: "s1", text: "둘째 대기")
        ]
        let store = ProjectSessionStore(initialState: state, reducer: ProjectSessionReducer()) { _, _ in }
        let screen = HostedScreen(
            NavigationStack {
                ProjectSessionView(
                    sessionId: "s1", projectName: "앱", initialTitle: "검색 대화", store: store,
                    sessionScope: .standard, hostId: "desk"
                )
                .focusing(TranscriptFocus(itemId: "m1"))
            }
            .environment(\.naraSheetCoordinator, coordinator),
            height: 800
        )
        defer { screen.close() }
        screen.show()

        XCTAssertTrue(screen.press("session-queue-earlier-toggle"))
        XCTAssertEqual(coordinator.activeSheetId, "session-recall-search")
        XCTAssertEqual(coordinator.rejectedNestedSheetCount, 1)

        XCTAssertTrue(screen.press("session-card-deck-summary"))
        XCTAssertEqual(coordinator.activeSheetId, "session-recall-search")
        XCTAssertEqual(coordinator.rejectedNestedSheetCount, 1)
    }

    func testPickerShowsUnknownInsteadOfMobileScopeWhenAutonomyIsNil() throws {
        let standardDisplay = ComposerPermissionDisplay.resolve(autonomy: nil, scope: .standard)
        XCTAssertEqual(standardDisplay.value, "확인할 수 없음")
        XCTAssertTrue(standardDisplay.detail.contains("연결 범위: 표준"))

        let readonlyDisplay = ComposerPermissionDisplay.resolve(autonomy: nil, scope: .readonly)
        XCTAssertEqual(readonlyDisplay.value, "확인할 수 없음")
        XCTAssertTrue(readonlyDisplay.detail.contains("연결 범위: 읽기 전용"))

        XCTAssertEqual(BotLiveRunView.botComposerAutonomy(nil), nil)
        XCTAssertEqual(
            BotLiveRunView.botComposerAutonomy(
                BotSummary(
                    id: "b1", slug: "b", displayName: "봇", role: "general",
                    state: .idle, cardState: .idle, autonomyLevel: 1, policyEpoch: 1,
                    pendingApprovals: 0, writeMode: "workspace_write"
                )
            ),
            SessionAutonomy(requested: "auto")
        )
        XCTAssertEqual(
            BotLiveRunView.botComposerAutonomy(
                BotSummary(
                    id: "b2", slug: "b", displayName: "봇", role: "general",
                    state: .idle, cardState: .idle, autonomyLevel: 1, policyEpoch: 1,
                    pendingApprovals: 0, writeMode: "read_only"
                )
            ),
            SessionAutonomy(requested: "read_only")
        )

        let defaults = try XCTUnwrap(UserDefaults(suiteName: "IosChatParityTests.UnknownAutonomy"))
        defaults.removePersistentDomain(forName: "IosChatParityTests.UnknownAutonomy")
        defer { defaults.removePersistentDomain(forName: "IosChatParityTests.UnknownAutonomy") }
        let probe = ParityProbe()
        let screen = HostedScreen(
            PickerScene(probe: probe, models: models, autonomy: nil)
                .defaultAppStorage(defaults),
            width: 320,
            height: 700
        )
        defer { screen.close() }

        XCTAssertTrue(screen.shows("확인할 수 없음"))
        XCTAssertNotNil(screen.element("composer-option-effort-reason"))
        XCTAssertTrue(screen.shows("모델을 고르면 바꿀 수 있어요"))

        XCTAssertTrue(screen.press("composer-model-rail-synthetic-b"))
        XCTAssertTrue(screen.press("composer-model-row-b-1"))
        XCTAssertTrue(screen.shows("이 모델은 추론 강도를 지원하지 않아요"))
    }
}
#endif
