#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import XCTest

private struct ScriptedRealtimeClient: RoomRealtimeClient {
    let events: AsyncStream<DeskSessionEvent>
    func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> { AsyncStream { $0.finish() } }
    func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent> { AsyncStream { $0.finish() } }
    func streamSessionEvents(sessionId: String) -> AsyncStream<DeskSessionEvent> { events }
}

@MainActor
final class WorkTasksTests: XCTestCase {
    private let list = "GET /api/sessions/s-pm/work-tasks"
    private let resume = "POST /api/sessions/s-pm/work-tasks/t-dev/resume"
    private let respond = "POST /api/sessions/s-copy/respond"

    override func tearDown() async throws {
        UserDefaults.standard.removeObject(forKey: LastChatStore.key)
        resetDependencies()
    }

    private func resetDependencies() {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    private func tasksJSON(question: Bool = true, paused: Bool = true, revision: String = "0000000000000001", answers: Int = 1) -> String {
        let copy = question
            ? #""status":"needs_review","reason":"question","request":{"id":"wreq-1","type":"question","sessionId":"s-copy","title":"말투를 어떻게 할까요?","options":[]}"#
            : #""status":"running","reason":null,"activity":"문구 쓰는 중","request":null"#
        let dev = paused ? #""status":"paused","reason":"user","canResume":true"# : #""status":"running","reason":null,"canResume":false"#
        return #"""
        {"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"\#(revision)","pm":{"answerCount":\#(answers),"latestAnswerAt":null},"tasks":[
        {"id":"t-copy","ref":"copy","title":"모집 문구","sessionId":"s-copy","todo":{"done":1,"total":3},"startedAt":"2026-12-23T00:00:00.000Z",\#(copy)},
        {"id":"t-poster","ref":"poster","title":"포스터 시안","sessionId":"s-poster","status":"needs_review","reason":"result",
         "request":{"id":"wreq-2","type":"result","title":"시안을 골라 주세요","options":[{"id":"a","title":"따뜻한 색"}]}},
        {"id":"t-dev","ref":"dev","title":"신청 화면","sessionId":null,\#(dev)},
        {"id":"t-post","ref":"post","title":"예약 게시","sessionId":null,"status":"waiting","reason":"dependency","waitingFor":[{"ref":"copy","title":"모집 문구"}]},
        {"id":"t-old","ref":"old","title":"자료 조사","sessionId":null,"status":"done","reason":null}]}
        """#
    }

    private func sessionJSON(_ id: String, _ title: String) -> String {
        id == "s-pm"
            ? #"{"id":"s-pm","projectId":"p","title":"\#(title)","status":"idle","role":"pm","updatedAt":"2026-12-02T00:00:00.000Z"}"#
            : #"{"id":"\#(id)","projectId":"p","title":"\#(title)","status":"idle","role":"worker","purpose":"work_task","parentSessionId":"s-pm","updatedAt":"2026-12-23T00:00:00.000Z"}"#
    }

    private func replyWithSessions(_ desk: ScreenActionDesk) {
        desk.server.reply(list, tasksJSON())
        for (id, title) in [("s-pm", "봄 모집 준비"), ("s-copy", "모집 문구"), ("s-poster", "포스터 시안")] {
            desk.server.reply("GET /api/sessions/\(id)", #"{"session":\#(sessionJSON(id, title)),"items":[]}"#)
        }
    }

    private func ui(
        _ desk: ScreenActionDesk, _ model: WorkTasksModel,
        openTask: @escaping (WorkTask, String) -> Void = { _, _ in }, openPm: @escaping (String) -> Void = { _ in }
    ) -> WorkTasksUi {
        WorkTasksUi(
            model: model, repository: WorkspaceClient(api: desk.api, profiles: desk.profiles, host: desk.profile),
            contextKey: "desk", openTask: openTask, openPm: openPm
        )
    }

    private func screen(
        _ id: String, _ desk: ScreenActionDesk, _ store: ProjectSessionStore, _ ui: WorkTasksUi,
        scope: MobileScope = .standard, events: AsyncStream<DeskSessionEvent>? = nil, colorScheme: ColorScheme = .light
    ) -> HostedScreen {
        var view = ProjectSessionView(
            sessionId: id, projectName: "독서 모임", initialTitle: "대화", store: store,
            realtimeClient: events.map(ScriptedRealtimeClient.init), sessionScope: scope, hostId: "desk"
        )
        view.workTasks = ui
        return HostedScreen(view, colorScheme: colorScheme, width: 320)
    }

    private func appeared(_ id: String, on screen: HostedScreen) async {
        await waitForScreen(id) {
            screen.settle()
            return screen.element(id) != nil
        }
    }

    func testTheStripAndNotesSayWhatNeedsThePerson() throws {
        let board = try JSONDecoder().decode(WorkTasksResponseDTO.self, from: Data(tasksJSON().utf8)).toDomain(expectedSessionId: "s-pm")
        XCTAssertEqual(board.stripLabel, "확인 필요 2 · 작업 5개")
        XCTAssertEqual(board.summary, "2개 확인 필요 · 1개 멈춤")
        XCTAssertEqual(board.tasks.map(\.note), [
            "확인 필요 · 질문이 있어요", "확인 필요 · 결과가 나왔어요", "멈춤", "모집 문구 작업이 끝나면 시작", "완료"
        ])
        XCTAssertEqual(board.tasks[0].elapsedLabel(now: try XCTUnwrap(board.tasks[0].startedAt).addingTimeInterval(125 * 60)), "2시간")
        XCTAssertNil(board.tasks[2].elapsedLabel(now: .now))
        XCTAssertEqual(board.tasks[0].request?.question?.questions.first?.allowsFreeText, true)
        XCTAssertNil(board.tasks[1].request?.question)
        XCTAssertEqual(WorkTaskStatus(wire: "something_new"), .needsReview)
        XCTAssertNil(WorkTaskRequest(id: "r", kind: .init(wire: "something_new"), title: "확인").question)
        XCTAssertEqual(
            WorkTaskRequest(id: "r", kind: .sendCheck, title: "보냈나요?").question?.questions.first?.options.map(\.id), ["sent", "not_sent"]
        )
        let planned = WorkTaskBoard(
            sessionId: "s-pm", revision: "", pmAnswerCount: 0, tasks: [WorkTask(id: "t", title: "작업", status: .notStarted)]
        )
        XCTAssertFalse(planned.isStarted)
        XCTAssertThrowsError(
            try JSONDecoder().decode(WorkTasksResponseDTO.self, from: Data(tasksJSON().utf8)).toDomain(expectedSessionId: "other")
        )
    }

    func testAServerUpdateCarriesTheParentSessionAndRevision() {
        let frame = #"{"type":"work_tasks","action":"updated","projectId":"p","sessionId":"s-pm","revision":"0000000000000002","at":"2026-12-23T00:00:00.000Z"}"#
        XCTAssertEqual(
            DeskRealtimeFrameParser.parseSessionEvents(from: Data(frame.utf8), sessionId: "s-copy"),
            [.workTasksUpdated(sessionId: "s-pm", revision: "0000000000000002")]
        )
    }

    func testTheTaskQuestionIsAnsweredOnceFromItsOwnSession() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let model = WorkTasksModel()
        var returned: [String] = []
        let screen = screen("s-copy", desk, store, ui(desk, model, openPm: { returned.append($0) }))
        defer { screen.close() }
        await appeared("session-question-wreq-1", on: screen)
        XCTAssertNotNil(screen.element("assigned-work-task"))
        XCTAssertFalse(screen.press("session-question-send"))

        store.send(.updateQuestionText(requestId: "wreq-1", questionId: "answer", text: "친근하게"))
        store.send(.forceRefresh)
        await waitForScreen("다시 읽은 뒤에도 남은 답") { !store.state.isLoading && !store.state.isFetching }
        XCTAssertEqual(store.state.questionDrafts["wreq-1"]?.freeText, ["answer": "친근하게"])
        desk.server.reply(respond, #"{"ok":true,"requestId":"wreq-1"}"#)
        desk.server.reply(list, tasksJSON(question: false, revision: "0000000000000002"))
        XCTAssertTrue(screen.press("session-question-send"))
        XCTAssertFalse(screen.press("session-question-send"))
        await waitForScreen("답한 뒤 새 목록") { model.board?.tasks.first?.status == .running }
        let sent = desk.server.requests(respond)
        XCTAssertEqual(sent.count, 1)
        XCTAssertEqual(
            try JSONSerialization.jsonObject(with: Data(XCTUnwrap(sent.first).body.utf8)) as? NSDictionary,
            ["requestId": "wreq-1", "response": ["kind": "answer", "answers": ["answer": ["친근하게"]]]]
        )
        await waitForScreen("질문 카드가 사라짐") {
            screen.settle()
            return screen.element("session-question-wreq-1") == nil
        }
        XCTAssertTrue(screen.press("work-task-back-to-pm"))
        XCTAssertEqual(returned, ["s-pm"])
    }

    func testAResultThatCannotBeShownIsNotAnswerableFromThePhone() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = screen("s-poster", desk, store, ui(desk, WorkTasksModel()), colorScheme: .dark)
        defer { screen.close() }
        await appeared("assigned-work-task", on: screen)
        XCTAssertTrue(screen.identifiers().contains("work-task-review-on-mac"))
        XCTAssertNil(screen.element("session-question-send"))
        XCTAssertNil(store.state.taskQuestion)
    }

    func testTheListOpensATaskAndResumesAPausedOneOnce() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        desk.server.reply(resume, "{}")
        let model = WorkTasksModel()
        var opened: [String] = []
        var closed = 0
        let ui = ui(desk, model, openTask: { opened.append("\($0.id) \($1)") })
        model.bind(ui.binding(pmSessionId: "s-pm"), repository: ui.repository, viewingPm: true)
        await waitForScreen("목록") { model.board != nil }
        func listScreen(canWrite: Bool) throws -> HostedScreen {
            HostedScreen(
                WorkTaskList(
                    ui: ui, board: try XCTUnwrap(model.board), currentSessionId: "s-pm", canWrite: canWrite, close: { closed += 1 }
                ),
                width: 320
            )
        }
        let readonly = try listScreen(canWrite: false)
        XCTAssertNil(readonly.element("work-task-resume-t-dev"))
        readonly.close()

        let screen = try listScreen(canWrite: true)
        defer { screen.close() }
        XCTAssertTrue(screen.press("work-task-t-copy"))
        XCTAssertEqual(opened, ["t-copy s-copy"])
        XCTAssertEqual(closed, 1)
        XCTAssertNil(screen.element("work-task-t-old"))
        XCTAssertTrue(screen.press("work-tasks-done-toggle"))
        XCTAssertNotNil(screen.element("work-task-t-old"))

        desk.server.reply(list, tasksJSON(paused: false))
        XCTAssertTrue(screen.press("work-task-resume-t-dev"))
        XCTAssertFalse(screen.press("work-task-resume-t-dev"))
        await waitForScreen("다시 시작한 작업") { model.board?.tasks[2].status == .running }
        XCTAssertEqual(desk.server.requests(resume).count, 1)
    }

    func testAServerUpdateIsReadOnlyWhenTheRevisionChanged() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let model = WorkTasksModel()
        let (events, source) = AsyncStream.makeStream(of: DeskSessionEvent.self)
        let screen = screen("s-copy", desk, store, ui(desk, model), events: events)
        defer { screen.close() }
        await appeared("work-tasks-strip", on: screen)
        let loads = desk.server.requests(list).count
        source.yield(.workTasksUpdated(sessionId: "s-pm", revision: "0000000000000001"))
        source.yield(.workTasksUpdated(sessionId: "s-other", revision: "0000000000000009"))
        desk.server.reply(list, tasksJSON(question: false, revision: "0000000000000002", answers: 3))
        source.yield(.workTasksUpdated(sessionId: "s-pm", revision: "0000000000000002"))
        await waitForScreen("바뀐 목록") { model.board?.revision == "0000000000000002" }
        XCTAssertEqual(desk.server.requests(list).count, loads + 1)
        XCTAssertEqual(model.unreadPmAnswers, 2)
        model.bind(model.binding, repository: ui(desk, model).repository, viewingPm: true)
        XCTAssertEqual(model.unreadPmAnswers, 0)
    }

    func testAServerWithoutTheListHidesIt() async throws {
        let desk = try await ScreenActionDesk()
        let ui = ui(desk, WorkTasksModel())
        for (status, code) in [(503, "capability_unavailable"), (404, "work_tasks_not_found")] {
            desk.server.reply(list, status: status, #"{"error":{"code":"\#(code)","message":"없음"}}"#)
            let board = try await ui.repository.workTasks(sessionId: "s-pm")
            XCTAssertNil(board, code)
        }
        desk.server.reply(list, status: 500, #"{"error":{"code":"internal","message":"오류"}}"#)
        do {
            _ = try await ui.repository.workTasks(sessionId: "s-pm")
            XCTFail("서버 오류를 숨겼습니다")
        } catch {}
    }

    private func openApp(capability: String) async throws -> (desk: ScreenActionDesk, stores: AppStores, router: AppRouter, screen: HostedScreen) {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        let sessions = [("s-pm", "봄 모집 준비"), ("s-copy", "모집 문구"), ("s-poster", "포스터 시안")].map(sessionJSON).joined(separator: ",")
        desk.server.reply("GET /api/snapshot", #"""
        {"projects":[{"id":"p","name":"독서 모임","path":"/p"}],"sessions":[\#(sessions)],
         "capabilities":{"schema":1,"items":{"sessions.pm_work_tasks":{"state":"\#(capability)"}}}}
        """#)
        desk.server.reply("GET /api/health", #"{"ok":true}"#)
        desk.server.reply("GET /api/mobile/devices", #"{"devices":[]}"#)
        resetDependencies()
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        Container.shared.roomRealtimeClient.register { ScriptedRealtimeClient(events: AsyncStream { $0.finish() }) }
        let stores = AppStores(receivesSystemNotifications: false)
        let router = AppRouter()
        return (desk, stores, router, HostedScreen(RootView(router: router, stores: stores), height: 844))
    }

    func testTheAppShowsTasksOnlyWhenTheServerSupportsThem() async throws {
        for capability in ["disabled", "available"] {
            let (desk, stores, router, screen) = try await openApp(capability: capability)
            await waitForScreen("PM 대화") { stores.projectSession.state.session?.id == "s-pm" }
            XCTAssertEqual(stores.projects.state.projects.first?.sessions.map(\.id), ["s-pm"])
            if capability == "available" {
                await appeared("work-tasks-strip", on: screen)
                router.openWorkTask(.workTask(projectId: "p", sessionId: "s-copy", projectName: "독서 모임", title: "모집 문구"))
                screen.settle()
                XCTAssertEqual(LastChatStore().chat(on: desk.profile.id), LastChat(projectId: "p", sessionId: "s-pm"))
            } else {
                screen.settle()
                XCTAssertNil(screen.element("work-tasks-strip"))
                XCTAssertTrue(desk.server.requests(list).isEmpty)
            }
            screen.close()
        }
    }

    func testReturningToThePmKeepsOneCopyOfEachConversation() {
        func task(_ id: String) -> AppRoute { .workTask(projectId: "p", sessionId: id, projectName: "독서 모임", title: id) }
        let pm = ChatRoot.session(projectId: "p", sessionId: "s-pm", projectName: "독서 모임", title: "봄 모집 준비")
        let pmRoute = AppRoute.projectSession(projectId: "p", sessionId: "s-pm", projectName: "독서 모임", initialTitle: "봄 모집 준비")
        let router = AppRouter()
        router.showChat(pm)
        router.openWorkTask(task("a"))
        router.openWorkTask(task("b"))
        XCTAssertEqual(router.homePath, [task("b")])
        XCTAssertNil(router.openedSession)
        router.returnToPm(pm)
        XCTAssertEqual(router.homePath, [])

        router.selectedTab = .projects
        router.push(pmRoute)
        router.openWorkTask(task("a"))
        router.returnToPm(pm)
        XCTAssertEqual(router.projectsPath, [pmRoute])

        router.selectedTab = .confirmations
        router.push(.projectSession(projectId: "p", sessionId: "a", projectName: "독서 모임", initialTitle: "a"))
        router.returnToPm(pm)
        XCTAssertEqual(router.confirmationsPath, [pmRoute])
    }
}
#endif
