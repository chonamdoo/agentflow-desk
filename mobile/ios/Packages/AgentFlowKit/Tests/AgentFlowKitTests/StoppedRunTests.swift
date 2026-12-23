#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

private final class CountingFace: BiometricAuthenticator, @unchecked Sendable {
    private let lock = NSLock()
    private var asked = 0

    var count: Int { lock.withLock { asked } }

    func authenticate(reason: String) async -> Result<Void, DomainError> {
        lock.withLock { asked += 1 }
        return .success(())
    }
}

@MainActor
final class StoppedRunTests: XCTestCase {
    private let dispatch = "POST /api/bots/tickets/dispatch"
    private let heldDispatch = "desk.tail.ts.net POST /api/bots/tickets/dispatch"
    private let id = "needs_you:r1"

    private func card(_ approvalId: String, source: String, options: String = "[]", runId: String = "r1") -> String {
        """
        {"cardId":"\(approvalId)","approvalId":"\(approvalId)","kind":"question","botId":"bot-1","botName":"처음 보는 봇",\
        "runId":"\(runId)","descriptor":{"tool":"local-llm","actionClass":"resume_run","target":"\(runId)"},\
        "payloadSha256":"\(String(repeating: "0", count: 64))","policyEpoch":1,"status":"pending",\
        "createdAt":1764115200000,"expiresAt":"2020-01-01T00:00:00Z","source":"\(source)","questionOptions":\(options)}
        """
    }

    private func desk(scope: MobileScope = .standard) async throws -> ScreenActionDesk {
        let desk = try await ScreenActionDesk(scope: scope)
        let cards = [
            card(id, source: "needs_you_run"),
            card("needs_you:r2", source: "needs_you_run", options: #"["a"]"#, runId: "r2"),
            card("resume-3", source: "needs_you_run", runId: "r3"),
            card("needs_you:r4", source: "bot_approval", runId: "r4"),
        ]
        desk.server.reply("GET /api/bots/approvals", #"{"approvals":[],"cards":[\#(cards.joined(separator: ","))]}"#)
        desk.server.reply("GET /api/inbox", "[]")
        desk.server.reply("GET /api/tool-approvals", #"{"approvals":[]}"#)
        desk.server.reply("GET /api/af/state", "{}")
        desk.server.reply(dispatch, #"{"ok":true,"kind":"answer","runId":"r1","selectedOption":"cancel","status":"CANCELLED"}"#)
        return desk
    }

    private func inbox(_ desk: ScreenActionDesk, _ face: CountingFace) -> InboxStore {
        let load = LoadPendingApprovalsUseCase(repository: desk.repository)
        let resolve = ResolveApprovalUseCase(repository: desk.repository, biometrics: face)
        return InboxStore(initialState: InboxState(), reducer: InboxReducer()) { effect, send in
            Task {
                switch effect {
                case .fetchApprovals(let generation):
                    do {
                        send(.loaded(try await load.execute(), generation: generation))
                    } catch {
                        send(.loadFailed(error.localizedDescription, generation: generation, unauthorized: false))
                    }
                case .executeDecision(let approval, let decision, let reason, let connection, let attempt):
                    let key = ApprovalDraftKey(approval: approval)
                    do {
                        let outcome = try await resolve.execute(approval: approval, decision: decision, denialReason: reason)
                        send(.decisionSubmitted(outcome, key: key, connection: connection, attempt: attempt))
                    } catch {
                        send(.decisionFailed(key: key, message: error.localizedDescription, connection: connection, attempt: attempt))
                    }
                case .observeApprovals, .sessionUnauthorized:
                    break
                }
            }
        }
    }

    private func opened(_ store: InboxStore, scope: MobileScope, estop: Bool = false) async -> HostedScreen {
        store.send(.load)
        await waitForScreen("확인 목록") { !store.state.approvals.isEmpty }
        let screen = HostedScreen(ApprovalDetailView(approvalId: id, inbox: store, sessionScope: scope, estopActive: estop))
        await waitForScreen("멈춘 실행 카드") { screen.element("stopped-run-notice") != nil }
        return screen
    }

    func testOnlyTheRunWithoutAnApprovalRecordIsListedAndCounted() async throws {
        let desk = try await desk()

        let approvals = try await desk.repository.fetchPendingApprovals()
        let board = try await LiveSurfaceRepository(
            apiClient: desk.api, profileStore: desk.profiles, approvals: desk.repository
        ).fetchBoard()

        XCTAssertEqual(approvals.map(\.id), [id])
        XCTAssertEqual(approvals.first?.source, .stoppedRun)
        XCTAssertEqual(approvals.first?.orderedActionButtons, [.deny])
        XCTAssertEqual(approvals.first?.requiresBiometric, false)
        XCTAssertEqual(approvals.first?.isExpired(at: Date()), false)
        XCTAssertEqual(board.cards.map(\.origin), [.approval(approvalId: id)])
        XCTAssertEqual(board.cards.first?.title, "처음 보는 봇")
        XCTAssertNil(board.cards.first?.expiresAt)
        XCTAssertNil(board.cards.first?.kindTag)
        XCTAssertEqual(BoardState(cards: board.cards).titleCount, 1)
    }

    func testCancellingSendsOneRequestWithoutFaceIDAndTheCardGoesAway() async throws {
        let desk = try await desk()
        let face = CountingFace()
        let store = inbox(desk, face)
        let screen = await opened(store, scope: .standard, estop: true)
        defer { screen.close() }
        XCTAssertNil(screen.element("deny-open"))

        desk.server.hold(heldDispatch)
        XCTAssertTrue(screen.press("stopped-run-cancel"))
        store.send(.decide(approvalId: id, decision: .deny))
        await waitForScreen("취소 요청") { desk.server.waiting(self.heldDispatch) == 1 }
        XCTAssertFalse(screen.press("stopped-run-cancel"))
        desk.server.reply("GET /api/bots/approvals", #"{"approvals":[],"cards":[]}"#)
        desk.server.release(heldDispatch)
        await waitForScreen("카드 사라짐") { store.state.approvals.isEmpty }

        let sent = desk.server.requests(dispatch)
        XCTAssertEqual(sent.count, 1)
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(try XCTUnwrap(sent.first).body.utf8)) as? [String: String])
        XCTAssertEqual(body, ["kind": "answer", "botId": "bot-1", "runId": "r1", "selectedOption": "cancel"])
        XCTAssertTrue(desk.server.requests("POST /api/bots/tickets/issue").isEmpty)
        XCTAssertEqual(face.count, 0)
    }

    func testAViewOnlyPhoneSeesTheButtonButCannotSend() async throws {
        let desk = try await desk(scope: .readonly)
        let store = inbox(desk, CountingFace())
        let screen = await opened(store, scope: .readonly)
        defer { screen.close() }

        XCTAssertNotNil(screen.element("stopped-run-cancel"))
        XCTAssertFalse(screen.isEnabled("stopped-run-cancel"))
        XCTAssertFalse(screen.press("stopped-run-cancel"))
        XCTAssertTrue(desk.server.requests(dispatch).isEmpty)
    }

    func testARefusedCancelKeepsTheCardAndTheServerReason() async throws {
        let desk = try await desk()
        desk.server.reply(dispatch, status: 404, #"{"error":{"code":"needs_you_run_not_found","message":"No matching NEEDS_YOU bot run found"}}"#)
        let store = inbox(desk, CountingFace())
        let screen = await opened(store, scope: .standard)
        defer { screen.close() }

        XCTAssertTrue(screen.press("stopped-run-cancel"))
        await waitForScreen("거절 까닭") { store.state.refusals[self.id] != nil }

        XCTAssertEqual(store.state.refusals[id]?.message, "No matching NEEDS_YOU bot run found")
        XCTAssertEqual(store.state.approvals.map(\.id), [id])
        XCTAssertNil(store.state.acceptedMessages[id])
    }

    func testTheCardSaysWhyInBothLanguages() {
        let korean = StoppedRunCopy(english: false)
        let english = StoppedRunCopy(english: true)

        XCTAssertEqual(korean.notice, "다른 컴퓨터로 옮기면서 멈춘 실행이에요. 이어서 하려면 봇에게 다시 시켜 주세요.")
        XCTAssertEqual(korean.cancel, "실행 취소")
        XCTAssertEqual(english.notice, "This run stopped when it was moved to another computer. To continue, ask the bot again.")
        XCTAssertEqual(english.cancel, "Cancel run")
    }
}
#endif
