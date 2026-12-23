#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import XCTest

private struct HeldRecallClient: ConversationRecallClientProtocol {
    let released: AsyncStream<Void>

    func loadCapabilities() async throws -> ConversationRecallCapabilities {
        for await _ in released {}
        throw URLError(.networkConnectionLost)
    }

    func searchOwnerTranscripts(
        query: String,
        projectId: String?,
        sessionId: String?,
        role: String?,
        includeArchived: Bool,
        limit: Int,
        cursor: String?
    ) async throws -> OwnerTranscriptSearchResponse { throw URLError(.unsupportedURL) }

    func fetchItemSource(sessionId: String, itemId: String) async throws -> OwnerItemSource {
        throw URLError(.unsupportedURL)
    }

    func listMemories(projectId: String?, excludeMemoryIds: [String]) async throws -> RecallMemoryListResponse {
        throw URLError(.unsupportedURL)
    }

    func getMemory(memoryId: String) async throws -> RecallMemoryResponse { throw URLError(.unsupportedURL) }

    func approveMemory(_ request: ApproveRecallMemoryRequest) async throws -> ApproveRecallMemoryResponse {
        throw URLError(.unsupportedURL)
    }

    func revokeMemory(memoryId: String) async throws -> RevokeRecallMemoryResponse { throw URLError(.unsupportedURL) }

    func listAudit(limit: Int) async throws -> RecallAuditListResponse { throw URLError(.unsupportedURL) }
}

@MainActor
final class UnsentMessageTests: XCTestCase {
    private let route = "GET /api/sessions/s-pm"

    override func tearDown() async throws {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    private func conversation(
        session: String, turn: String, item: String = "completed", attachments: String = "[]", provider: String = "claude"
    ) -> String {
        """
        {"session":{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"\(session)","role":"pm","provider":"\(provider)"},
         "turns":[{"id":"t1","status":"running"},{"id":"t2","status":"\(turn)"}],
         "items":[
         {"sessionId":"s-pm","turnId":"t1","position":1,"item":{"id":"one","kind":"user_message","status":"completed","input":{"text":"첫 말"}}},
         {"sessionId":"s-pm","turnId":"t2","position":2,"item":{"id":"two","kind":"user_message","status":"\(item)","input":{"text":" 둘째 말 ","attachments":\(attachments)}}},
         {"sessionId":"s-pm","turnId":"t1","position":3,"item":{"id":"answer","kind":"assistant_message","text":"답"}},
         {"sessionId":"s-pm","turnId":"t1","position":4,"item":{"id":"ask","kind":"user_question","status":"in_progress","requestId":"r1","questions":[{"id":"q0","question":"어디로 할까요?"}]}}]}
        """
    }

    private func detail(_ json: String) throws -> ProjectSessionDetail {
        DtoMapper.mapSessionDetail(
            try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8)), fallbackSessionId: "s-pm"
        )
    }

    func testAWaitingMessageStaysBelowTheRunningAnswerUntilItsTurnStarts() throws {
        let waiting = try detail(conversation(session: "running", turn: "queued"))
        XCTAssertEqual(waiting.messages.map(\.id), ["one", "answer", "two"])
        XCTAssertEqual(waiting.messages.last?.unsentNotice, "답변이 끝나면 이어서 볼게요")
        XCTAssertNil(waiting.messages.last?.returnableText)
        XCTAssertEqual(waiting.messages.lastSent?.id, "answer")
        XCTAssertEqual(waiting.userQuestions.first?.precedingMessageId, "answer")

        let started = try detail(conversation(session: "running", turn: "running"))
        XCTAssertEqual(started.messages.map(\.id), ["one", "two", "answer"])
        XCTAssertTrue(started.messages.allSatisfy { $0.unsentNotice == nil })
    }

    func testAMessageLeftBehindByArchivingDoesNotPromiseAnAnswer() throws {
        for status in ["archived", "idle"] {
            let left = try XCTUnwrap(detail(conversation(session: status, turn: "queued")).messages.last)
            XCTAssertEqual(left.unsentNotice, "아직 보내지 않았어요", status)
            XCTAssertNil(left.returnableText, status)
        }
    }

    private func archived(_ json: String) -> String {
        json.replacingOccurrences(of: #""role":"pm""#, with: #""role":"pm","archivedAt":"2026-12-23T00:00:00Z""#)
    }

    func testAnArchivedConversationThatStillReadsAsRunningDoesNotPromiseAnAnswer() throws {
        for status in ["queued", "running"] {
            let json = archived(conversation(session: status, turn: "queued"))
            let left = try XCTUnwrap(detail(json).messages.last)
            XCTAssertEqual(left.delivery, .held, status)
            XCTAssertEqual(left.unsentNotice, "아직 보내지 않았어요", status)
        }
    }

    func testADroppedMessageReturnsOnlyItsTypedText() throws {
        let json = conversation(session: "idle", turn: "interrupted", item: "cancelled", attachments: #"[{"name":"a.png"}]"#)
        let dropped = try XCTUnwrap(detail(json).messages.first { $0.id == "two" })
        XCTAssertEqual(dropped.returnableText, "둘째 말")
        XCTAssertEqual(dropped.unsentNotice, "보내지 않은 말이에요. 첨부는 다시 골라 주세요.")
        XCTAssertEqual(ProjectSessionMessage.returnedDraft("", unsent: "둘째 말"), "둘째 말")
        XCTAssertEqual(ProjectSessionMessage.returnedDraft("쓰던 글\n", unsent: "둘째 말"), "쓰던 글\n둘째 말")
        XCTAssertEqual(ProjectSessionMessage.returnedDraft("쓰던 글\n둘째 말", unsent: "둘째 말"), "쓰던 글\n둘째 말")
    }

    func testEveryProviderMarksAWaitingOrDroppedMessageTheSameWay() throws {
        for provider in ["claude", "codex", "agy", "local-llm"] {
            let waiting = try detail(conversation(session: "running", turn: "queued", provider: provider))
            XCTAssertEqual(waiting.session.provider, provider)
            XCTAssertEqual(waiting.messages.last?.unsentNotice, "답변이 끝나면 이어서 볼게요", provider)
            let json = conversation(session: "idle", turn: "interrupted", item: "cancelled", provider: provider)
            XCTAssertEqual(try detail(json).messages.first { $0.id == "two" }?.returnableText, "둘째 말", provider)
        }
    }

    private func open(
        _ desk: ScreenActionDesk,
        _ store: ProjectSessionStore,
        scope: MobileScope,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        recallClient: (any ConversationRecallClientProtocol)? = nil
    ) -> HostedScreen {
        HostedScreen(
            ProjectSessionView(
                sessionId: "s-pm", projectName: "독서 모임", initialTitle: "대화", store: store,
                realtimeClient: nil, sessionScope: scope, estopActive: estopActive, hostMode: hostMode,
                hostId: "desk", recallClient: recallClient
            ),
            width: 320
        )
    }

    func testTheUnsentTextIsAddedAfterTheDraftWithoutAnyRequest() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(route, conversation(session: "idle", turn: "interrupted", item: "cancelled"))
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = open(desk, store, scope: .standard)
        defer { screen.close() }
        await waitForScreen("보내지 않은 말") { screen.settle(); return screen.element("message-return-two") != nil }
        XCTAssertNotNil(screen.element("message-unsent-two"))
        XCTAssertNil(screen.element("message-unsent-one"))
        XCTAssertGreaterThanOrEqual(try XCTUnwrap(screen.frame("message-return-two")).height, 44)
        store.send(.updateComposer("쓰던 글"))
        for _ in 0..<2 {
            XCTAssertTrue(screen.press("message-return-two"))
            XCTAssertEqual(store.state.composerText, "쓰던 글\n둘째 말")
        }
        XCTAssertEqual(desk.server.requests("POST /api/sessions/s-pm/messages"), [])
    }

    func testTheReturnButtonStaysButWaitsWhileAMessageIsBeingSent() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(route, conversation(session: "idle", turn: "interrupted", item: "cancelled"))
        desk.server.reply("POST /api/sessions/s-pm/messages", #"{"ok":true,"status":"running"}"#)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = open(desk, store, scope: .standard)
        defer { screen.close() }
        await waitForScreen("보내지 않은 말") { screen.settle(); return screen.isEnabled("message-return-two") }
        let held = "desk.tail.ts.net POST /api/sessions/s-pm/messages"
        desk.server.hold(held)
        store.send(.updateComposer("새 말"))
        store.send(.sendMessage)
        await waitForScreen("보내는 중") { desk.server.waiting(held) == 1 }
        screen.settle()
        XCTAssertNotNil(screen.element("message-return-two"))
        XCTAssertFalse(screen.isEnabled("message-return-two"))
        desk.server.release(held)
        await waitForScreen("다시 누를 수 있음") { screen.settle(); return screen.isEnabled("message-return-two") }
    }

    func testTheReturnButtonWaitsWhileAQuoteIsBeingChecked() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(route, conversation(session: "idle", turn: "interrupted", item: "cancelled"))
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let (released, release) = AsyncStream.makeStream(of: Void.self)
        let screen = open(desk, store, scope: .standard, recallClient: HeldRecallClient(released: released))
        defer { screen.close() }
        await waitForScreen("보내지 않은 말") { screen.settle(); return screen.isEnabled("message-return-two") }
        store.send(.attachQuote(AttachedQuoteDraft(
            ref: QuoteRef(sessionId: "s-pm", itemId: "one", contentRevision: 1, contentSha256: "a"),
            previewText: "첫 말", speakerOrigin: "user", projectId: "p", visibilityScope: "project",
            createdAt: "2026-12-23T00:00:00Z", hostId: "desk"
        )))
        store.send(.updateComposer("새 말"))
        XCTAssertTrue(screen.press("project-composer-send"))
        await waitForScreen("인용 확인 중") { screen.settle(); return !screen.isEnabled("message-return-two") }
        XCTAssertNotNil(screen.element("message-return-two"))
        XCTAssertFalse(screen.press("message-return-two"))
        XCTAssertEqual(store.state.composerText, "새 말")
        release.finish()
        await waitForScreen("확인이 끝남") { screen.settle(); return screen.isEnabled("message-return-two") }
    }

    func testTheReturnButtonStaysButCannotBePressedWhereNothingCanBeSent() async throws {
        let dropped = conversation(session: "idle", turn: "interrupted", item: "cancelled")
        let cases: [(name: String, json: String, halted: Bool, mode: HostMode?)] = [
            ("전체 정지", dropped, true, nil),
            ("점검", dropped, false, .quarantine),
            ("인수", dropped, false, .adopting),
            ("보관", archived(dropped), false, nil)
        ]
        for (name, json, halted, mode) in cases {
            let desk = try await ScreenActionDesk()
            desk.server.reply(route, json)
            let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
            let screen = open(desk, store, scope: .standard, estopActive: halted, hostMode: mode)
            defer { screen.close() }
            await waitForScreen(name) { screen.settle(); return screen.element("message-return-two") != nil }
            XCTAssertFalse(screen.isEnabled("message-return-two"), name)
            XCTAssertFalse(screen.press("message-return-two"), name)
            XCTAssertEqual(store.state.composerText, "", name)
        }
    }

    private func home(secondTurn: String, secondPosition: Int) throws -> ProjectSessionDetail {
        try detail("""
        {"session":{"id":"s-home","status":"idle","role":"orchestrator"},
         "turns":[{"id":"t1","status":"completed"},{"id":"t2","status":"\(secondTurn)"}],
         "items":[
         {"sessionId":"s-home","turnId":"t1","position":1,"item":{"id":"one","kind":"user_message","input":{"text":"첫 말"}}},
         {"sessionId":"s-home","turnId":"t2","position":\(secondPosition),"item":{"id":"two","kind":"user_message","input":{"text":"둘째 말"}}},
         {"sessionId":"s-home","turnId":"t1","position":3,"item":{"id":"answer","kind":"assistant_message","text":"골라 주세요",
          "genuiBlocks":[{"blockId":"answer:0","fenceIndex":0,"block":{"kind":"choice_list","title":"고르기","content":{"options":[{"id":"a","title":"A"}]}}}]}}]}
        """)
    }

    func testAMessageStillWaitingLeavesTheLatestChoicesOpenOnTheHomeConversation() async throws {
        let desk = try await ScreenActionDesk()
        let board = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let orchestrator = OrchestratorStore(initialState: OrchestratorState(), reducer: OrchestratorReducer()) { _, _ in }
        let connection = ConnectionStore(
            initialState: ConnectionState(profiles: [desk.profile], activeProfileId: desk.profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let screen = HostedScreen(BriefingView(board: board, orchestrator: orchestrator, connection: connection))
        defer { screen.close() }
        func load(_ detail: ProjectSessionDetail) {
            orchestrator.send(.sessionLoaded(detail, generation: orchestrator.state.loadGeneration))
        }
        load(try home(secondTurn: "queued", secondPosition: 2))
        XCTAssertEqual(orchestrator.state.messages.map(\.id), ["one", "answer", "two"])
        await waitForScreen("열린 선택지") { screen.settle(); return screen.element("choice-submit") != nil }
        load(try home(secondTurn: "completed", secondPosition: 4))
        await waitForScreen("지난 선택지") { screen.settle(); return screen.element("choice-submit") == nil }
    }

    func testAReadonlyPhoneSeesTheNoticeWithoutTheButton() async throws {
        let desk = try await ScreenActionDesk(scope: .readonly)
        desk.server.reply(route, conversation(session: "idle", turn: "interrupted", item: "cancelled"))
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = open(desk, store, scope: .readonly)
        defer { screen.close() }
        await waitForScreen("안내") { screen.settle(); return screen.element("message-unsent-two") != nil }
        XCTAssertNil(screen.element("message-return-two"))
    }
}
#endif
