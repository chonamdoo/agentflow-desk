@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
final class VisibleCopyAndRecoveryTests: XCTestCase {
    private let internalNames = [
        "run.done", "mobile:", "estop_active", "owner_approval_required", "scopeRef", "_pending", "_running", "medium", "[", "HTTP"
    ]

    private func assertPlain(_ text: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(UserFacingCopy.containsHangul(text), text, file: file, line: line)
        for name in internalNames {
            XCTAssertFalse(text.contains(name), "\(name): \(text)", file: file, line: line)
        }
    }

    private var material: AttachedMaterialDraft {
        AttachedMaterialDraft(item: ProjectMaterialItem(
            materialId: "mat-1", projectId: "p1", relPath: "docs/plan.md", title: "기획서", kind: .document,
            sizeBytes: 10, mtime: "2026-12-01T00:00:00Z", sha256: String(repeating: "a", count: 64), excerpt: "요약", truncated: false
        ))
    }

    func testDomainErrorsNeverShowCodesOrServerEnglish() {
        let errors: [DomainError] = [
            .serverRefused(code: "http_500", message: "Internal error"),
            .serverRefused(code: "mobile_readonly", message: "Read-only session"),
            .networkFailure("HTTP 503"),
            .networkFailure("Invalid HTTP response"),
            .transportFailure(.timedOut, "The request timed out."),
            .invalidInput("Unable to build request URL"),
            .biometricFailed("Biometric verification was cancelled."),
            .approvalExpired("apr-1"),
            .unauthorized
        ]
        for error in errors { assertPlain(error.localizedDescription) }
        XCTAssertEqual(
            UserFacingCopy.refusalMessageKo(code: "mobile_readonly", fallback: "보기 전용으로 연결된 기기에서는 봇을 삭제할 수 없습니다."),
            "보기 전용으로 연결된 기기에서는 봇을 삭제할 수 없습니다."
        )
    }

    func testVisibleNoticesDoNotNameInternals() {
        [
            SessionWorkItemsPolicy.runDoneBoundaryNoticeKo,
            BotDashboardMemoryPolicy.codingCompletionBoundaryNoticeKo,
            BotDashboardMemoryPolicy.toneMobileRestrictionKo,
            AttachedMaterialBar.deliveryLimitNotice
        ].forEach { assertPlain($0) }
        for code in ["af_run_active", "provider_turn_running", "approval_pending", "state_unknown", "estop_active", "host_boot_hold"] {
            assertPlain(ProviderCliUpdateCopy.deferReasonLabelKo(code) ?? "")
        }
        XCTAssertEqual(UserFacingCopy.actorLabelKo("mobile:standard:dev-1"), "휴대폰")
        XCTAssertEqual(UserFacingCopy.actorLabelKo("owner"), "데스크톱")
        XCTAssertEqual(UserFacingCopy.botSubjectKo("비서 봇"), "비서 봇")
        XCTAssertEqual(UserFacingCopy.botSubjectKo("비서"), "비서 봇")
    }

    func testToolApprovalFactsShowKoreanRiskAndHideTheSessionId() throws {
        let profile = RemoteHostProfile(id: "h", label: "Desk", baseURL: try XCTUnwrap(URL(string: "https://desk.ts.net")))
        let session = "194e5bb4-405d-4913-98ce-f8a3aec0622a"
        let approval = ApprovalRequest(
            id: "tool-approval:ta-1", cardId: nil, source: .sessionTool, botId: session, botName: "claude", runId: session,
            actionId: "r1", actionClass: .writeLocal, title: "Edit (보통 위험)", authorityTool: "Edit", authorityTarget: "실행 폴더: /work",
            payloadSha256: String(repeating: "a", count: 64), botExplanation: "{}", reversible: false, tainted: false,
            policyEpoch: 0, createdAt: Date(), expiresAt: Date().addingTimeInterval(300),
            sessionTool: SessionToolBinding(host: profile, approvalId: "ta-1", turnId: "t1", risk: "medium", mobileApprovable: true)
        )
        let facts = ApprovalDetailView.verifiedFacts(approval)
        XCTAssertEqual(facts.map(\.label), ["도구", "위험도"])
        XCTAssertEqual(facts.last?.value, "보통 위험")
    }

    func testRoomStillOffersReconnectWhenTheConnectionErrorIsInKorean() {
        for kind in [TransportFailureKind.hostNotFound, .hostUnreachable, .timedOut, .connectionLost, .other] {
            XCTAssertTrue(RoomDetailView.isOfflineConnectionError(UserFacingCopy.transportErrorMessageKo(kind)), "\(kind)")
        }
        for message in [
            UserFacingCopy.transportErrorMessageKo(.tlsFailed),
            UserFacingCopy.refusalMessageKo(code: "http_500", fallback: ""),
            DomainError.networkFailure("HTTP 418").userFacingMessageKo
        ] {
            XCTAssertFalse(RoomDetailView.isOfflineConnectionError(message), message)
        }
    }

    func testOfflineNoticeOfOneSessionDoesNotFollowAnother() {
        let reducer = ProjectSessionReducer()
        var state = reducer.reduce(state: ProjectSessionState(), intent: .open(sessionId: "s1", projectName: "", cachedSession: nil)).state
        state = reducer.reduce(
            state: state, intent: .loadFailed(UserFacingCopy.transportErrorMessageKo(.connectionLost), generation: state.loadGeneration)
        ).state
        XCTAssertTrue(state.isOffline)
        let refused = reducer.reduce(state: state, intent: .refresh).state
        XCTAssertFalse(reducer.reduce(
            state: refused, intent: .loadFailed("요청한 항목을 서버에서 찾을 수 없습니다.", generation: refused.loadGeneration)
        ).state.isOffline)
        XCTAssertFalse(reducer.reduce(state: state, intent: .open(sessionId: "s2", projectName: "", cachedSession: nil)).state.isOffline)
    }

    func testConfirmedRoomDeliveryDoesNotSendTheSameMaterialAgain() throws {
        let reducer = RoomDetailReducer()
        let context = RoomDeliveryContext(roomId: "r1", scope: "scope", slot: "slot")
        let room = RoomSummary(id: "r1", name: "방", mode: "coordinator", state: "IDLE", memberCount: 2, maxHops: 4)
        var state = reducer.reduce(state: RoomDetailState(), intent: .open(roomId: "r1")).state
        state = reducer.reduce(state: state, intent: .loaded(room)).state
        state = reducer.reduce(state: state, intent: .deliveryLoaded(roomId: "r1", context: context, pending: nil)).state
        state = reducer.reduce(state: state, intent: .attachMaterial(material)).state
        state = reducer.reduce(state: state, intent: .updateComposer("검토")).state
        let sent = reducer.reduce(state: state, intent: .sendMessage(now: Date()))
        guard case .postMessageWithMaterial? = sent.effects.first else { return XCTFail("자료 없이 보냈습니다") }

        let record = PendingRoomDelivery(id: "m1", damaged: false, confirmed: true)
        let confirmed = reducer.reduce(state: sent.state, intent: .deliveryConfirmed(context, room, record)).state
        XCTAssertNil(confirmed.attachedMaterial)
        XCTAssertNil(confirmed.attachedMaterialByRoomId["r1"])
        XCTAssertTrue(confirmed.inFlightMaterialRefByRoomId.isEmpty)

        let failed = reducer.reduce(state: sent.state, intent: .sendFailed("실패", roomId: "r1")).state
        XCTAssertEqual(failed.attachedMaterial, material)
    }

    func testRestoredRoomDraftSaysTheMaterialMustBeChosenAgain() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "af-room-material-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let scope = String(repeating: "f", count: 64)
        let profile = RemoteHostProfile(id: "h", label: "Desk", baseURL: try XCTUnwrap(URL(string: "https://desk.ts.net")), environmentId: "e")
        let key = try RoomDeliveryKey(profile: profile, token: "tok", roomId: "r1", scope: scope)
        let outbox = RoomOutbox(directory: folder, confirmations: InMemoryRoomConfirmationStore())
        let request = SendRoomMessageRequestDTO(content: "검토", roomSendScope: scope, clientMessageId: "m1", materialRef: material.ref)
        do {
            _ = try await outbox.deliver(key, request: request, retry: nil) { _ in throw URLError(.timedOut) }
            XCTFail("보류되지 않았습니다")
        } catch is RoomDeliveryDeferred {}
        let saved = try await outbox.pending(key)
        let record = try XCTUnwrap(saved)
        var rejection: RoomRetryRejected?
        do {
            _ = try await outbox.deliver(key, request: nil, retry: record) { _ in
                throw RoomRequestRefused(cause: .serverRefused(code: "turn_seq_conflict", message: "conflict"))
            }
        } catch let rejected as RoomRetryRejected { rejection = rejected }
        let rejected = try XCTUnwrap(rejection)
        XCTAssertTrue(rejected.hadMaterial)

        let reducer = RoomDetailReducer()
        var state = reducer.reduce(state: RoomDetailState(), intent: .open(roomId: "r1")).state
        state = reducer.reduce(state: state, intent: .deliveryLoaded(roomId: "r1", context: key.context, pending: record)).state
        func message(_ state: RoomDetailState) -> String {
            reducer.reduce(state: state, intent: .retryRejected(
                key.context, record, rejected.draft, message: "거절됐습니다.", hadMaterial: rejected.hadMaterial
            )).state.errorMessage ?? ""
        }
        XCTAssertTrue(message(state).contains("자료는 다시 골라"))
        state = reducer.reduce(state: state, intent: .attachMaterial(material)).state
        XCTAssertFalse(message(state).contains("자료는 다시 골라"))
    }

    func testLinkWithoutAnyComputerExplainsItselfAndOpensAfterPairing() throws {
        let router = AppRouter()
        router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://approval?approvalId=apr-1")))
        router.openPendingAppLink(connection: ConnectionState(), bots: [], projects: [])
        XCTAssertNil(router.linkNotice)

        let vpn = VpnInterfaceStatus(isConnected: false, hasUtunInterface: false, tailscaleIPv4: nil, interfaceNames: [])
        let loaded = ConnectionReducer().reduce(state: ConnectionState(), intent: .loaded(profiles: [], activeId: nil, vpn: vpn)).state
        router.openPendingAppLink(connection: loaded, bots: [], projects: [])
        XCTAssertNotNil(router.linkNotice)
        XCTAssertEqual(router.homePath, [])

        let profile = RemoteHostProfile(id: "h", label: "Desk", baseURL: try XCTUnwrap(URL(string: "https://desk.ts.net")), environmentId: "e")
        router.openPendingAppLink(connection: ConnectionState(profiles: [profile], activeProfileId: "h"), bots: [], projects: [])
        XCTAssertNil(router.linkNotice)
        XCTAssertEqual(router.homePath, [.approval(approvalId: "apr-1")])
    }

    func testRegisteredComputersOnTheSameHostShowTheirPorts() throws {
        XCTAssertEqual(RegisteredHostsSection.address(try XCTUnwrap(URL(string: "http://127.0.0.1:18821"))), "127.0.0.1:18821")
        XCTAssertEqual(RegisteredHostsSection.address(try XCTUnwrap(URL(string: "https://desk.ts.net"))), "desk.ts.net")
    }

    func testToolApprovalIsFoundByTheServerIdBeforeAndAfterItIsSettled() {
        let profile = RemoteHostProfile(id: "h", label: "Desk", baseURL: URL(string: "https://desk.ts.net")!, environmentId: "e")
        let now = Date()
        let approval = ApprovalRequest(
            id: ApprovalRequest.sessionToolId("tapp-1"), cardId: nil, source: .sessionTool, botId: "s1", botName: "claude", runId: "s1",
            actionId: "req-1", actionClass: .writeLocal, title: "Edit", authorityTool: "Edit", authorityTarget: "README.md",
            payloadSha256: "hash", botExplanation: "{}", reversible: false, tainted: false, policyEpoch: 0,
            createdAt: now, expiresAt: now.addingTimeInterval(60),
            sessionTool: SessionToolBinding(host: profile, approvalId: "tapp-1", turnId: "t1", risk: "medium", mobileApprovable: true)
        )
        var state = InboxState(approvals: [approval])
        XCTAssertEqual(state.canonicalApprovalId("tapp-1"), approval.id)
        XCTAssertEqual(state.canonicalApprovalId(approval.id), approval.id)
        XCTAssertEqual(state.canonicalApprovalId("tapp-2"), "tapp-2")
        XCTAssertEqual(approval.requesterName(providers: knownProviders), "Claude")

        state = InboxState(acceptedMessages: [approval.id: "거절했습니다."])
        XCTAssertEqual(state.canonicalApprovalId("tapp-1"), approval.id)
        XCTAssertEqual(state.settledMessage(for: state.canonicalApprovalId("tapp-1")), "거절했습니다.")
    }

    func testDeviceMenuDoesNotCallAnUnreachableComputerConnected() {
        let healthy = DeviceUpdateMenuSheet.connectionDetail(isConnected: true, needsAttention: false)
        let unreachable = DeviceUpdateMenuSheet.connectionDetail(isConnected: true, needsAttention: true)
        let missing = DeviceUpdateMenuSheet.connectionDetail(isConnected: false, needsAttention: false)
        XCTAssertTrue(healthy.hasPrefix("연결됨"))
        XCTAssertTrue(unreachable.hasPrefix("연결 확인 필요"))
        XCTAssertTrue(missing.hasPrefix("오프라인"))
    }

    func testRegisteredComputerShowsItsAddressOnlyWhenTheNameDiffers() throws {
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:4100"))
        let unnamed = RemoteHostProfile(id: "a", label: "127.0.0.1:4100", baseURL: url, environmentId: "e")
        let named = RemoteHostProfile(id: "b", label: "작업실", baseURL: url, environmentId: "e")
        XCTAssertNil(RegisteredHostsSection.secondaryAddress(unnamed))
        XCTAssertEqual(RegisteredHostsSection.secondaryAddress(named), "127.0.0.1:4100")
    }

    func testPairingNetworkNamesAreKorean() {
        for kind in [TransportKind.lan, .loopback, .external] {
            XCTAssertNotNil(kind.displayLabel.range(of: "[가-힣]", options: .regularExpression), kind.displayLabel)
        }
    }

    func testStoppedRoomSaysWhyTheMessageCannotBeSent() {
        let stopped = RoomSummary(id: "r1", name: "방", mode: "coordinator", state: "HALTED_LOOP", memberCount: 2, maxHops: 4, haltReason: "manual_halt")
        let open = RoomSummary(id: "r1", name: "방", mode: "coordinator", state: "IDLE", memberCount: 2, maxHops: 4)
        XCTAssertEqual(RoomDetailView.stoppedRoomNotice(for: stopped)?.contains("다시 이어서 실행"), true)
        XCTAssertNil(RoomDetailView.stoppedRoomNotice(for: open))
        XCTAssertNil(RoomDetailView.stoppedRoomNotice(for: nil))
    }

    #if os(macOS)
    func testFailedReleaseKeepsItsReasonWhenTheStatusIsReadAgain() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/bots/status", #"{"estop":true,"estopEpoch":3}"#)
        desk.server.reply(
            "POST /api/bots/estop/release-challenge", #"{"biometricChallengeId":"c1","signingPayload":"payload"}"#
        )
        let store = AppStores.makeHaltStore(
            estopRepo: desk.repository,
            haltUseCase: GlobalHaltUseCase(
                repository: desk.repository, signer: ScreenActionSigner(failure: .biometricFailed("Face ID 확인에 실패했습니다."))
            ),
            currentHost: { "desk" }
        )
        store.send(.refresh)
        await waitForScreen("정지 상태") { store.state.statusKnown }
        XCTAssertTrue(store.state.estop.active)
        store.send(.beginReleaseStep1)
        store.send(.advanceReleaseStep2)
        store.send(.confirmRelease)
        await waitForScreen("해제 실패") { store.state.errorMessage != nil }
        let failed = store.state

        let reads = desk.server.requests("GET /api/bots/status").count
        store.send(.refresh)
        await waitForScreen("다시 읽기") { desk.server.requests("GET /api/bots/status").count == reads + 1 }
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(store.state.errorMessage, failed.errorMessage)
        XCTAssertEqual(store.state.releaseStep, .step2Biometric)
        XCTAssertEqual(desk.server.requests("POST /api/bots/estop"), [])
    }
    #endif

    func testStatusReadsDoNotDisturbAReleaseInProgress() {
        let reducer = GlobalHaltReducer()
        let sending = GlobalHaltState(
            estop: EstopState(active: true, estopEpoch: 3), releaseStep: .step2Biometric, isSubmitting: true, statusKnown: true
        )
        XCTAssertEqual(reducer.reduce(state: sending, intent: .statusLoaded(EstopState(active: true, estopEpoch: 3))).state, sending)
        XCTAssertEqual(reducer.reduce(state: sending, intent: .statusFailed("끊김")).state, sending)

        var failed = reducer.reduce(state: sending, intent: .failed("실패")).state
        failed = reducer.reduce(state: failed, intent: .statusFailed("끊김")).state
        XCTAssertEqual(failed.errorMessage, "실패")
        XCTAssertEqual(failed.statusError, "끊김")

        let releasedElsewhere = reducer.reduce(state: failed, intent: .statusLoaded(EstopState(active: false, estopEpoch: 4))).state
        XCTAssertEqual(releasedElsewhere.releaseStep, .idle)
        XCTAssertNil(releasedElsewhere.errorMessage)
        XCTAssertNil(releasedElsewhere.statusError)

        let stoppedAgain = reducer.reduce(state: failed, intent: .statusLoaded(EstopState(active: true, estopEpoch: 5))).state
        XCTAssertEqual(stoppedAgain.releaseStep, .idle)
        XCTAssertNil(stoppedAgain.errorMessage)
    }

    func testLinksToMissingTargetsExplainThemselvesInKorean() {
        for code in ["bot_not_found", "session_not_found", "room_not_found", "approval_not_found"] {
            let message = UserFacingCopy.refusalMessageKo(code: code, fallback: "No such target")
            assertPlain(message)
            XCTAssertFalse(message.contains(code), message)
        }
        guard case .disconnected(let reason) = BotLiveRunView.connection(.failed("AG-UI stream returned HTTP 404")),
              let failed = reason else {
            return XCTFail("a failed stream must say it is disconnected and why")
        }
        assertPlain(failed)
        XCTAssertFalse(failed.contains("AG-UI"), failed)
        guard case .disconnected(let slow) = BotLiveRunView.connection(.failed("The request timed out.")) else {
            return XCTFail("a timed-out stream must say it is disconnected")
        }
        XCTAssertTrue(slow?.contains("시간이 초과") == true)
    }

    func testOwnerOnlyRefusalSaysWhereToDoIt() {
        let message = UserFacingCopy.refusalMessageKo(
            code: "owner_approval_required", fallback: "Only an owner session may run this af operation."
        )
        assertPlain(message)
        XCTAssertTrue(message.contains("데스크톱"), message)
    }

    func testReleaseAndApprovalRefusalsDoNotShowServerCodes() {
        for code in [
            "biometric_required", "release_challenge_invalid", "estop_not_active",
            "ticket_already_consumed", "tool_approval_not_found", "tool_approval_actor_forbidden",
        ] {
            let message = UserFacingCopy.errorMessageKo(DomainError.serverRefused(code: code, message: "Server refused."))
            assertPlain(message)
            XCTAssertFalse(message.contains(code), message)
        }
    }

    func testMissingBotIsNotShownAsResting() {
        XCTAssertNil(BotLiveRunView.headerBadge(for: .idle, isKnownBot: false))
        XCTAssertEqual(BotLiveRunView.headerBadge(for: .idle, isKnownBot: true), .idle)
        XCTAssertEqual(BotLiveRunView.headerBadge(for: .working, isKnownBot: false), .working)
        XCTAssertEqual(BotLiveRunView.composerPlaceholder(botName: "봇 대화", isKnownBot: false), "봇에게 말하기")
        XCTAssertEqual(BotLiveRunView.composerPlaceholder(botName: "주간 보고 봇", isKnownBot: true), "주간 보고 봇에게 말하기")
    }

    #if os(macOS)
    func testDashboardTitleMovesTheShortcutBelowInsteadOfBreakingApart() throws {
        for (width, stacks) in [(CGFloat(343), false), (190, true)] {
            let screen = HostedScreen(BotDashboardSectionView(
                botId: "bot-1", botName: "주간 보고 봇", hostId: "host-a", canMutate: true, mutationDisabledReason: nil,
                currentDraft: "", viewModel: BotDashboardMemoryViewModel(), client: nil,
                onApplyDraft: { _ in }, onNavigateEvidence: { _ in }, onOpenWorkspaceTab: { _, _ in }
            ).frame(width: width))
            defer { screen.close() }
            let title = try XCTUnwrap(screen.frame("bot-dashboard-toggle"))
            let shortcut = try XCTUnwrap(screen.frame("bot-open-detail-workspace"))
            XCTAssertLessThan(title.height, 60, "\(width)")
            XCTAssertEqual(abs(title.midY - shortcut.midY) > 20, stacks, "\(width) \(title) \(shortcut)")
        }
    }
    #endif

    func testRunStatesAndChannelScopesAreKorean() {
        for state in ["RUNNING", "running", "HALTED_LOOP", "HALTED_BUDGET", "WAITING_APPROVAL", "NEEDS_YOU", "completed", "SOMETHING_NEW"] {
            assertPlain(UserFacingCopy.runStateLabelKo(state))
        }
        XCTAssertEqual(UserFacingCopy.runStateLabelKo("SOMETHING_NEW"), "상태 확인 필요")
        for scope in ["board:read", "request:start", "action:approve", "run:abort", "other:scope"] {
            assertPlain(UserFacingCopy.channelScopeLabelKo(scope))
        }
    }

    func testRoomWorkingCardDoesNotShowTheRunId() throws {
        let bot = BotSummary(
            id: "b1", slug: "helper", displayName: "비서 봇", role: "도우미", state: .working, cardState: .working,
            autonomyLevel: 1, policyEpoch: 0, pendingApprovals: 0, activeRunId: "run-7f3a"
        )
        let room = RoomSummary(id: "r1", name: "방", mode: "coordinator", state: "RUNNING", memberCount: 1, maxHops: 4)
        let card = try XCTUnwrap(WorkingCardMapper.roomEntries(for: room, bots: [bot]).first)
        XCTAssertFalse(card.steps.contains { $0.label.contains("run-7f3a") || ($0.detail ?? "").contains("run-7f3a") })
    }
}
