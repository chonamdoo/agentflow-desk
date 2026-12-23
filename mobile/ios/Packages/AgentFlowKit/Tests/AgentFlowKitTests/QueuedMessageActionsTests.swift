#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import XCTest

@MainActor
final class QueuedMessageActionsTests: XCTestCase {
    private let route = "GET /api/sessions/s-pm"
    private let sendRoute = "POST /api/sessions/s-pm/queue/turn-t2/send-now"
    private let deleteRoute = "DELETE /api/sessions/s-pm/queue/turn-t2"

    override func tearDown() async throws {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    private func conversation(session: String = "idle", turn: String = "queued", waiting: Bool = true) -> String {
        let second = waiting
            ? #",{"sessionId":"s-pm","turnId":"t2","position":3,"item":{"id":"two","kind":"user_message","status":"completed","input":{"text":"둘째 말"}}}"#
            : ""
        let queued = waiting && turn == "queued" ? #"[{"id":"turn-t2","sessionId":"s-pm","input":{"text":"둘째 말"}}]"# : "[]"
        return """
        {"session":{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"\(session)","role":"pm","provider":"local_llm_first_seen"},
         "turns":[{"id":"t1","status":"completed"},{"id":"t2","status":"\(turn)"}],
         "queuedMessages":\(queued),
         "items":[
         {"sessionId":"s-pm","turnId":"t1","position":1,"item":{"id":"one","kind":"user_message","status":"completed","input":{"text":"첫 말"}}},
         {"sessionId":"s-pm","turnId":"t1","position":2,"item":{"id":"answer","kind":"assistant_message","text":"답"}}\(second)]}
        """
    }

    private func detail(_ json: String) throws -> ProjectSessionDetail {
        DtoMapper.mapSessionDetail(
            try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8)), fallbackSessionId: "s-pm"
        )
    }

    private func open(
        scope: MobileScope = .standard, first: String
    ) async throws -> (desk: ScreenActionDesk, screen: HostedScreen) {
        let desk = try await ScreenActionDesk(scope: scope)
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        desk.server.reply(route, first)
        let connection = ConnectionStore(
            initialState: ConnectionState(profiles: [desk.profile], activeProfileId: desk.profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-pm", projectName: "독서 모임", initialTitle: "대화", store: store,
                realtimeClient: nil, sessionScope: scope, hostId: desk.profile.id, connectionStore: connection
            ),
            width: 320
        )
        await waitForScreen("줄 선 말") { screen.settle(); return screen.element("message-unsent-two") != nil }
        return (desk, screen)
    }

    func testOnlyAMessageTheServerStillListsCanBeSentOrDeleted() throws {
        let held = try detail(conversation())
        XCTAssertEqual(held.messages.map(\.queueId), [nil, nil, "turn-t2"])
        XCTAssertEqual(held.messages.last?.delivery, .held)

        let unlisted = try detail(conversation().replacingOccurrences(of: #""id":"turn-t2""#, with: #""id":"other""#))
        XCTAssertEqual(unlisted.messages.map(\.queueId), [nil, nil, nil])

        let running = try detail(conversation(session: "running", turn: "running"))
        XCTAssertEqual(running.messages.map(\.queueId), [nil, nil, nil])
    }

    func testDeletingALeftBehindMessageAsksTheServerAndRemovesItFromTheConversation() async throws {
        let (desk, screen) = try await open(first: conversation())
        defer { screen.close() }
        XCTAssertNotNil(screen.element("message-queue-send-two"))
        XCTAssertNil(screen.element("message-queue-delete-one"))
        for id in ["message-queue-send-two", "message-queue-delete-two"] {
            let frame = try XCTUnwrap(screen.frame(id))
            XCTAssertGreaterThanOrEqual(frame.height, 44, id)
            XCTAssertLessThanOrEqual(frame.width, 320, id)
        }
        desk.server.reply(deleteRoute, #"{"ok":true,"messages":[]}"#)
        desk.server.reply(route, conversation(waiting: false))
        XCTAssertTrue(screen.press("message-queue-delete-two"))
        await waitForScreen("지운 말") { screen.settle(); return screen.element("message-unsent-two") == nil }
        XCTAssertEqual(desk.server.requests(deleteRoute).count, 1)
        XCTAssertEqual(desk.server.requests(sendRoute), [])
    }

    func testSendingALeftBehindMessageAsksTheServerAndReadsTheConversationAgain() async throws {
        let (desk, screen) = try await open(first: conversation())
        defer { screen.close() }
        desk.server.reply(sendRoute, #"{"ok":true}"#)
        desk.server.reply(route, conversation(session: "running", turn: "running"))
        XCTAssertTrue(screen.press("message-queue-send-two"))
        await waitForScreen("보낸 말") { screen.settle(); return screen.element("message-unsent-two") == nil }
        XCTAssertEqual(desk.server.requests(sendRoute).count, 1)
        XCTAssertEqual(desk.server.requests(deleteRoute), [])
    }

    func testARefusalKeepsTheMessageAndTheButtonsAndShowsWhy() async throws {
        let (desk, screen) = try await open(first: conversation())
        defer { screen.close() }
        XCTAssertNil(screen.element("message-queue-reason-two"))
        desk.server.reply(deleteRoute, status: 403, #"{"error":{"code":"owner_required","message":"Only the owner can change queued turns"}}"#)
        XCTAssertTrue(screen.press("message-queue-delete-two"))
        await waitForScreen("거절 까닭") { screen.settle(); return screen.element("message-queue-reason-two") != nil }
        XCTAssertNotNil(screen.element("message-unsent-two"))
        XCTAssertTrue(screen.isEnabled("message-queue-send-two"))
        XCTAssertTrue(screen.isEnabled("message-queue-delete-two"))
    }

    func testTheRefusalsOfTodaysServerAreExplainedInKorean() {
        let owner = DomainError.serverRefused(code: "owner_required", message: "Only the owner can change queued turns")
        XCTAssertTrue(QueuedMessageActions.reason(owner, delivery: .held).contains("컴퓨터의 웹 화면에서 지울 수 있어요."))
        let unsupported = DomainError.serverRefused(code: "unsupported", message: "A scheduled turn cannot be sent")
        XCTAssertTrue(QueuedMessageActions.reason(unsupported, delivery: .held).hasSuffix("새 말을 보내면 이 말이 먼저 나가요."))
        XCTAssertTrue(QueuedMessageActions.reason(unsupported, delivery: .queued).hasSuffix("답변이 끝나면 차례로 나가요."))
        let taken = DomainError.serverRefused(code: "already_sent", message: "Message is no longer queued")
        XCTAssertEqual(QueuedMessageActions.reason(taken, delivery: .queued), "이미 보낸 말이에요.")
    }

    func testAReadonlyPhoneSeesTheButtonsOffWithTheReason() async throws {
        let (desk, screen) = try await open(scope: .readonly, first: conversation())
        defer { screen.close() }
        XCTAssertNotNil(screen.element("message-queue-reason-two"))
        for id in ["message-queue-send-two", "message-queue-delete-two"] {
            XCTAssertNotNil(screen.element(id), id)
            XCTAssertFalse(screen.press(id), id)
        }
        XCTAssertEqual(desk.server.requests(sendRoute), [])
        XCTAssertEqual(desk.server.requests(deleteRoute), [])
    }

    func testAnArchivedConversationKeepsTheButtonsOffWithTheReason() async throws {
        let (desk, screen) = try await open(first: conversation(session: "archived"))
        defer { screen.close() }
        XCTAssertNotNil(screen.element("message-queue-reason-two"))
        for id in ["message-queue-send-two", "message-queue-delete-two"] {
            XCTAssertNotNil(screen.element(id), id)
            XCTAssertFalse(screen.press(id), id)
        }
        XCTAssertEqual(desk.server.requests(deleteRoute), [])
    }
}
#endif
