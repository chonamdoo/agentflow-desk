#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import WebKit
import XCTest

private struct ScriptedRealtimeClient: RoomRealtimeClient {
    let events: AsyncStream<DeskSessionEvent>
    func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> { AsyncStream { $0.finish() } }
    func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent> { AsyncStream { $0.finish() } }
    func streamSessionEvents(sessionId: String) -> AsyncStream<DeskSessionEvent> { events }
}

private actor RecordingAlertCenter: LocalAlertCenter {
    struct Alert: Equatable {
        let identifier: String
        let body: String
        let userInfo: [String: String]
    }

    private(set) var posted: [Alert] = []
    private(set) var delivered: [String]
    private var authorized = true

    init(delivered: [String] = []) { self.delivered = delivered }
    func setAuthorized(_ value: Bool) { authorized = value }
    func isAuthorized() -> Bool { authorized }
    func add(identifier: String, body: String, userInfo: [String: String]) {
        posted.append(Alert(identifier: identifier, body: body, userInfo: userInfo))
        delivered.append(identifier)
    }
    func deliveredIdentifiers() -> [String] { delivered }
    func remove(identifiers: [String]) { delivered.removeAll { identifiers.contains($0) } }
}

@MainActor
final class WorkTasksTests: XCTestCase {
    private let list = "GET /api/sessions/s-pm/work-tasks"
    private let resume = "POST /api/sessions/s-pm/work-tasks/t-dev/resume"
    private let respond = "POST /api/sessions/s-copy/respond"
    private let poster = "GET /api/sessions/s-pm/work-tasks/t-poster"
    private let respondPoster = "POST /api/sessions/s-poster/respond"
    private let plans = "GET /api/projects/p/swarm/batches"
    private let recipients = (1...12).map { "reader\($0)@example.com" }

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

    private func posterDetail(format: String = "svg") -> String {
        #"""
        {"task":{"id":"t-poster"},"request":{"id":"wreq-2","type":"result","title":"시안을 골라 주세요","content":{"summary":"두 가지를 만들었어요.","options":[
        {"id":"a","title":"따뜻한 색","format":"\#(format)","content":"<svg></svg>"},
        {"id":"b","title":"차분한 색","format":"markdown","content":"차분한 시안 설명"}]}},"result":null}
        """#
    }

    private func plannedJSON() -> String {
        #"""
        {"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"0000000000000001","pm":{"answerCount":0},"tasks":[
        {"id":"t-1","ref":"copy","batchId":"b-1","title":"모집 문구","sessionId":null,"status":"not_started","reason":"plan_not_approved"},
        {"id":"t-2","ref":"post","batchId":"b-1","title":"예약 게시","sessionId":null,"status":"not_started","reason":"plan_not_approved"}]}
        """#
    }

    private func review(_ content: String, type: String = "result") throws -> WorkTaskReview? {
        let json = #"{"task":{"id":"t"},"request":{"id":"r","type":"\#(type)","content":\#(content)},"result":null}"#
        return try JSONDecoder().decode(WorkTaskDetailDTO.self, from: Data(json.utf8)).toDomain(expectedTaskId: "t").review
    }

    private func sessionJSON(_ id: String, _ title: String) -> String {
        id == "s-pm"
            ? #"{"id":"s-pm","projectId":"p","title":"\#(title)","status":"idle","role":"pm","updatedAt":"2026-12-02T00:00:00.000Z"}"#
            : #"{"id":"\#(id)","projectId":"p","title":"\#(title)","status":"idle","role":"worker","purpose":"work_task","parentSessionId":"s-pm","updatedAt":"2026-12-23T00:00:00.000Z"}"#
    }

    private func replyWithSessions(_ desk: ScreenActionDesk) {
        desk.server.reply(list, tasksJSON())
        desk.server.reply(poster, posterDetail())
        desk.server.reply(
            "GET /api/sessions/s-pm/work-tasks/t-copy",
            #"{"task":{"id":"t-copy"},"request":{"id":"wreq-1","type":"question","content":{"context":"회원이 읽을 글이에요."}},"result":null}"#
        )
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
        XCTAssertFalse(planned.isShown)
        XCTAssertThrowsError(
            try JSONDecoder().decode(WorkTasksResponseDTO.self, from: Data(tasksJSON().utf8)).toDomain(expectedSessionId: "other")
        )
    }

    private func sharedFixture() throws -> [String: Any] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        url.appendPathComponent("design/fixtures/pm-work-tasks/responses.json")
        return try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
    }

    func testTheSharedListIsReadAsTheServerSendsIt() throws {
        let data = try JSONSerialization.data(withJSONObject: XCTUnwrap(sharedFixture()["list"]))
        let board = try JSONDecoder().decode(WorkTasksResponseDTO.self, from: data).toDomain(expectedSessionId: "session-pm")
        XCTAssertEqual(board.projectId, "project-1")
        XCTAssertEqual(board.revision, "0123456789abcdef")
        XCTAssertEqual(board.stripLabel, "확인 필요 5 · 작업 6개")
        XCTAssertEqual(board.tasks.map(\.status), Array(repeating: .needsReview, count: 5) + [.waiting])
        XCTAssertEqual(board.tasks.last?.note, "포스터 시안, 광고 문구 작업이 끝나면 시작")
        XCTAssertEqual(board.tasks.first?.startedAt, Date(timeIntervalSince1970: 1_798_002_000))
        XCTAssertEqual(board.tasks.map { $0.request?.kind }, [.result, .result, .question, .send, .send, nil])
        let question = try XCTUnwrap(board.tasks[2].request?.question?.questions.first)
        XCTAssertEqual(question.options.map(\.id), ["option-1", "option-2"])
        XCTAssertEqual(question.options.map(\.label), ["서울", "부산"])
        var draft = SessionQuestionDraft()
        draft.toggle(optionId: "option-2", in: question)
        XCTAssertEqual(draft.answers(for: [question]), ["answer": ["option-2"]])
        draft.setText("대전", in: question)
        XCTAssertEqual(draft.answers(for: [question]), ["answer": ["대전"]])
    }

    func testEverySharedDetailCanBeShown() throws {
        let details = try XCTUnwrap(sharedFixture()["details"] as? [String: Any])
        XCTAssertEqual(Set(details.keys), [
            "approvalDone", "approvalOpen", "choiceDone", "choiceOpen", "questionOpen",
            "sendCheckDone", "sendCheckOpen", "sendDone", "sendOpen"
        ])
        func detail(_ name: String) throws -> WorkTaskDetail {
            let raw = try XCTUnwrap(details[name] as? [String: Any])
            let id = try XCTUnwrap((raw["task"] as? [String: Any])?["id"] as? String)
            return try JSONDecoder().decode(WorkTaskDetailDTO.self, from: JSONSerialization.data(withJSONObject: raw))
                .toDomain(expectedTaskId: id)
        }
        XCTAssertEqual(try detail("choiceOpen").review, .choice(summary: "두 가지 색으로 그렸어요", choices: [
            WorkChoice(
                id: "option-1", title: "따뜻한 색",
                document: WorkDocument(format: .svg, content: "<svg xmlns='http://www.w3.org/2000/svg'/>")
            ),
            WorkChoice(id: "option-2", title: "차가운 색", document: WorkDocument(format: .html, content: "<p>차가운 색</p>"))
        ]))
        XCTAssertEqual(
            try detail("approvalOpen").review,
            .approval(summary: nil, document: WorkDocument(format: .markdown, content: "**내일** 신청하세요"))
        )
        XCTAssertEqual(try detail("questionOpen").context, "두 곳의 자료가 있어요")
        XCTAssertEqual(try detail("sendOpen").review, .send(WorkSend(
            account: "홍보 메일", recipients: ["press@example.com", "partner@example.com"], subject: "신청 안내", body: "내일 10시에 신청을 엽니다.", threadId: "thread-1"
        )))
        XCTAssertEqual(try detail("sendCheckOpen").review, .send(WorkSend(
            account: "홍보 채널", recipients: ["#launch"], subject: nil, body: "내일 10시에 신청을 엽니다.", threadId: nil
        )))
        XCTAssertEqual(try detail("choiceDone").outcome?.chosenId, "option-2")
        for name in details.keys where name.hasSuffix("Done") {
            XCTAssertNil(try detail(name).requestId, name)
            XCTAssertNotNil(try detail(name).outcome?.review, name)
        }
    }

    func testTheSharedEventNamesTheParentConversationAndRevision() throws {
        let frame = try JSONSerialization.data(withJSONObject: XCTUnwrap(sharedFixture()["event"]))
        XCTAssertEqual(
            DeskRealtimeFrameParser.parseSessionEvents(from: frame, sessionId: "session-copy"),
            [.workTasksUpdated(sessionId: "session-pm", revision: "0123456789abcdef")]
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
        desk.server.reply(poster, posterDetail(format: "pdf"))
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let model = WorkTasksModel()
        let screen = screen("s-poster", desk, store, ui(desk, model), colorScheme: .dark)
        defer { screen.close() }
        await waitForScreen("작업 내용") {
            screen.settle()
            return model.detail != nil && screen.identifiers().contains("work-task-review-unshown")
        }
        XCTAssertNil(screen.element("work-task-accept"))
        XCTAssertTrue(screen.identifiers().contains("work-task-review-unshown"))
        XCTAssertNil(screen.element("session-question-send"))
        XCTAssertNil(store.state.taskQuestion)
    }

    func testAChosenResultIsSentOnce() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let model = WorkTasksModel()
        let screen = screen("s-poster", desk, store, ui(desk, model))
        defer { screen.close() }
        await appeared("work-choice-b", on: screen)
        XCTAssertFalse(screen.press("work-task-accept"))
        XCTAssertFalse(screen.press("work-task-decline"))
        XCTAssertTrue(screen.press("work-choice-b"))
        desk.server.reply(respondPoster, #"{"ok":true,"requestId":"wreq-2"}"#)
        XCTAssertTrue(screen.press("work-task-accept"))
        await waitForScreen("보낸 답") { model.answeredRequestId == "wreq-2" }
        screen.settle()
        XCTAssertNil(screen.element("work-task-accept"))
        let sent = desk.server.requests(respondPoster)
        XCTAssertEqual(sent.count, 1)
        XCTAssertEqual(
            try JSONSerialization.jsonObject(with: Data(XCTUnwrap(sent.first).body.utf8)) as? NSDictionary,
            ["requestId": "wreq-2", "response": ["kind": "answer", "answers": ["choice": ["b"]]]]
        )
    }

    func testAnUnconfirmedAnswerIsNotShownAsSent() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let model = WorkTasksModel()
        let screen = screen("s-poster", desk, store, ui(desk, model))
        defer { screen.close() }
        await appeared("work-choice-b", on: screen)
        XCTAssertTrue(screen.press("work-choice-b"))
        desk.server.reply(respondPoster, #"{"ok":true,"requestId":"other"}"#)
        XCTAssertTrue(screen.press("work-task-accept"))
        await waitForScreen("답 오류") { model.answerError != nil }
        XCTAssertNil(model.answeredRequestId)
    }

    func testAMessageCarriesEveryRecipientOrCannotBeApproved() throws {
        let listed = recipients.map { "\"\($0)\"" }.joined(separator: ",")
        let whole = #"{"accountLabel":"책방 메일","recipients":[\#(listed)],"subject":"봄 모집 안내","body":"첫 줄\n마지막 줄","threadId":null}"#
        XCTAssertEqual(
            try review(whole, type: "send"),
            .send(WorkSend(account: "책방 메일", recipients: recipients, subject: "봄 모집 안내", body: "첫 줄\n마지막 줄", threadId: nil))
        )
        for broken in [
            #"{"recipients":["a"],"body":"글"}"#, #"{"accountLabel":"메일","recipients":[],"body":"글"}"#,
            #"{"accountLabel":"메일","recipients":["a",7],"body":"글"}"#, #"{"accountLabel":"메일","recipients":["a"]}"#,
            #"{"accountLabel":"메일","recipients":["a"],"body":"글","subject":{"text":"제목"}}"#
        ] {
            XCTAssertNil(try review(broken, type: "send"), broken)
        }
        XCTAssertNil(try review(#"{"format":"pdf","content":"x"}"#))
        XCTAssertNil(try review(#"{"options":[{"id":"a","title":"가","format":"markdown","content":"x"},{"id":"a","title":"나","format":"markdown","content":"y"}]}"#))
        XCTAssertNil(try review(whole, type: "something_new"))
        XCTAssertEqual(
            try review(#"{"summary":null,"format":"html","content":"<p>안내</p>"}"#),
            .approval(summary: nil, document: WorkDocument(format: .html, content: "<p>안내</p>"))
        )
    }

    func testTheSendScreenShowsEverythingBeforeApproval() async throws {
        let send = WorkSend(account: "책방 메일", recipients: recipients, subject: nil, body: "첫 줄\n마지막 줄", threadId: "이전 글")
        var answers: [WorkTaskAnswer] = []
        func card(_ blockedReason: String?) -> HostedScreen {
            HostedScreen(
                WorkTaskReviewCard(
                    title: "책방 메일로 보낼까요?", review: .send(send), blockedReason: blockedReason, isSending: false, isSent: false,
                    errorMessage: nil, answer: { answers.append($0) }
                ),
                width: 320
            )
        }
        let blocked = card("보기 전용")
        XCTAssertTrue(blocked.identifiers().contains("work-send-facts"))
        XCTAssertFalse(blocked.press("work-task-accept"))
        blocked.close()
        let screen = card(nil)
        defer { screen.close() }
        XCTAssertTrue(screen.press("work-task-accept"))
        XCTAssertTrue(screen.press("work-task-decline"))
        XCTAssertEqual(answers, [.approve, .deny(nil)])
    }

    func testAProposedPlanCanBeReadWithoutAnApprovalButton() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(list, plannedJSON())
        desk.server.reply(plans, #"""
        {"batches":[{"batchId":"b-1","slices":[
        {"ref":"copy","task":"모집 문구 세 가지를 써 주세요","title":"모집 문구","completion":"human_choice","dependsOn":[],"ownedPaths":[],"acceptanceCommand":""},
        {"ref":"post","task":"예약해 주세요","title":"예약 게시","completion":"human_approval","dependsOn":["copy"],"ownedPaths":["a.md"],"acceptanceCommand":"make check"}]},
        {"batchId":"b-other","slices":[]}]}
        """#)
        let model = WorkTasksModel()
        let ui = ui(desk, model)
        model.bind(ui.binding(pmSessionId: "s-pm"), repository: ui.repository, viewing: "s-pm")
        await waitForScreen("계획") { !model.plans.isEmpty }
        XCTAssertEqual(model.board?.stripLabel, "승인할 계획 · 작업 2개")
        XCTAssertEqual(model.plans.map(\.batchId), ["b-1"])
        XCTAssertEqual(model.plans.first?.items.last?.note, "결과를 승인하면 완료 · 모집 문구 뒤에 시작")
        let screen = HostedScreen(
            WorkTaskList(ui: ui, board: try XCTUnwrap(model.board), currentSessionId: "s-pm", resumeBlockedReason: nil, close: {}), width: 320
        )
        defer { screen.close() }
        XCTAssertFalse(screen.identifiers().contains("work-plan-goal-copy"))
        XCTAssertTrue(screen.press("work-plan-copy"))
        XCTAssertTrue(screen.identifiers().contains("work-plan-goal-copy"))
        XCTAssertFalse(screen.identifiers().contains { $0.contains("accept") })
    }

    func testARefusedPlanStillShowsItsTitles() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(list, plannedJSON())
        desk.server.reply(plans, status: 403, #"{"error":{"code":"project_forbidden","message":"denied"}}"#)
        let model = WorkTasksModel()
        let ui = ui(desk, model)
        model.bind(ui.binding(pmSessionId: "s-pm"), repository: ui.repository, viewing: "s-pm")
        await waitForScreen("계획 요청") { model.board != nil && desk.server.requests(plans).count == 1 }
        let screen = HostedScreen(
            WorkTaskList(ui: ui, board: try XCTUnwrap(model.board), currentSessionId: "s-pm", resumeBlockedReason: nil, close: {}), width: 320
        )
        defer { screen.close() }
        XCTAssertTrue(screen.identifiers().contains("work-plan-title-t-1"))
        XCTAssertNil(screen.element("work-plan-copy"))
    }

    func testARefusedPhoneIsToldItHasNoPermissionInsteadOfSeeingNoTasks() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let model = WorkTasksModel()
        let screen = screen("s-pm", desk, store, ui(desk, model))
        defer { screen.close() }
        await appeared("work-tasks-strip", on: screen)
        desk.server.reply(list, status: 403, #"{"error":{"code":"project_forbidden","message":"denied"}}"#)
        model.refresh()
        await appeared("work-tasks-refused", on: screen)
        XCTAssertNil(screen.element("work-tasks-strip"))
        XCTAssertNil(screen.element("work-tasks-retry"))
        XCTAssertNil(model.board)
    }

    func testAFailedFirstLoadCanBeRetried() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        desk.server.reply(list, status: 500, #"{"error":{"code":"internal","message":"오류"}}"#)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = screen("s-pm", desk, store, ui(desk, WorkTasksModel()))
        defer { screen.close() }
        await appeared("work-tasks-retry", on: screen)
        desk.server.reply(list, tasksJSON())
        XCTAssertTrue(screen.press("work-tasks-retry"))
        await appeared("work-tasks-strip", on: screen)
        XCTAssertNil(screen.element("work-tasks-failed"))
    }

    func testAFirstLoadThatLosesTheConnectionSaysWhyAndCanBeRetried() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        desk.server.reply(list, status: 0, "")
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = screen("s-pm", desk, store, ui(desk, WorkTasksModel()))
        defer { screen.close() }
        await appeared("work-tasks-retry", on: screen)
        XCTAssertTrue(screen.texts().joined().contains("연결이 끊겼습니다. 다시 불러오세요."))
        XCTAssertNil(screen.element("work-tasks-strip"))
        desk.server.reply(list, tasksJSON())
        XCTAssertTrue(screen.press("work-tasks-retry"))
        await appeared("work-tasks-strip", on: screen)
        XCTAssertNil(screen.element("work-tasks-failed"))
    }

    func testARereadThatFailsKeepsTheListAndOffersToLoadAgain() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let model = WorkTasksModel()
        let screen = screen("s-pm", desk, store, ui(desk, model))
        defer { screen.close() }
        await appeared("work-tasks-strip", on: screen)
        desk.server.reply(list, status: 0, "")
        model.refresh()
        await appeared("work-tasks-retry", on: screen)
        XCTAssertNotNil(screen.element("work-tasks-strip"))
        desk.server.reply(list, tasksJSON())
        XCTAssertTrue(screen.press("work-tasks-retry"))
        await waitForScreen("work-tasks-failed") {
            screen.settle()
            return screen.element("work-tasks-failed") == nil
        }
    }

    func testAFailedRereadOfAnEmptyListIsNotShownAsNothing() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        desk.server.reply(list, #"{"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"0000000000000001","pm":{"answerCount":0},"tasks":[]}"#)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let model = WorkTasksModel()
        let screen = screen("s-pm", desk, store, ui(desk, model))
        defer { screen.close() }
        await waitForScreen("empty-board") {
            screen.settle()
            return model.board != nil
        }
        XCTAssertNil(screen.element("work-tasks-strip"))
        desk.server.reply(list, status: 0, "")
        model.refresh()
        await appeared("work-tasks-retry", on: screen)
    }

    func testGeneratedPagesCannotRunScriptsOrNavigate() async throws {
        let view = LockedPage.makeView()
        XCTAssertFalse(view.configuration.defaultWebpagePreferences.allowsContentJavaScript)
        XCTAssertFalse(view.configuration.websiteDataStore.isPersistent)
        var failures = 0
        let loader = LockedPageLoader { failures += 1 }
        let page = "<title>안내</title><script>document.title='바뀜'</script><img src=x onerror=\"document.title='바뀜'\">"
        await loader.load(WorkDocument(format: .html, content: page), in: view)
        await waitForScreen("잠긴 화면") { loader.isFinished }
        XCTAssertEqual(view.title, "안내")
        XCTAssertEqual(failures, 0)
        XCTAssertFalse(loader.allows(URL(string: "https://example.com")))
        XCTAssertFalse(loader.allows(URL(string: "about:blank")))
        XCTAssertFalse(LockedPageLoader {}.allows(URL(string: "file:///etc/hosts")))
        XCTAssertTrue(LockedPage.html(WorkDocument(format: .svg, content: "<svg></svg>")).contains("default-src 'none'"))
    }

    func testTheListOpensATaskAndResumesAPausedOneOnce() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        desk.server.reply(resume, "{}")
        let model = WorkTasksModel()
        var opened: [String] = []
        var closed = 0
        let ui = ui(desk, model, openTask: { opened.append("\($0.id) \($1)") })
        model.bind(ui.binding(pmSessionId: "s-pm"), repository: ui.repository, viewing: "s-pm")
        await waitForScreen("목록") { model.board != nil }
        func listScreen(blocked: String?) throws -> HostedScreen {
            HostedScreen(
                WorkTaskList(
                    ui: ui, board: try XCTUnwrap(model.board), currentSessionId: "s-pm", resumeBlockedReason: blocked, close: { closed += 1 }
                ),
                width: 320
            )
        }
        let readonly = try listScreen(blocked: "보기 전용으로 연결된 기기에서는 이어서 할 수 없습니다.")
        XCTAssertNotNil(readonly.element("work-task-resume-t-dev"))
        XCTAssertNotNil(readonly.element("work-task-resume-t-dev-reason"))
        XCTAssertFalse(readonly.press("work-task-resume-t-dev"))
        XCTAssertTrue(desk.server.requests(resume).isEmpty)
        readonly.close()

        let screen = try listScreen(blocked: nil)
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

    func testTheReasonForNotResumingMatchesItsCause() {
        func reason(_ scope: MobileScope?, stopped: Bool = false, mode: HostMode? = nil) -> String? {
            WorkTaskList.resumeBlockedReason(sessionScope: scope, estopActive: stopped, hostMode: mode)
        }
        XCTAssertNil(reason(.standard))
        XCTAssertEqual(reason(.readonly), "보기 전용으로 연결된 기기에서는 이어서 할 수 없습니다.")
        XCTAssertEqual(reason(.standard, stopped: true), "전체 정지 중에는 이어서 할 수 없습니다.")
        XCTAssertEqual(reason(.standard, mode: .quarantine), "호스트 점검 중에는 이어서 할 수 없습니다.")
        XCTAssertEqual(reason(.standard, mode: .adopting), "호스트 점검 중에는 이어서 할 수 없습니다.")
    }

    func testResumingATaskThatAlreadyEndedSaysSoAndReadsTheListAgain() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        desk.server.reply(resume, status: 409, #"{"error":{"code":"task_already_done","message":"The work task is already complete"}}"#)
        let model = WorkTasksModel()
        let ui = ui(desk, model)
        model.bind(ui.binding(pmSessionId: "s-pm"), repository: ui.repository, viewing: "s-pm")
        await waitForScreen("목록") { model.board != nil }
        let loads = desk.server.requests(list).count
        desk.server.reply(list, tasksJSON(paused: false))
        model.resume(try XCTUnwrap(model.board?.tasks.first { $0.id == "t-dev" }))
        await waitForScreen("이미 끝난 작업") { model.errorMessage == "이미 끝난 작업이에요." }
        XCTAssertEqual(model.board?.tasks[2].canResume, false)
        XCTAssertNil(model.resumingTaskId)
        XCTAssertEqual(desk.server.requests(list).count, loads + 1)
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
        model.bind(model.binding, repository: ui(desk, model).repository, viewing: "s-pm")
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

    private func openApp(
        capability: String, alertCenter: (any LocalAlertCenter)? = nil
    ) async throws -> (desk: ScreenActionDesk, stores: AppStores, router: AppRouter, screen: HostedScreen) {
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
        let stores = AppStores(receivesSystemNotifications: false, alertCenter: alertCenter)
        let router = AppRouter()
        return (desk, stores, router, HostedScreen(RootView(router: router, stores: stores), height: 844))
    }

    func testTheAppShowsTasksOnlyWhenTheServerSupportsThem() async throws {
        for capability in ["disabled", "available"] {
            let (desk, stores, router, screen) = try await openApp(capability: capability)
            await waitForScreen("PM 대화") { stores.projectSession.state.session?.id == "s-pm" }
            XCTAssertEqual(
                stores.projects.state.projects.first?.sessions.map(\.id),
                capability == "available" ? ["s-pm"] : ["s-copy", "s-poster", "s-pm"]
            )
            if capability == "available" {
                await appeared("work-tasks-strip", on: screen)
                router.openWorkTask(.workTask(projectId: "p", sessionId: "s-copy", projectName: "독서 모임", title: "모집 문구"))
                await waitForScreen("작업 대화를 마지막 대화로 저장") {
                    screen.settle()
                    return LastChatStore().chat(on: desk.profile.id) == LastChat(projectId: "p", sessionId: "s-copy")
                }
            } else {
                screen.settle()
                XCTAssertNil(screen.element("work-tasks-strip"))
                XCTAssertTrue(desk.server.requests(list).isEmpty)
            }
            screen.close()
        }
    }

    private func mapped(_ sessions: [String], capability: String = "available") throws -> ProjectSummary {
        let json = #"""
        {"projects":[{"id":"p","name":"독서 모임","path":"/p"}],"sessions":[\#(sessions.joined(separator: ","))],
         "capabilities":{"schema":1,"items":{"sessions.pm_work_tasks":{"state":"\#(capability)"}}}}
        """#
        let snapshot = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(json.utf8))
        return try XCTUnwrap(DtoMapper.mapRegisteredProjects(snapshot).first)
    }

    func testATaskConversationLeavesTheListButSearchStillFindsIt() throws {
        let project = try mapped([sessionJSON("s-pm", "봄 모집 준비"), sessionJSON("s-copy", "모집 문구")])
        XCTAssertEqual(project.sessions.map(\.id), ["s-pm"])
        XCTAssertEqual(project.taskSessions?.map(\.id), ["s-copy"])
        XCTAssertEqual(Set(ProjectDirectory([project]).activeSessions.keys), ["s-pm", "s-copy"])
    }

    func testATaskConversationStaysListedWhenTheServerHasNoTaskList() throws {
        let project = try mapped([sessionJSON("s-pm", "봄 모집 준비"), sessionJSON("s-copy", "모집 문구")], capability: "disabled")
        XCTAssertEqual(Set(project.sessions.map(\.id)), ["s-pm", "s-copy"])
        XCTAssertNil(project.taskSessions)
    }

    func testATaskConversationWithoutAReachablePmConversationStaysListed() throws {
        let pm = sessionJSON("s-pm", "봄 모집 준비")
        let task = sessionJSON("s-copy", "모집 문구")
        let orphan = task.replacingOccurrences(of: #","parentSessionId":"s-pm""#, with: "")
        XCTAssertNotEqual(orphan, task)
        let cases: [([String], Set<String>)] = [
            ([pm, orphan], ["s-pm", "s-copy"]),
            ([task], ["s-copy"]),
            ([pm.replacingOccurrences(of: #""status":"idle""#, with: #""status":"archived""#), task], ["s-copy"]),
            ([pm.replacingOccurrences(of: #""role":"pm""#, with: #""role":"pm","archivedAt":"2026-12-23T00:00:00Z""#), task], ["s-copy"]),
            ([pm.replacingOccurrences(of: #""role":"pm""#, with: #""role":"agent""#), task], ["s-pm", "s-copy"])
        ]
        for (sessions, expected) in cases {
            XCTAssertEqual(Set(try mapped(sessions).sessions.map(\.id)), expected, sessions.joined())
        }
    }

    func testTheLastTaskConversationOpensAgain() async throws {
        LastChatStore().remember(LastChat(projectId: "p", sessionId: "s-copy"), on: "https://desk.tail.ts.net")
        let (_, stores, router, screen) = try await openApp(capability: "available")
        defer { screen.close() }
        await waitForScreen("마지막 작업 대화") { stores.projectSession.state.session?.id == "s-copy" }
        await appeared("assigned-work-task", on: screen)
        guard case .session(_, let opened, _, _) = router.chat else { return XCTFail("대화가 열리지 않았습니다") }
        XCTAssertEqual(opened, "s-copy")
    }

    func testALinkToATaskConversationOpensIt() async throws {
        let (_, stores, router, screen) = try await openApp(capability: "available")
        defer { screen.close() }
        await waitForScreen("PM 대화") { stores.projectSession.state.session?.id == "s-pm" }
        XCTAssertEqual(stores.projects.state.projects.first?.sessions.map(\.id), ["s-pm"])
        router.receive(AppLink(target: .session(id: "s-copy", projectName: "")))
        router.openPendingAppLink(connection: stores.connection.state, bots: [], projects: stores.projects.state.projects)
        XCTAssertEqual(
            router.homePath,
            [.projectSession(projectId: "p", sessionId: "s-copy", projectName: "독서 모임", initialTitle: "모집 문구")]
        )
        await appeared("assigned-work-task", on: screen)
    }

    func testAHiddenTaskConversationOpensFromItsNotifications() async throws {
        let (desk, stores, router, screen) = try await openApp(capability: "available")
        defer { screen.close() }
        await waitForScreen("PM 대화") { stores.projectSession.state.session?.id == "s-pm" }
        XCTAssertEqual(stores.projects.state.projects.first?.sessions.map(\.id), ["s-pm"])
        let tap = try XCTUnwrap(NotificationTap.parse(
            identifier: AppLink.workRequestIdentifier("wreq-1"), userInfo: ["sessionId": "s-copy", "projectId": "p"]
        ))
        router.handleNotificationTap(tap)
        router.openPendingAppLink(connection: stores.connection.state, bots: [], projects: stores.projects.state.projects)
        XCTAssertEqual(
            router.homePath, [.workTask(projectId: "p", sessionId: "s-copy", projectName: "독서 모임", title: "나눈 작업")]
        )
        await waitForScreen("알림에서 연 작업 대화") { stores.projectSession.state.session?.id == "s-copy" }
        await appeared("assigned-work-task", on: screen)

        router.pop()
        let row = NotificationItem(
            id: "wreq-2", title: "시안을 골라 주세요", kind: .needsYou, isError: false, createdAt: nil,
            isApproval: false, needsYou: true, sessionId: "s-poster", projectId: "p"
        )
        router.openNotification(row, bots: [], projects: stores.projects.state.projects)
        XCTAssertEqual(
            router.homePath,
            [.workTask(projectId: "p", sessionId: "s-poster", projectName: "독서 모임", title: "시안을 골라 주세요")]
        )
        await waitForScreen("알림 목록에서 연 작업 대화") { stores.projectSession.state.session?.id == "s-poster" }
        await appeared("assigned-work-task", on: screen)
        XCTAssertFalse(desk.server.requests("GET /api/sessions/s-poster").isEmpty)
    }

    func testAHiddenTaskConversationOpensFromItsPmConversation() async throws {
        let (_, stores, router, screen) = try await openApp(capability: "available")
        defer { screen.close() }
        await appeared("work-tasks-strip", on: screen)
        XCTAssertEqual(stores.projects.state.projects.first?.sessions.map(\.id), ["s-pm"])
        await waitForScreen("작업 목록") { stores.workTasks.board != nil }
        let ui = try XCTUnwrap(RootView(router: router, stores: stores).workTasks(projectId: "p", projectName: "독서 모임"))
        let list = HostedScreen(
            WorkTaskList(
                ui: ui, board: try XCTUnwrap(stores.workTasks.board), currentSessionId: "s-pm", resumeBlockedReason: nil, close: {}
            ),
            width: 320
        )
        defer { list.close() }
        XCTAssertTrue(list.press("work-task-t-copy"))
        XCTAssertEqual(
            router.homePath, [.workTask(projectId: "p", sessionId: "s-copy", projectName: "독서 모임", title: "모집 문구")]
        )
        await waitForScreen("목록에서 연 작업 대화") { stores.projectSession.state.session?.id == "s-copy" }
        await appeared("assigned-work-task", on: screen)
        XCTAssertTrue(list.press("work-task-t-poster"))
        XCTAssertEqual(
            router.homePath, [.workTask(projectId: "p", sessionId: "s-poster", projectName: "독서 모임", title: "포스터 시안")]
        )
        await waitForScreen("다른 작업 대화") {
            screen.settle()
            return stores.projectSession.state.session?.id == "s-poster"
        }
    }

    func testAHiddenTaskConversationOpensForAnyProvider() throws {
        for provider in ["claude", "codex", "agy", "local-llm"] {
            let sessions = [sessionJSON("s-pm", "봄 모집 준비"), sessionJSON("s-copy", "모집 문구")].map {
                $0.replacingOccurrences(of: #""status":"idle""#, with: #""status":"idle","provider":"\#(provider)""#)
            }
            XCTAssertTrue(sessions.allSatisfy { $0.contains(provider) }, provider)
            let project = try mapped(sessions)
            XCTAssertEqual(project.sessions.map(\.id), ["s-pm"], provider)
            XCTAssertEqual(project.taskSessions?.map(\.id), ["s-copy"], provider)
            let router = AppRouter()
            let row = NotificationItem(
                id: "n-1", title: "소식", kind: .needsYou, isError: false, createdAt: nil,
                isApproval: false, needsYou: true, sessionId: "s-copy", projectId: "p"
            )
            router.openNotification(row, bots: [], projects: [project])
            XCTAssertEqual(
                router.homePath,
                [.projectSession(projectId: "p", sessionId: "s-copy", projectName: "독서 모임", initialTitle: "모집 문구")],
                provider
            )
        }
    }

    func testTheTaskStripLeavesWithAConversationThePhoneMayNoLongerSee() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = screen("s-pm", desk, store, ui(desk, WorkTasksModel()))
        defer { screen.close() }
        await appeared("work-tasks-strip", on: screen)
        desk.server.reply("GET /api/sessions/s-pm", status: 403, #"{"error":{"code":"project_forbidden","message":"denied"}}"#)
        store.send(.forceRefresh)
        await appeared("conversation-unavailable", on: screen)
        XCTAssertNil(screen.element("work-tasks-strip"))
    }

    private let archiveRoute = "POST /api/sessions/s-pm/archive"
    private let archivedReply = #"""
    {"session":{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"idle","archivedAt":"2026-12-23T00:00:00Z"},
     "worktree":{"status":"none","message":null},"seq":3}
    """#

    func testArchivingAsksAboutOpenTasksFirstAndAsksAgainWhenOneDoesNotStop() async throws {
        let (desk, stores, _, app) = try await openApp(capability: "available")
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first?.sessions.isEmpty == false && stores.connection.state.canEditWorkspace }
        let session = try XCTUnwrap(stores.projects.state.projects.first?.sessions.first)
        let archiving = SessionArchiving()
        var notes: [String?] = []
        func archive(_ choice: OpenTasksChoice?) {
            archiving.archive(session, choice: choice, readsWorkTasks: true, connection: stores.connection) { _, note in notes.append(note) }
        }

        desk.server.reply(list, tasksJSON())
        archive(nil)
        await waitForScreen("남은 작업") { archiving.prompt != nil && !archiving.action.busy }
        let asked = try XCTUnwrap(archiving.prompt)
        XCTAssertEqual(asked.title, "끝나지 않은 작업이 4개 있어요")
        XCTAssertEqual(asked.tasks.map(\.id), ["t-copy", "t-poster", "t-dev", "t-post"])
        XCTAssertEqual(asked.note(after: .stop), "작업 4개를 모두 멈췄어요. 바뀐 파일은 남아 있어요.")
        XCTAssertEqual(asked.note(after: .keep), "작업 4개는 계속하고 있어요. 확인할 일이 생기면 확인 화면에 나와요.")

        let choice = HostedScreen(
            ArchiveTasksSheet(prompt: asked, busy: false, failure: nil, choose: archive, reread: {}, close: { archiving.prompt = nil }), width: 320
        )
        defer { choice.close() }
        XCTAssertNotNil(choice.element("archive-task-t-copy"))
        XCTAssertTrue(choice.press("archive-tasks-cancel"))
        await waitForScreen("취소") { archiving.prompt == nil }
        XCTAssertTrue(desk.server.requests(archiveRoute).isEmpty)

        archive(nil)
        await waitForScreen("다시 묻기") { archiving.prompt != nil && !archiving.action.busy }
        desk.server.reply(archiveRoute, status: 409, #"{"error":{"code":"work_tasks_not_stopped","message":"left"},"openCount":1}"#)
        desk.server.reply(list, #"""
        {"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"0000000000000002","pm":{"answerCount":1},"tasks":[
        {"id":"t-copy","ref":"copy","title":"모집 문구","sessionId":"s-copy","status":"paused","reason":"user"},
        {"id":"t-poster","ref":"poster","title":"포스터 시안","sessionId":null,"status":"needs_review","reason":"start_unknown"}]}
        """#)
        XCTAssertTrue(choice.press("archive-tasks-stop"))
        await waitForScreen("멈추지 못한 작업") { archiving.prompt?.stopFailed == true && !archiving.action.busy }
        let left = try XCTUnwrap(archiving.prompt)
        XCTAssertEqual(left.title, "작업 1개를 멈추지 못했어요")
        XCTAssertEqual(left.tasks.map(\.id), ["t-poster"])
        XCTAssertEqual(left.detail, "시작됐는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요.")
        XCTAssertEqual(desk.server.requests(archiveRoute).count, 1)
        XCTAssertTrue(notes.isEmpty)

        desk.server.reply(archiveRoute, archivedReply)
        let leave = HostedScreen(ArchiveTasksSheet(prompt: left, busy: false, failure: nil, choose: archive, reread: {}, close: {}), width: 320)
        defer { leave.close() }
        XCTAssertNil(leave.element("archive-tasks-stop"))
        XCTAssertTrue(leave.press("archive-tasks-keep"))
        await waitForScreen("보관") { !notes.isEmpty }
        XCTAssertEqual(notes, ["확인하지 못한 작업 1개는 그대로 뒀어요."])
        XCTAssertNil(archiving.prompt)
        XCTAssertEqual(desk.server.requests(archiveRoute).map(\.body), [#"{"workTasks":"stop"}"#, "{}"])
    }

    func testArchivingGoesStraightThroughWhenThereIsNothingToAsk() async throws {
        let (desk, stores, _, app) = try await openApp(capability: "available")
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first?.sessions.isEmpty == false && stores.connection.state.canEditWorkspace }
        let session = try XCTUnwrap(stores.projects.state.projects.first?.sessions.first)
        desk.server.reply(archiveRoute, archivedReply)
        let finished = #"""
        {"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"0000000000000003","pm":{"answerCount":1},"tasks":[
        {"id":"t-old","ref":"old","title":"자료 조사","sessionId":null,"status":"done","reason":null},
        {"id":"t-gone","ref":"gone","title":"취소한 일","sessionId":null,"status":"failed","reason":"withdrawn"},
        {"id":"t-later","ref":"later","title":"계획만 있는 일","sessionId":null,"status":"not_started","reason":"plan_not_approved"}]}
        """#
        let notPm = #"{"error":{"code":"work_tasks_not_found","message":"no"}}"#
        for (readsWorkTasks, status, reply) in [(true, 200, finished), (true, 404, notPm), (false, 200, tasksJSON())] {
            desk.server.reply(list, status: status, reply)
            let reads = desk.server.requests(list).count
            let archiving = SessionArchiving()
            var notes: [String?] = []
            archiving.archive(session, choice: nil, readsWorkTasks: readsWorkTasks, connection: stores.connection) { _, note in notes.append(note) }
            await waitForScreen("바로 보관") { !notes.isEmpty }
            XCTAssertEqual(notes, [nil])
            XCTAssertNil(archiving.prompt)
            XCTAssertEqual(desk.server.requests(list).count - reads, readsWorkTasks ? 1 : 0)
        }
        XCTAssertEqual(desk.server.requests(archiveRoute).map(\.body), ["{}", "{}", "{}"])
    }

    func testAnUnreadTaskListIsSaidAndStillLetsTheOwnerChoose() async throws {
        let (desk, stores, _, app) = try await openApp(capability: "available")
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first?.sessions.isEmpty == false && stores.connection.state.canEditWorkspace }
        let session = try XCTUnwrap(stores.projects.state.projects.first?.sessions.first)
        let archiving = SessionArchiving()
        var notes: [String?] = []
        func archive(_ choice: OpenTasksChoice?) {
            archiving.archive(session, choice: choice, readsWorkTasks: true, connection: stores.connection) { _, note in notes.append(note) }
        }
        desk.server.reply(list, status: 500, #"{"error":{"code":"internal","message":"boom"}}"#)
        desk.server.reply(archiveRoute, archivedReply)
        archive(nil)
        await waitForScreen("읽지 못함") { archiving.prompt != nil && !archiving.action.busy }
        let asked = try XCTUnwrap(archiving.prompt)
        XCTAssertEqual(asked.title, "작업 목록을 읽지 못했어요")
        XCTAssertEqual(asked.detail, "끝나지 않은 작업이 있는지 알 수 없어요. 작업을 어떻게 할지 골라 주세요.")
        XCTAssertEqual(asked.note(after: .stop), "끝나지 않은 작업이 있었다면 멈췄어요. 바뀐 파일은 남아 있어요.")
        XCTAssertTrue(desk.server.requests(archiveRoute).isEmpty)
        let choice = HostedScreen(ArchiveTasksSheet(prompt: asked, busy: false, failure: nil, choose: archive, reread: {}, close: {}), width: 320)
        defer { choice.close() }
        XCTAssertNotNil(choice.element("archive-tasks-stop"))
        XCTAssertTrue(choice.press("archive-tasks-keep"))
        await waitForScreen("보관") { !notes.isEmpty }
        XCTAssertEqual(notes, ["끝나지 않은 작업이 있었다면 계속해요. 확인할 일이 생기면 확인 화면에 나와요."])
        XCTAssertEqual(desk.server.requests(archiveRoute).map(\.body), ["{}"])
    }

    func testAnArchiveSheetThatLostTheConnectionSaysWhyAndCanReadTheListAgain() async throws {
        let (desk, stores, _, app) = try await openApp(capability: "available")
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first?.sessions.isEmpty == false && stores.connection.state.canEditWorkspace }
        let session = try XCTUnwrap(stores.projects.state.projects.first?.sessions.first)
        let archiving = SessionArchiving()
        var notes: [String?] = []
        func archive(_ choice: OpenTasksChoice?) {
            archiving.archive(session, choice: choice, readsWorkTasks: true, connection: stores.connection) { _, note in notes.append(note) }
        }
        func reread() {
            archiving.reread(session, connection: stores.connection)
        }
        desk.server.reply(list, status: 0, "")
        archive(nil)
        await waitForScreen("읽지 못함") { archiving.prompt != nil && !archiving.action.busy }
        let asked = try XCTUnwrap(archiving.prompt)
        XCTAssertEqual(asked.title, "작업 목록을 읽지 못했어요")
        XCTAssertEqual(asked.failure, .failed("연결이 끊겼습니다. 다시 불러오세요."))
        let sheet = HostedScreen(
            ArchiveTasksSheet(prompt: asked, busy: false, failure: nil, choose: archive, reread: reread, close: {}), width: 320
        )
        defer { sheet.close() }
        XCTAssertNotNil(sheet.element("work-tasks-failed"))
        XCTAssertNotNil(sheet.element("archive-tasks-keep"))
        XCTAssertTrue(sheet.texts().joined().contains("연결이 끊겼습니다. 다시 불러오세요."))

        desk.server.reply(list, tasksJSON())
        XCTAssertTrue(sheet.press("work-tasks-retry"))
        await waitForScreen("다시 읽음") { archiving.prompt?.tasks.isEmpty == false && !archiving.rereading }
        XCTAssertEqual(archiving.prompt?.title, "끝나지 않은 작업이 4개 있어요")
        XCTAssertNil(archiving.prompt?.failure)
        XCTAssertTrue(desk.server.requests(archiveRoute).isEmpty)
        XCTAssertTrue(notes.isEmpty)
    }

    func testARefusedArchiveSheetGivesTheReasonWithoutAReload() async throws {
        let (desk, stores, _, app) = try await openApp(capability: "available")
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first?.sessions.isEmpty == false && stores.connection.state.canEditWorkspace }
        let session = try XCTUnwrap(stores.projects.state.projects.first?.sessions.first)
        let archiving = SessionArchiving()
        desk.server.reply(list, status: 403, #"{"error":{"code":"project_forbidden","message":"denied"}}"#)
        archiving.archive(session, choice: nil, readsWorkTasks: true, connection: stores.connection) { _, _ in XCTFail("보관되면 안 됩니다") }
        await waitForScreen("권한 거절") { archiving.prompt != nil && !archiving.action.busy }
        let asked = try XCTUnwrap(archiving.prompt)
        XCTAssertEqual(asked.title, "작업 목록을 읽지 못했어요")
        XCTAssertEqual(asked.failure, .refused)
        let sheet = HostedScreen(
            ArchiveTasksSheet(prompt: asked, busy: false, failure: nil, choose: { _ in }, reread: {}, close: {}), width: 320
        )
        defer { sheet.close() }
        XCTAssertNotNil(sheet.element("work-tasks-refused"))
        XCTAssertNil(sheet.element("work-tasks-retry"))
        XCTAssertNotNil(sheet.element("archive-tasks-keep"))
        XCTAssertTrue(desk.server.requests(archiveRoute).isEmpty)
    }

    func testReadingTheListAgainAndFindingNothingAsksToConfirmAgain() async throws {
        let (desk, stores, _, app) = try await openApp(capability: "available")
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first?.sessions.isEmpty == false && stores.connection.state.canEditWorkspace }
        let session = try XCTUnwrap(stores.projects.state.projects.first?.sessions.first)
        let archiving = SessionArchiving()
        var notes: [String?] = []
        func archive() {
            archiving.archive(session, choice: nil, readsWorkTasks: true, connection: stores.connection) { _, note in notes.append(note) }
        }
        desk.server.reply(list, status: 500, #"{"error":{"code":"internal","message":"boom"}}"#)
        desk.server.reply(archiveRoute, archivedReply)
        archive()
        await waitForScreen("읽지 못함") { archiving.prompt != nil && !archiving.action.busy }
        desk.server.reply(list, #"{"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"0000000000000002","pm":{"answerCount":0},"tasks":[]}"#)
        archiving.reread(session, connection: stores.connection)
        await waitForScreen("다시 읽음") { archiving.prompt == nil && !archiving.rereading }
        XCTAssertFalse(archiving.confirming)
        archiving.promptDismissed()
        XCTAssertTrue(archiving.confirming)
        XCTAssertTrue(desk.server.requests(archiveRoute).isEmpty)
        XCTAssertTrue(notes.isEmpty)

        archive()
        await waitForScreen("보관") { !notes.isEmpty }
        XCTAssertEqual(notes, [nil])
        XCTAssertEqual(desk.server.requests(archiveRoute).map(\.body), ["{}"])
    }

    func testCancellingWhileReadingAgainDropsTheLateAnswer() async throws {
        let (desk, stores, _, app) = try await openApp(capability: "available")
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first?.sessions.isEmpty == false && stores.connection.state.canEditWorkspace }
        let session = try XCTUnwrap(stores.projects.state.projects.first?.sessions.first)
        let archiving = SessionArchiving()
        desk.server.reply(list, status: 500, #"{"error":{"code":"internal","message":"boom"}}"#)
        archiving.archive(session, choice: nil, readsWorkTasks: true, connection: stores.connection) { _, _ in XCTFail("보관되면 안 됩니다") }
        await waitForScreen("읽지 못함") { archiving.prompt != nil && !archiving.action.busy }
        desk.server.reply(list, tasksJSON())
        let held = "desk.tail.ts.net \(list)"
        desk.server.hold(held)
        archiving.reread(session, connection: stores.connection)
        await waitForScreen("다시 읽는 중") { desk.server.waiting(held) == 1 }
        XCTAssertTrue(archiving.rereading)
        XCTAssertFalse(archiving.action.busy)

        let asked = try XCTUnwrap(archiving.prompt)
        let sheet = HostedScreen(
            ArchiveTasksSheet(
                prompt: asked, busy: archiving.action.busy, rereading: archiving.rereading, failure: nil,
                choose: { _ in }, reread: {}, close: { archiving.prompt = nil }
            ), width: 320
        )
        defer { sheet.close() }
        XCTAssertTrue(sheet.press("archive-tasks-cancel"))
        await waitForScreen("취소") { archiving.prompt == nil }
        desk.server.release(held)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertNil(archiving.prompt)
        archiving.promptDismissed()
        XCTAssertFalse(archiving.confirming)
        XCTAssertTrue(desk.server.requests(archiveRoute).isEmpty)
    }

    func testTasksThatCannotBeReadAfterAFailedStopAreNotShownAsNone() async throws {
        let (desk, stores, _, app) = try await openApp(capability: "available")
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first?.sessions.isEmpty == false && stores.connection.state.canEditWorkspace }
        let session = try XCTUnwrap(stores.projects.state.projects.first?.sessions.first)
        let archiving = SessionArchiving()
        func archive(_ choice: OpenTasksChoice?) {
            archiving.archive(session, choice: choice, readsWorkTasks: true, connection: stores.connection) { _, _ in XCTFail("보관되면 안 됩니다") }
        }
        desk.server.reply(list, tasksJSON())
        archive(nil)
        await waitForScreen("남은 작업") { archiving.prompt != nil && !archiving.action.busy }
        desk.server.reply(archiveRoute, status: 409, #"{"error":{"code":"work_tasks_not_stopped","message":"left"},"openCount":1}"#)
        desk.server.reply(list, status: 0, "")
        archive(.stop)
        await waitForScreen("멈추지 못한 작업") { archiving.prompt?.stopFailed == true && !archiving.action.busy }
        XCTAssertEqual(archiving.prompt?.title, "작업 1개를 멈추지 못했어요")
        XCTAssertEqual(archiving.prompt?.failure, .failed("연결이 끊겼습니다. 다시 불러오세요."))

        desk.server.reply(list, tasksJSON())
        archiving.reread(session, connection: stores.connection)
        await waitForScreen("다시 읽음") { archiving.prompt?.failure == nil && !archiving.rereading }
        XCTAssertEqual(archiving.prompt?.stopFailed, true)
        XCTAssertEqual(archiving.prompt?.tasks.map(\.id), ["t-copy", "t-poster", "t-post"])
        XCTAssertEqual(desk.server.requests(archiveRoute).count, 1)
    }

    func testARequestOfAnArchivedConversationIsConfirmedInItsOwnSession() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/af/state", #"{"projects":[{"id":"p","path":"/Users/me/reading"}]}"#)
        desk.server.reply("GET /api/bots/approvals", #"{"approvals":[]}"#)
        desk.server.reply("GET /api/inbox", #"""
        [{"id":"wreq-1","kind":"approval","status":"open","notify":"needs_you","title":"책방 메일로 보낼까요?","projectId":"p","sessionId":"s-poster","createdAt":"2026-12-23T00:00:00.123456Z"},
         {"id":"wreq-2","kind":"question","status":"open","notify":"needs_you","title":"시안을 골라 주세요","projectId":"p","sessionId":"s-copy"},
         {"id":"n-1","kind":"approval","status":"open","title":"다른 승인","projectId":"p","sessionId":"s-x"}]
        """#)
        let surface = LiveSurfaceRepository(apiClient: desk.api, profileStore: desk.profiles, approvals: desk.repository)
        let cards = try await surface.fetchBoard().cards
        XCTAssertEqual(cards.map(\.id), ["work:wreq-1", "work:wreq-2", "approval:n-1"])
        XCTAssertEqual(cards[0].origin, .workTask(projectId: "p", sessionId: "s-poster"))
        XCTAssertEqual(cards[0].projectName, "reading")
        let approvals = try await desk.repository.fetchPendingApprovals()
        XCTAssertEqual(approvals.map(\.id), ["n-1"])

        let router = AppRouter()
        for item in try await surface.fetchNotifications().prefix(2) {
            router.openNotification(item, bots: [], projects: [])
        }
        XCTAssertEqual(router.homePath, [
            .workTask(projectId: "p", sessionId: "s-poster", projectName: "", title: "책방 메일로 보낼까요?"),
            .workTask(projectId: "p", sessionId: "s-copy", projectName: "", title: "시안을 골라 주세요")
        ])
    }

    func testEachWorkRequestAlertsOnceWithoutItsContentsAndLeavesWhenAnswered() async throws {
        func request(_ id: String, approval: Bool) -> NotificationItem {
            NotificationItem(
                id: id, title: "reader@example.com에게 보낼까요?", kind: .needsYou, isError: false, createdAt: nil,
                isApproval: approval, needsYou: true, sessionId: "s-\(id)", projectId: "p"
            )
        }
        let suite = "work-request-alerts-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let noon = try XCTUnwrap(Calendar.current.date(bySettingHour: 12, minute: 0, second: 0, of: Date()))
        let night = try XCTUnwrap(Calendar.current.date(bySettingHour: 23, minute: 0, second: 0, of: Date()))
        let center = RecordingAlertCenter(delivered: ["approval-other", AppLink.workRequestIdentifier("wreq-old")])
        let alerts = WorkRequestAlertService(center: center, suiteName: suite)

        await alerts.observe([request("wreq-0", approval: true)], now: noon)
        var delivered = await center.delivered
        XCTAssertEqual(delivered, ["approval-other"])

        let open = [
            request("wreq-0", approval: true), request("wreq-1", approval: true),
            request("wreq-2", approval: false), request("n-1", approval: true)
        ]
        await alerts.observe(open, now: night)
        await center.setAuthorized(false)
        await alerts.observe(open, now: noon)
        delivered = await center.delivered
        XCTAssertEqual(delivered, ["approval-other"])
        await center.setAuthorized(true)
        await alerts.observe(open, now: noon)
        await alerts.observe(open, now: noon)
        let posted = await center.posted
        XCTAssertEqual(posted, [
            .init(identifier: "work-request-wreq-1", body: "나눈 작업: 승인 필요", userInfo: ["sessionId": "s-wreq-1", "projectId": "p"]),
            .init(identifier: "work-request-wreq-2", body: "나눈 작업: 답변 필요", userInfo: ["sessionId": "s-wreq-2", "projectId": "p"])
        ])

        await alerts.observe([request("wreq-2", approval: false)], now: noon)
        delivered = await center.delivered
        XCTAssertEqual(delivered, ["approval-other", "work-request-wreq-2"])

        let profile = try await ScreenActionDesk().profile
        let connection = ConnectionState(profiles: [profile], activeProfileId: profile.id)
        let router = AppRouter()
        let last = try XCTUnwrap(posted.last)
        let tap = try XCTUnwrap(NotificationTap.parse(identifier: last.identifier, userInfo: last.userInfo))
        for _ in 0..<2 {
            router.handleNotificationTap(tap)
            router.openPendingAppLink(connection: connection, bots: [], projects: [])
        }
        XCTAssertEqual(router.homePath, [.workTask(projectId: "p", sessionId: "s-wreq-2", projectName: "", title: "나눈 작업")])
        XCTAssertNil(NotificationTap.parse(identifier: "work-request-wreq-1", userInfo: [:]))
    }

    func testTheAppAlertsForANewWorkRequestItReadsFromTheServer() async throws {
        let key = DevicePreferences.quietEnabledKey
        let quiet = UserDefaults.standard.object(forKey: key)
        UserDefaults.standard.set(false, forKey: key)
        defer { UserDefaults.standard.set(quiet, forKey: key) }
        let center = RecordingAlertCenter()
        let (desk, stores, _, app) = try await openApp(capability: "available", alertCenter: center)
        defer { app.close() }
        desk.server.reply("GET /api/bots/approvals", #"{"approvals":[]}"#)
        desk.server.reply("GET /api/inbox", "[]")
        await waitForScreen("연결") { stores.connection.state.canEditWorkspace }
        stores.inbox.send(.load)
        await waitForScreen("빈 목록") { !desk.server.requests("GET /api/inbox").isEmpty && !stores.inbox.state.isLoading }

        desk.server.reply("GET /api/inbox", #"""
        [{"id":"wreq-1","kind":"question","status":"open","notify":"needs_you","title":"시안을 골라 주세요","projectId":"p","sessionId":"s-copy"}]
        """#)
        var bodies: [String] = []
        for _ in 0..<40 where bodies.isEmpty {
            stores.inbox.send(.load)
            await waitForScreen("다시 읽기") { !stores.inbox.state.isLoading }
            bodies = await center.posted.map(\.body)
        }
        XCTAssertEqual(bodies, ["나눈 작업: 답변 필요"])
        XCTAssertTrue(stores.inbox.state.approvals.isEmpty)
    }

    func testAnArchiveRefusedForAnotherReasonSaysWhyWithoutAskingAboutTasks() async throws {
        let (desk, stores, _, app) = try await openApp(capability: "available")
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first?.sessions.isEmpty == false && stores.connection.state.canEditWorkspace }
        let session = try XCTUnwrap(stores.projects.state.projects.first?.sessions.first)
        desk.server.reply(archiveRoute, status: 409, #"{"error":{"code":"task_already_done","message":"done"}}"#)
        let archiving = SessionArchiving()
        archiving.archive(session, choice: nil, readsWorkTasks: false, connection: stores.connection) { _, _ in XCTFail("보관되면 안 됩니다") }
        await waitForScreen("거절 이유") { archiving.action.failure == "이미 끝난 작업이에요." }
        XCTAssertNil(archiving.prompt)
    }

    func testAnArchivedConversationKeepsItsTasksWithinReach() async throws {
        let desk = try await ScreenActionDesk()
        replyWithSessions(desk)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = screen("s-pm", desk, store, ui(desk, WorkTasksModel()))
        defer { screen.close() }
        await appeared("project-composer-field", on: screen)
        desk.server.reply(
            "GET /api/sessions/s-pm",
            #"{"session":{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"archived","role":"pm","archivedAt":"2026-12-23T00:00:00Z"},"items":[]}"#
        )
        store.send(.forceRefresh)
        await appeared("project-composer-notice", on: screen)
        XCTAssertNil(screen.element("project-composer-field"))
        XCTAssertNotNil(screen.element("work-tasks-strip"))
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
