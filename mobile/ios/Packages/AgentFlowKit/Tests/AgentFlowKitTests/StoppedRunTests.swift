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

    private func card(
        _ approvalId: String,
        source: String = "needs_you_run",
        actionClass: String = "resume_run",
        options: String = "[]",
        runId: String = "r1",
        tool: String = "local-llm"
    ) -> String {
        """
        {"cardId":"\(approvalId)","approvalId":"\(approvalId)","kind":"question","botId":"bot-1","botName":"처음 보는 봇",\
        "runId":"\(runId)","descriptor":{"tool":"\(tool)","actionClass":"\(actionClass)","target":"\(runId)"},\
        "payloadSha256":"\(String(repeating: "0", count: 64))","policyEpoch":1,"status":"pending",\
        "createdAt":1764115200000,"expiresAt":"2020-01-01T00:00:00Z","source":"\(source)","questionOptions":\(options)}
        """
    }

    private func item(_ approvalId: String, actionClass: String, runId: String) -> String {
        """
        {"approvalId":"\(approvalId)","botId":"bot-1","botName":"처음 보는 봇","runId":"\(runId)",\
        "actionClass":"\(actionClass)","payloadSha256":"\(String(repeating: "a", count: 64))","policyEpoch":1}
        """
    }

    private func list(_ cards: [String], approvals: [String] = []) -> String {
        #"{"approvals":[\#(approvals.joined(separator: ","))],"cards":[\#(cards.joined(separator: ","))]}"#
    }

    private func desk(scope: MobileScope = .standard, listing: String? = nil) async throws -> ScreenActionDesk {
        let desk = try await ScreenActionDesk(scope: scope)
        desk.server.reply("GET /api/bots/approvals", listing ?? list([card(id)]))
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
                case .observeApprovals, .sessionUnauthorized, .executeSend:
                    break
                }
            }
        }
    }

    private func opened(
        _ store: InboxStore, scope: MobileScope, estop: Bool = false, approvalId: String? = nil
    ) async -> HostedScreen {
        store.send(.load)
        await waitForScreen("확인 목록") { !store.state.approvals.isEmpty }
        let screen = HostedScreen(ApprovalDetailView(approvalId: approvalId ?? id, inbox: store, sessionScope: scope, estopActive: estop))
        await waitForScreen("멈춘 실행 카드") { screen.element("stopped-run-notice") != nil }
        return screen
    }

    func testAStoppedRunIsListedOnceWithOrWithoutAnApprovalRecord() async throws {
        let listing = list(
            [
                card("ask-3", options: #"["a"]"#, runId: "r3"),
                card(id),
                card("needs_you:r2", source: "bot_approval", runId: "r2"),
                card("needs_you:r4", actionClass: "write_local", runId: "r4"),
            ],
            approvals: [
                item("ask-3", actionClass: "resume_run", runId: "r3"),
                item("ask-old", actionClass: "resume_run", runId: "r1"),
                item("ask-5", actionClass: "write_local", runId: "r1"),
            ]
        )
        let desk = try await desk(listing: listing)

        let approvals = try await desk.repository.fetchPendingApprovals()
        let board = try await LiveSurfaceRepository(
            apiClient: desk.api, profileStore: desk.profiles, approvals: desk.repository
        ).fetchBoard()

        XCTAssertEqual(approvals.map(\.id), ["ask-5", "ask-3", id])
        XCTAssertEqual(approvals.map(\.source), [.botApproval, .stoppedRun, .stoppedRun])
        XCTAssertEqual(approvals.map(\.isStoppedRunWithoutRecord), [false, false, true])
        let stopped = try XCTUnwrap(approvals.last)
        XCTAssertEqual(stopped.orderedActionButtons, [.deny])
        XCTAssertFalse(stopped.requiresBiometric)
        XCTAssertEqual(stopped.actionClass, .writeExternal)
        XCTAssertFalse(stopped.isExpired(at: Date()))
        let shown = try XCTUnwrap(board.cards.first { $0.origin == .approval(approvalId: self.id) })
        XCTAssertEqual(shown.title, "처음 보는 봇")
        XCTAssertNil(shown.expiresAt)
        XCTAssertNil(shown.kindTag)
        XCTAssertEqual(BoardState(cards: board.cards).titleCount, 3)
    }

    func testStoppedRunsOfEveryProviderAreListed() async throws {
        let tools = ["claude", "codex", "agy", "local-llm"]
        let desk = try await desk(listing: list(tools.map { card("needs_you:run-\($0)", runId: "run-\($0)", tool: $0) }))

        let approvals = try await desk.repository.fetchPendingApprovals()

        XCTAssertEqual(approvals.map(\.authorityTool).sorted(), tools.sorted())
        XCTAssertEqual(approvals.map(\.source), tools.map { _ in ApprovalSource.stoppedRun })
    }

    func testAnAcceptedCancelLeavesNoButtonWhenTheListCannotBeReadAgain() async throws {
        let desk = try await desk()
        let store = inbox(desk, CountingFace())
        let screen = await opened(store, scope: .standard)
        defer { screen.close() }

        desk.server.reply("GET /api/bots/approvals", status: 500, #"{"error":{"code":"internal","message":"읽지 못함"}}"#)
        XCTAssertTrue(screen.press("stopped-run-cancel"))
        await waitForScreen("접수 표시") {
            screen.settle()
            return store.state.errorMessage != nil && screen.element("stopped-run-progress") != nil
        }

        XCTAssertEqual(store.state.approvals.map(\.id), [id])
        XCTAssertNil(screen.element("stopped-run-cancel"))
    }

    func testARunWithAnApprovalRecordShowsOnlyCancel() async throws {
        let listing = list(
            [card("ask-3", options: #"["a"]"#, runId: "r3")],
            approvals: [item("ask-3", actionClass: "resume_run", runId: "r3")]
        )
        let desk = try await desk(listing: listing)
        let store = inbox(desk, CountingFace())
        let screen = await opened(store, scope: .standard, approvalId: "ask-3")
        defer { screen.close() }

        XCTAssertNil(screen.element("deny-open"))
        XCTAssertTrue(screen.press("stopped-run-cancel"))
        await waitForScreen("취소 요청") { desk.server.requests(self.dispatch).count == 1 }
        let body = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(try XCTUnwrap(desk.server.requests(dispatch).first).body.utf8))
                as? [String: String]
        )
        XCTAssertEqual(body, ["kind": "answer", "botId": "bot-1", "runId": "r3", "selectedOption": "cancel"])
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
        XCTAssertEqual(
            UserFacingCopy.refusalMessageKo(code: "needs_you_run_not_found", fallback: "No matching NEEDS_YOU bot run found"),
            "No matching NEEDS_YOU bot run found"
        )
        await waitForScreen("화면의 거절 까닭") {
            screen.settle()
            return screen.element("stopped-run-refusal") != nil
        }
        XCTAssertTrue(screen.isEnabled("stopped-run-cancel"))
        XCTAssertEqual(store.state.approvals.map(\.id), [id])
        XCTAssertNil(store.state.acceptedMessages[id])
    }

    func testTheCardSaysWhyInBothLanguages() {
        let korean = StoppedRunCopy(english: false)
        let english = StoppedRunCopy(english: true)

        XCTAssertEqual(korean.notice, "컴퓨터를 옮기거나 백업을 복원하면서 멈춘 실행이에요. 이어서 하려면 봇에게 다시 시켜 주세요.")
        XCTAssertEqual(korean.cancel, "실행 취소")
        XCTAssertEqual(english.notice, "This run stopped when it was moved to another computer or restored from a backup. To continue, ask the bot again.")
        XCTAssertEqual(english.cancel, "Cancel run")
    }
}
#endif
