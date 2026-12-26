#if os(macOS)
@testable import AgentFlowData
import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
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
        tool: String = "custom",
        botExplanation: String? = nil
    ) -> String {
        let prose = botExplanation.map { #","botExplanation":"\#($0)""# } ?? ""
        return """
        {"cardId":"\(approvalId)","approvalId":"\(approvalId)","kind":"question","botId":"bot-1","botName":"처음 보는 봇",\
        "runId":"\(runId)","descriptor":{"tool":"\(tool)","actionClass":"\(actionClass)","target":"\(runId)"},\
        "payloadSha256":"\(String(repeating: "0", count: 64))","policyEpoch":1,"status":"pending",\
        "createdAt":1764115200000,"expiresAt":"2020-01-01T00:00:00Z","source":"\(source)","questionOptions":\(options)\(prose)}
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

    func testTheServerSendsNoProviderSoStoppedRunsOfAnyDomainAreListed() async throws {
        let domains = ["inbox", "custom", "처음-보는-도메인", ""]
        let cards = domains.enumerated().map { card("needs_you:run-\($0.offset)", runId: "run-\($0.offset)", tool: $0.element) }
        let desk = try await desk(listing: list(cards))

        let approvals = try await desk.repository.fetchPendingApprovals()

        XCTAssertEqual(approvals.map(\.authorityTool), domains)
        XCTAssertEqual(approvals.map(\.source), domains.map { _ in ApprovalSource.stoppedRun })
    }

    func testTheCardShowsWhatTheBotWrote() async throws {
        let listing = list(
            [card("ask-3", options: #"["a"]"#, runId: "r3", botExplanation: "결제 직전에 멈췄어요.")],
            approvals: [item("ask-3", actionClass: "resume_run", runId: "r3")]
        )
        let desk = try await desk(listing: listing)
        let store = inbox(desk, CountingFace())
        let screen = await opened(store, scope: .standard, approvalId: "ask-3")
        defer { screen.close() }

        XCTAssertEqual(store.state.approvals.map(\.botExplanation), ["결제 직전에 멈췄어요."])
        XCTAssertNotNil(screen.element("stopped-run-bot-prose"))
    }

    func testACardWithoutBotWritingShowsNoPlaceholder() async throws {
        let listing = list(
            [card("ask-3", options: #"["a"]"#, runId: "r3")],
            approvals: [item("ask-3", actionClass: "resume_run", runId: "r3")]
        )
        let desk = try await desk(listing: listing)
        let store = inbox(desk, CountingFace())
        let screen = await opened(store, scope: .standard, approvalId: "ask-3")
        defer { screen.close() }

        XCTAssertEqual(store.state.approvals.map(\.botExplanation), [""])
        XCTAssertNil(screen.element("stopped-run-bot-prose"))
    }

    func testAReplyThatDoesNotSayOkKeepsTheCardAndSaysWhy() async throws {
        for reply in [#"{"ok":false}"#, "{}"] {
            let desk = try await desk()
            desk.server.reply(dispatch, reply)
            let store = inbox(desk, CountingFace())
            let screen = await opened(store, scope: .standard)
            defer { screen.close() }

            XCTAssertTrue(screen.press("stopped-run-cancel"))
            await waitForScreen("까닭 \(reply)") {
                screen.settle()
                return screen.element("stopped-run-refusal") != nil
            }

            XCTAssertEqual(store.state.refusals[id]?.message, "요청한 일은 실행되지 않았습니다 (HTTP 200)", reply)
            XCTAssertNil(store.state.acceptedMessages[id], reply)
            XCTAssertNil(screen.element("stopped-run-progress"), reply)
            XCTAssertTrue(screen.isEnabled("stopped-run-cancel"), reply)
            XCTAssertEqual(store.state.approvals.map(\.id), [id], reply)
        }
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
            "이미 취소됐거나 끝난 실행입니다"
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

        let rawNotAcceptedKo = StoppedRunCard.refusalDetail(
            ApprovalRefusal(code: "not_accepted", message: "not_accepted"),
            english: false
        )
        XCTAssertFalse(rawNotAcceptedKo.contains("not_accepted"))
        XCTAssertTrue(UserFacingCopy.containsHangul(rawNotAcceptedKo))

        let emptyNotAcceptedKo = StoppedRunCard.refusalDetail(
            ApprovalRefusal(code: "not_accepted", message: ""),
            english: false
        )
        XCTAssertFalse(emptyNotAcceptedKo.contains("not_accepted"))
        XCTAssertTrue(UserFacingCopy.containsHangul(emptyNotAcceptedKo))

        let rawNotAcceptedEn = StoppedRunCard.refusalDetail(
            ApprovalRefusal(code: "not_accepted", message: "not_accepted"),
            english: true
        )
        XCTAssertFalse(rawNotAcceptedEn.contains("not_accepted"))
    }

    func testStoppedRunsAndAwaitingSendApprovalsCoexistWithoutDuplication() async throws {
        let unsentCard = """
        {"cardId":"card-send","approvalId":"apr-send","botId":"bot-2","botName":"발송 봇",\
        "runId":"r-send","actionId":"act-send","actionClass":"send",\
        "payloadSha256":"\(String(repeating: "b", count: 64))","policyEpoch":2,\
        "status":"approved","reversible":false,"tainted":false,\
        "sendPreview":{"connectorId":"c-1","kind":"email","accountLabel":"desk",\
        "recipientsOrTarget":["user@example.com"],"subject":"안내","bodyPreview":"본문",\
        "payloadSha256":"\(String(repeating: "b", count: 64))"}}
        """
        let listing = list(
            [unsentCard, card(id)],
            approvals: [
                item("ask-5", actionClass: "write_local", runId: "r-other"),
                item("ask-old", actionClass: "resume_run", runId: "r1"),
            ]
        )
        let desk = try await desk(listing: listing)
        let approvals = try await desk.repository.fetchPendingApprovals()

        XCTAssertEqual(approvals.map(\.id), ["ask-5", "apr-send", id])
        XCTAssertEqual(approvals.map(\.source), [.botApproval, .botApproval, .stoppedRun])
        XCTAssertEqual(approvals.map(\.awaitingSend), [false, true, false])
        XCTAssertNotNil(approvals[1].sendPreview?.wireJson)
    }

    func testSettledStoppedRunTracksStoppedRunSourceForCancelledNotice() {
        let stopped = ApprovalRequest(
            id: "needs_you:r-cancel",
            cardId: "needs_you:r-cancel",
            source: .stoppedRun,
            botId: "bot-1",
            botName: "멈춘 봇",
            runId: "r-cancel",
            actionId: "needs_you:r-cancel",
            actionClass: .writeExternal,
            title: "멈춘 봇",
            authorityTool: "custom",
            authorityTarget: "r-cancel",
            payloadSha256: "",
            botExplanation: "중단됨",
            reversible: true,
            tainted: false,
            policyEpoch: 1,
            createdAt: Date(timeIntervalSince1970: 1_764_115_200),
            expiresAt: .distantFuture
        )
        let reducer = InboxReducer()
        var state = InboxState(approvals: [stopped])
        let decided = reducer.reduce(state: state, intent: .decide(approvalId: stopped.id, decision: .deny))
        state = decided.state
        let key = ApprovalDraftKey(approval: stopped)
        let outcome = ApprovalOutcome(
            approvalId: stopped.id,
            decision: .deny,
            acceptedByServer: true,
            refusalCode: nil,
            message: "접수했습니다. 다음 상태에서 반영됩니다."
        )
        let submitted = reducer.reduce(
            state: state,
            intent: .decisionSubmitted(outcome, key: key, connection: state.connectionGeneration, attempt: 1)
        )
        state = submitted.state
        XCTAssertEqual(state.settledSource(for: stopped.id), .stoppedRun)
        XCTAssertEqual(state.settledDecision(for: stopped.id), .deny)

        let reloaded = reducer.reduce(
            state: state,
            intent: .loaded([], generation: state.loadGeneration)
        )
        XCTAssertEqual(reloaded.state.settledSource(for: stopped.id), .stoppedRun)
        XCTAssertEqual(reloaded.state.settledDecision(for: stopped.id), .deny)
        XCTAssertEqual(reloaded.state.settledMessage(for: stopped.id), "접수했습니다. 다음 상태에서 반영됩니다.")
    }

    func testCaptureStoppedRunCardSnapshotsIfRequested() throws {
        let dirURL: URL
        let removeAfter: Bool
        if let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_STOPPED_RUN_DIR"], !outputDir.isEmpty {
            dirURL = URL(fileURLWithPath: outputDir, isDirectory: true)
            removeAfter = false
        } else {
            dirURL = FileManager.default.temporaryDirectory.appendingPathComponent("stopped-run-snap-\(UUID().uuidString)", isDirectory: true)
            removeAfter = true
        }
        defer {
            if removeAfter { try? FileManager.default.removeItem(at: dirURL) }
        }
        try FileManager.default.createDirectory(at: dirURL, withIntermediateDirectories: true)

        let withProse = ApprovalRequest(
            id: "needs_you:r1",
            cardId: "needs_you:r1",
            source: .stoppedRun,
            botId: "bot-1",
            botName: "멈춘 봇",
            runId: "r1",
            actionId: "needs_you:r1",
            actionClass: .writeExternal,
            title: "멈춘 봇",
            authorityTool: "custom",
            authorityTarget: "r1",
            payloadSha256: "",
            botExplanation: "결제 직전에 멈췄어요.",
            reversible: true,
            tainted: false,
            policyEpoch: 1,
            createdAt: Date(timeIntervalSince1970: 1_764_115_200),
            expiresAt: .distantFuture
        )
        let refusal = ApprovalRefusal(code: "needs_you_run_not_found", message: "No matching NEEDS_YOU bot run found")

        for (schemeName, scheme) in [("light", ColorScheme.light), ("dark", ColorScheme.dark)] {
            let palette = AgentFlowPalette.resolved(for: scheme)
            for width: CGFloat in [320, 375] {
                let view = VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    StoppedRunCard(
                        approval: withProse,
                        phase: .idle,
                        refusal: nil,
                        viewOnly: false,
                        english: false,
                        cancel: {}
                    )
                    StoppedRunCard(
                        approval: withProse,
                        phase: .refused(code: "needs_you_run_not_found"),
                        refusal: refusal,
                        viewOnly: true,
                        english: false,
                        cancel: {}
                    )
                }
                .padding(AgentFlowSpace.u3_5)
                .frame(width: width, alignment: .leading)
                .background(palette.bg)
                .environment(\.colorScheme, scheme)

                let renderer = ImageRenderer(content: view)
                renderer.proposedSize = ProposedViewSize(width: width, height: nil)
                renderer.scale = 2.0
                let image = try XCTUnwrap(renderer.cgImage)
                let rep = NSBitmapImageRep(cgImage: image)
                let data = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                let file = dirURL.appendingPathComponent("stopped-run-\(schemeName)-\(Int(width)).png")
                try data.write(to: file)
            }
        }
    }
}
#endif
