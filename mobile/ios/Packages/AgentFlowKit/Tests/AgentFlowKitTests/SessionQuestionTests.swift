#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
final class SessionQuestionTests: XCTestCase {
    private let respond = "POST /api/sessions/s1/respond"
    private let detail = "GET /api/sessions/s1"
    private var provider = "synthetic-future"

    private func detailJSON(status: String, answers: String = "", archivedAt: String? = nil) -> String {
        #"""
        {"session":{"id":"s1","projectId":"p1","title":"배포 대화","status":"running","role":"agent","provider":"\#(provider)","model":"future-1"\#(archivedAt.map { #","archivedAt":"\#($0)""# } ?? "")},
         "items":[
          {"sessionId":"s1","turnId":"t1","position":1,"item":{"id":"m1","kind":"assistant_message","text":"배포 전에 확인할게요."}},
          {"sessionId":"s1","turnId":"t1","position":2,"item":{"id":"q1","kind":"user_question","requestId":"req-1","status":"\#(status)",
            "questions":[{"id":"where","header":"위치","question":"어디에 배포할까요?","options":[{"id":"opt-prod","label":"운영"},{"id":"opt-stage","label":"시험"}],"multiSelect":false,"allowFreeText":true}]\#(answers)}}
         ]}
        """#
    }

    private func openSession(_ desk: ScreenActionDesk) async -> ProjectSessionStore {
        desk.server.reply(detail, detailJSON(status: "in_progress"))
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        store.send(.open(sessionId: "s1", projectName: "앱", cachedSession: nil))
        await waitForScreen("질문") { store.state.userQuestions.count == 1 }
        return store
    }

    private func screen(
        _ store: ProjectSessionStore,
        scope: MobileScope? = .standard,
        estopActive: Bool = false,
        colorScheme: ColorScheme = .light
    ) -> HostedScreen {
        HostedScreen(
            ProjectSessionView(
                sessionId: "s1",
                projectName: "앱",
                initialTitle: "배포 대화",
                store: store,
                sessionScope: scope,
                estopActive: estopActive,
                hostId: "desk"
            ),
            colorScheme: colorScheme
        )
    }

    func testAnswerPressedOnSessionScreenIsSentOnceAndReReadAsAnswered() async throws {
        let desk = try await ScreenActionDesk()
        let store = await openSession(desk)
        let screen = screen(store)
        defer { screen.close() }

        XCTAssertFalse(screen.press("session-question-send"))
        XCTAssertTrue(desk.server.requests(respond).isEmpty)
        XCTAssertEqual(store.state.session?.provider, "synthetic-future")
        XCTAssertEqual(store.state.session?.model, "future-1")

        desk.server.reply(respond, #"{"ok":true,"sessionId":"s1"}"#)
        XCTAssertTrue(screen.press("session-question-option-opt-stage"))
        XCTAssertTrue(screen.press("session-question-option-opt-prod"))
        desk.server.reply(detail, detailJSON(status: "completed", answers: #","answers":{"where":["opt-prod"]}"#))
        XCTAssertTrue(screen.press("session-question-send"))
        XCTAssertFalse(screen.press("session-question-send"))
        await waitForScreen("답한 상태") { store.state.userQuestions.first?.status == .answered }

        let sent = desk.server.requests(respond)
        XCTAssertEqual(sent.count, 1)
        XCTAssertEqual(
            try JSONSerialization.jsonObject(with: Data(XCTUnwrap(sent.first).body.utf8)) as? NSDictionary,
            ["requestId": "req-1", "response": ["kind": "answer", "answers": ["where": ["opt-prod"]]]]
        )
        let item = try XCTUnwrap(store.state.userQuestions.first)
        XCTAssertEqual(item.answers["where"]?.map(item.questions[0].displayAnswer), ["운영"])
        screen.settle()
        XCTAssertNil(screen.element("session-question-send"))
    }

    func testRegisteredAndUnknownProvidersAnswerTheSameWay() async throws {
        for name in ["claude", "codex", "agy", "synthetic-future"] {
            provider = name
            let desk = try await ScreenActionDesk()
            let store = await openSession(desk)
            let screen = screen(store)
            defer { screen.close() }
            XCTAssertEqual(store.state.session?.provider, name)
            desk.server.reply(respond, #"{"ok":true,"sessionId":"s1"}"#)
            XCTAssertTrue(screen.press("session-question-option-opt-prod"), name)
            desk.server.reply(detail, detailJSON(status: "completed", answers: #","answers":{"where":["opt-prod"]}"#))
            XCTAssertTrue(screen.press("session-question-send"), name)
            await waitForScreen("\(name) 답한 상태") { store.state.userQuestions.first?.status == .answered }
            let sent = desk.server.requests(respond)
            XCTAssertEqual(sent.count, 1, name)
            XCTAssertEqual(
                try JSONSerialization.jsonObject(with: Data(XCTUnwrap(sent.first).body.utf8)) as? NSDictionary,
                ["requestId": "req-1", "response": ["kind": "answer", "answers": ["where": ["opt-prod"]]]], name
            )
        }
    }

    func testReadonlyOfflineAndHaltedPhonesCannotAnswer() async throws {
        let desk = try await ScreenActionDesk()
        let store = await openSession(desk)
        store.send(.toggleQuestionOption(requestId: "req-1", questionId: "where", optionId: "opt-prod"))
        for (scope, estop) in [(MobileScope.readonly, false), (nil, false), (.standard, true)] as [(MobileScope?, Bool)] {
            let blocked = screen(store, scope: scope, estopActive: estop)
            XCTAssertNotNil(blocked.element("session-question-send"))
            XCTAssertFalse(blocked.press("session-question-send"), "\(String(describing: scope)) \(estop)")
            XCTAssertFalse(blocked.press("session-question-option-opt-stage"))
            blocked.close()
        }
        XCTAssertTrue(desk.server.requests(respond).isEmpty)
        let allowed = screen(store)
        XCTAssertTrue(allowed.isEnabled("session-question-send"))
        allowed.close()

        let readonly = try await ScreenActionDesk(scope: .readonly)
        do {
            try await readonly.repository.respondToSessionQuestion(
                sessionId: "s1", requestId: "req-1", response: .answer(["where": ["opt-prod"]])
            )
            XCTFail("보기 전용 기기가 답을 보냈습니다")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        XCTAssertTrue(readonly.server.requests(respond).isEmpty)
    }

    func testArchivedSessionShowsWhyTheQuestionCannotBeAnswered() async throws {
        let desk = try await ScreenActionDesk()
        let store = await openSession(desk)
        store.send(.toggleQuestionOption(requestId: "req-1", questionId: "where", optionId: "opt-prod"))
        let open = screen(store)
        XCTAssertTrue(open.isEnabled("session-question-send"))
        open.close()

        desk.server.reply(detail, detailJSON(status: "in_progress", archivedAt: "2026-12-21T00:00:00Z"))
        store.send(.forceRefresh)
        await waitForScreen("보관한 대화") { store.state.session?.isArchived == true }
        let archived = screen(store)
        defer { archived.close() }
        XCTAssertFalse(archived.press("session-question-send"))
        XCTAssertFalse(archived.press("session-question-option-opt-stage"))
        XCTAssertTrue(desk.server.requests(respond).isEmpty)
        XCTAssertTrue(try XCTUnwrap(SessionQuestionCard.blockedReason(
            sessionScope: .standard, isConnected: true, estopActive: false, hostMode: nil, isArchived: true
        )).contains("보관"))
        XCTAssertNil(SessionQuestionCard.blockedReason(
            sessionScope: .standard, isConnected: true, estopActive: false, hostMode: nil, isArchived: false
        ))
    }

    func testRefusedAnswerClosesAndOfflineAnswerCanBeSentAgain() async throws {
        let desk = try await ScreenActionDesk()
        let store = await openSession(desk)
        let screen = screen(store)
        defer { screen.close() }
        desk.server.reply(respond, status: 0, "")
        XCTAssertTrue(screen.press("session-question-option-opt-prod"))
        XCTAssertTrue(screen.press("session-question-send"))
        await waitForScreen("전송 실패") {
            if case .failed = store.state.questionPhases["req-1"] { return true }
            return false
        }
        XCTAssertEqual(store.state.questionDrafts["req-1"]?.selected, ["where": ["opt-prod"]])

        desk.server.reply(respond, status: 409, #"{"error":{"code":"request_already_settled","message":"settled"}}"#)
        XCTAssertTrue(screen.press("session-question-send"))
        await waitForScreen("닫힌 질문") {
            if case .closed = store.state.questionPhases["req-1"] { return true }
            return false
        }
        screen.settle()
        XCTAssertNil(screen.element("session-question-send"))
        XCTAssertEqual(desk.server.requests(respond).count, 2)
    }

    func testAnswerRulesMatchTheServer() {
        let options = [SessionQuestionOption(id: "a", label: "가"), SessionQuestionOption(id: "b", label: "나")]
        let single = SessionQuestion(id: "q", prompt: "하나", options: options, allowsFreeText: true)
        let many = SessionQuestion(id: "m", prompt: "여럿", options: options, multiSelect: true)
        let count = SessionQuestion(id: "n", prompt: "개수", allowsFreeText: true, numberFormat: .integer)
        var draft = SessionQuestionDraft()
        draft.toggle(optionId: "a", in: single)
        draft.setText("직접", in: single)
        XCTAssertEqual(draft.answers(for: [single]), ["q": ["직접"]])
        draft.toggle(optionId: "b", in: single)
        XCTAssertEqual(draft.answers(for: [single]), ["q": ["b"]])
        draft.toggle(optionId: "a", in: many)
        draft.toggle(optionId: "b", in: many)
        XCTAssertEqual(draft.answers(for: [single, many]), ["q": ["b"], "m": ["a", "b"]])
        XCTAssertNil(draft.answers(for: [single, count]))
        draft.setText("2.5", in: count)
        XCTAssertNil(draft.answers(for: [count]))
        draft.setText("1,000", in: count)
        XCTAssertEqual(draft.answers(for: [count]), ["n": ["1,000"]])
        draft.toggle(optionId: "없음", in: many)
        XCTAssertEqual(draft.answers(for: [many]), ["m": ["a", "b"]])
    }

    func testLongQuestionFitsThePhoneInBothThemes() {
        let long = String(repeating: "아주 긴 질문 문장입니다 ", count: 30)
        let item = SessionUserQuestion(
            id: "q1",
            requestId: "req-1",
            status: .pending,
            questions: [SessionQuestion(id: "q", header: "위치", prompt: long, options: [SessionQuestionOption(id: "a", label: long, detail: long)])],
            mcpServer: "문서 서버"
        )
        for scheme in [ColorScheme.light, .dark] {
            let host = NSHostingView(
                rootView: SessionQuestionCard(
                    item: item,
                    draft: SessionQuestionDraft(),
                    phase: .failed(long),
                    blockedReason: nil,
                    send: { _ in }
                )
                .environment(\.colorScheme, scheme)
                .frame(width: 320)
            )
            XCTAssertEqual(host.fittingSize.width, 320, accuracy: 0.5)
            XCTAssertGreaterThan(host.fittingSize.height, 300)
        }
    }
}
#endif
