@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import XCTest

final class CaptureDefectFixesTests: XCTestCase {
    func testAgentFlowFontsUseDynamicTypeTextStyles() {
        #if os(iOS)
        XCTAssertEqual(AgentFlowFont.hero, Font.system(.largeTitle, weight: .bold))
        XCTAssertEqual(AgentFlowFont.display, Font.system(.title, weight: .bold))
        XCTAssertEqual(AgentFlowFont.h2, Font.system(.title3, weight: .bold))
        XCTAssertEqual(AgentFlowFont.title, Font.system(.callout, weight: .semibold))
        XCTAssertEqual(AgentFlowFont.body, Font.system(.callout, weight: .regular))
        XCTAssertEqual(AgentFlowFont.ui, Font.system(.subheadline, weight: .medium))
        XCTAssertEqual(AgentFlowFont.xxs, Font.system(.footnote, weight: .medium))
        XCTAssertEqual(AgentFlowFont.xxxs, Font.system(.caption, weight: .semibold))
        XCTAssertEqual(AgentFlowFont.mono, Font.system(.footnote, design: .monospaced, weight: .regular))
        XCTAssertEqual(AgentFlowFont.monoSmall, Font.system(.caption, design: .monospaced, weight: .medium))
        XCTAssertEqual(AgentFlowFont.monoXxs, Font.system(.caption2, design: .monospaced, weight: .semibold))
        #else
        XCTAssertEqual(AgentFlowTypeSize.hero, 24)
        XCTAssertEqual(AgentFlowTypeSize.body, 16)
        XCTAssertEqual(AgentFlowTypeSize.ui, 15)
        XCTAssertEqual(AgentFlowTypeSize.xxs, 13)
        XCTAssertEqual(AgentFlowTypeSize.xxxs, 12)
        #endif
    }

    func testErrorMappingSanitizesRawEnglishServerAndTransportErrors() {
        let timeoutMsg = UserFacingCopy.errorMessageKo(URLError(.timedOut))
        XCTAssertFalse(timeoutMsg.contains("timed out"))
        XCTAssertTrue(UserFacingCopy.containsHangul(timeoutMsg))

        let transportMsg = DomainError.transportFailure(.timedOut, "The request timed out.").userFacingMessageKo
        XCTAssertFalse(transportMsg.contains("timed out"))
        XCTAssertTrue(UserFacingCopy.containsHangul(transportMsg))

        let bioMissing = DomainError.serverRefused(
            code: "biometric_key_missing",
            message: "A valid P-256 biometric key must be registered on this device first."
        ).userFacingMessageKo
        XCTAssertFalse(bioMissing.contains("P-256"))
        XCTAssertFalse(bioMissing.contains("biometric_key_missing"))
        XCTAssertTrue(bioMissing.contains("Face ID"))

        let forgotten = BotDashboardMemoryPolicy.userFacingError(
            DomainError.serverRefused(
                code: "note_forgotten",
                message: "Memory note (bot-a, n-gone) was forgotten at rev 2"
            )
        )
        XCTAssertFalse(forgotten.contains("Memory note"))
        XCTAssertFalse(forgotten.contains("bot-a"))
        XCTAssertTrue(forgotten.contains("철회"))

        let unknownCode = UserFacingCopy.refusalMessageKo(
            code: "unexpected_backend_fault",
            fallback: "Raw English diagnostic text"
        )
        XCTAssertFalse(unknownCode.contains("Raw English"))
        XCTAssertTrue(unknownCode.contains("처리하지 못했습니다"))
        XCTAssertTrue(unknownCode.contains("unexpected_backend_fault"))

        let questionPhase = SessionQuestionPhase.refusal(
            code: "upstream_error",
            message: "The request timed out."
        )
        if case .failed(let text) = questionPhase {
            XCTAssertFalse(text.contains("timed out"))
            XCTAssertTrue(text.contains("처리하지 못했습니다"))
        } else {
            XCTFail("Expected failed phase")
        }
    }

    func testManualHaltRoomUsesManualStopCopyInsteadOfLoopHalt() {
        XCTAssertEqual(UserFacingCopy.roomStateLabelKo("HALTED_LOOP", haltReason: "manual_halt"), "직접 멈춤")
        XCTAssertEqual(UserFacingCopy.roomStateLabelKo("HALTED_LOOP", haltReason: nil), "반복 중단")
        let reasonText = UserFacingCopy.roomHaltReasonLabelKo("manual_halt")
        XCTAssertEqual(reasonText, "사용자가 대화를 멈췄습니다.")
        XCTAssertFalse(reasonText?.contains("manual_halt") == true)

        let card = RoomOwnerCard(cardId: "c1", kind: .haltedLoop, reason: "manual_halt")
        XCTAssertEqual(card.displayKindLabelKo, "직접 멈춤")
        XCTAssertEqual(card.displayReasonKo, "사용자가 대화를 멈췄습니다.")

        let room = RoomSummary(
            id: "r1",
            name: "방",
            mode: "coordinator",
            state: "HALTED_LOOP",
            memberCount: 2,
            maxHops: 4,
            haltReason: "manual_halt"
        )
        XCTAssertTrue(room.isManualHalt)
        XCTAssertTrue(room.metaLine.contains("직접 멈춤"))
        XCTAssertFalse(room.metaLine.contains("반복 중단"))
    }

    func testDeniedApprovalPreservesDenyDecisionAcrossRefresh() {
        let approval = ApprovalRequest(
            id: "tool-approval:a1",
            cardId: nil,
            source: .sessionTool,
            botId: "s1",
            botName: "claude",
            runId: "s1",
            actionId: "r1",
            actionClass: .writeLocal,
            title: "Edit (보통 위험)",
            authorityTool: "Edit",
            authorityTarget: "실행 폴더: /work",
            payloadSha256: String(repeating: "a", count: 64),
            botExplanation: "{}",
            reversible: false,
            tainted: false,
            policyEpoch: 0,
            createdAt: Date(),
            expiresAt: Date().addingTimeInterval(300)
        )
        let reducer = InboxReducer()
        let loaded = reducer.reduce(state: InboxState(), intent: .loaded([approval], generation: 0)).state
        let decided = reducer.reduce(state: loaded, intent: .decide(approvalId: approval.id, decision: .deny))
        guard case .executeDecision(_, _, _, let conn, let attempt) = decided.effects.first else {
            XCTFail("Expected executeDecision")
            return
        }
        let submitted = reducer.reduce(
            state: decided.state,
            intent: .decisionSubmitted(
                ApprovalOutcome(approvalId: approval.id, decision: .deny, acceptedByServer: true, message: "요청을 거절했습니다."),
                key: ApprovalDraftKey(approval: approval),
                connection: conn,
                attempt: attempt
            )
        )
        XCTAssertEqual(submitted.state.settledDecision(for: approval.id), .deny)
        let refreshed = reducer.reduce(
            state: submitted.state,
            intent: .loaded([], generation: submitted.state.loadGeneration)
        ).state
        XCTAssertEqual(refreshed.settledDecision(for: approval.id), .deny)
        XCTAssertEqual(refreshed.settledMessage(for: approval.id), "요청을 거절했습니다.")
    }

    func testProjectSessionOfflineSetsOfflineFlagAndClearsOnLoaded() {
        let reducer = ProjectSessionReducer()
        let opened = reducer.reduce(state: ProjectSessionState(), intent: .open(sessionId: "s1", projectName: "P", cachedSession: nil)).state
        let failed = reducer.reduce(
            state: opened,
            intent: .loadFailed("서버 응답 시간이 초과되었습니다. 잠시 후 다시 시도해 주세요.", generation: opened.loadGeneration)
        ).state
        XCTAssertTrue(failed.isOffline)
        let detail = ProjectSessionDetail(
            session: ProjectSessionSummary(
                id: "s1",
                projectId: "p1",
                title: "세션",
                status: "idle",
                provider: "claude"
            ),
            messages: []
        )
        let recovered = reducer.reduce(
            state: failed,
            intent: .loaded(detail, generation: failed.loadGeneration)
        ).state
        XCTAssertFalse(recovered.isOffline)
    }

    func testDisconnectTracksProgressAndIsolatesErrorFromDevicesError() throws {
        let host = try RemoteHostProfile(
            id: "desk-1",
            label: "Desk",
            baseURL: XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: .standard
        )
        let reducer = ConnectionReducer()
        let initial = ConnectionState(profiles: [host], activeProfileId: host.id)
        let disconnecting = reducer.reduce(state: initial, intent: .disconnectThisDevice).state
        XCTAssertTrue(disconnecting.isDisconnecting)
        XCTAssertFalse(disconnecting.canChangeProfiles)

        let failed = reducer.reduce(state: disconnecting, intent: .disconnectFailed("서버 응답 시간이 초과되었습니다.")).state
        XCTAssertFalse(failed.isDisconnecting)
        XCTAssertEqual(failed.disconnectError, "서버 응답 시간이 초과되었습니다.")
        XCTAssertNil(failed.devicesError)
    }

    func testHomeLoadErrorTitleAndDisconnectedStatusPill() {
        let reducer = OrchestratorReducer()
        let loading = reducer.reduce(state: OrchestratorState(), intent: .load).state
        let loadFailed = reducer.reduce(
            state: loading,
            intent: .loadFailed("서버에 연결할 수 없습니다.", generation: loading.loadGeneration)
        ).state
        XCTAssertEqual(loadFailed.errorTitleKo, "대화를 불러오지 못했습니다")

        let repairPill = HomeConnectionPillState.resolve(
            isConnected: true,
            pendingConfirmations: 0,
            requiresRepair: true
        )
        XCTAssertEqual(repairPill.tone, .failed)
        XCTAssertEqual(repairPill.action, .pair)

        let unreachablePill = HomeConnectionPillState.resolve(
            isConnected: true,
            pendingConfirmations: 0,
            requiresRepair: false,
            isUnreachable: true
        )
        XCTAssertEqual(unreachablePill.tone, .needs)
    }

    func testReopeningPairingClearsPreviousErrors() {
        let reducer = ConnectionReducer()
        var state = reducer.reduce(state: ConnectionState(), intent: .sessionUnauthorized).state
        XCTAssertNotNil(state.errorMessage)
        XCTAssertNil(state.biometricRegistrationError)

        state = reducer.reduce(state: state, intent: .cancelPendingPairing).state
        XCTAssertNil(state.errorMessage)
        XCTAssertNil(state.biometricRegistrationError)

        state = reducer.reduce(state: state, intent: .biometricRegistrationFailed("Face ID 취소됨")).state
        XCTAssertEqual(state.biometricRegistrationError, "Face ID 취소됨")
        state.stage = .scope
        state = reducer.reduce(state: state, intent: .scopeAccepted).state
        XCTAssertEqual(state.stage, .permissions)
        XCTAssertNil(state.biometricRegistrationError)
        XCTAssertNil(state.errorMessage)
    }

    @MainActor
    func testDeepLinkDismissesPairingSheetAndBumpsNavigationEpoch() throws {
        let host = try RemoteHostProfile(
            id: "desk-1",
            label: "Desk",
            baseURL: XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: .standard
        )
        let router = AppRouter()
        router.isPairingPresented = true
        let beforeEpoch = router.linkNavigationEpoch
        router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://room?roomId=room-9")))
        router.openPendingAppLink(
            connection: ConnectionState(profiles: [host], activeProfileId: host.id),
            bots: [],
            projects: []
        )
        XCTAssertFalse(router.isPairingPresented)
        XCTAssertEqual(router.linkNavigationEpoch, beforeEpoch + 1)
        XCTAssertEqual(router.homePath.last, .roomDetail(roomId: "room-9", roomName: "그룹 대화"))
    }

    @MainActor
    func testInternalIdentifiersAndEnglishDatesAreNotExposed() {
        let device = PairedDevice(id: "d1", label: "iPhone", lastSeenAt: nil, isCurrent: true, scope: "mobile:standard")
        XCTAssertEqual(device.scopeLabel, "승인·검토")
        XCTAssertFalse(device.scopeLabel?.contains("mobile:standard") == true)

        let note = BotMemoryNote(
            botId: "bot-a",
            noteId: "n1",
            title: "기억",
            body: "내용",
            status: .active,
            expiresAt: 4_102_444_800_000
        )
        let graph = BotMemoryGraphSummary.build(
            botId: "bot-a",
            notes: [note],
            pack: nil,
            globalMemories: [],
            auditEntries: []
        )
        XCTAssertEqual(graph.edges.first?.scopeLabel, "봇 전용")
        XCTAssertFalse(graph.edges.first?.scopeLabel.contains("bot-a") == true)

        let isoFormatted = UserFacingCopy.formatIsoDateTimeKo("2026-12-22T12:30:00Z")
        XCTAssertFalse(isoFormatted.contains("T"))
        XCTAssertFalse(isoFormatted.contains("AM"))
        XCTAssertFalse(isoFormatted.contains("PM"))

        let details = BotMemoryEditSheet.details(note)
        XCTAssertFalse(details.contains("AM"))
        XCTAssertFalse(details.contains("PM"))

        XCTAssertEqual(UserFacingCopy.toolRiskLevelLabelKo("medium"), "보통 위험")
        XCTAssertTrue(UserFacingCopy.isOpaqueIdentifier("550e8400-e29b-41d4-a716-446655440000"))
        XCTAssertFalse(UserFacingCopy.isOpaqueIdentifier("agentflow-desk"))
    }

    func testDeleteBotConfirmMessageAvoidsDuplicateBotWord() {
        XCTAssertEqual(
            UserFacingCopy.deleteBotConfirmMessage(botName: "주간 보고 봇"),
            "주간 보고 봇을 보관해 목록에서 숨깁니다. 대화 기록과 기억은 남습니다. 대기 요청은 거절되고, 대기 중이거나 승인된 항목은 무효가 됩니다. 열린 문서 초안은 취소됩니다. 이 봇의 예약은 실행되지 않습니다. 그룹방은 지금 이 봇 차례인 곳만 멈춥니다."
        )
        XCTAssertEqual(
            UserFacingCopy.deleteBotConfirmMessage(botName: "리서치"),
            "리서치 봇을 보관해 목록에서 숨깁니다. 대화 기록과 기억은 남습니다. 대기 요청은 거절되고, 대기 중이거나 승인된 항목은 무효가 됩니다. 열린 문서 초안은 취소됩니다. 이 봇의 예약은 실행되지 않습니다. 그룹방은 지금 이 봇 차례인 곳만 멈춥니다."
        )
        XCTAssertEqual(
            UserFacingCopy.deleteBotConfirmMessage(botName: "   "),
            "이 봇을 보관해 목록에서 숨깁니다. 대화 기록과 기억은 남습니다. 대기 요청은 거절되고, 대기 중이거나 승인된 항목은 무효가 됩니다. 열린 문서 초안은 취소됩니다. 이 봇의 예약은 실행되지 않습니다. 그룹방은 지금 이 봇 차례인 곳만 멈춥니다."
        )
        XCTAssertEqual(
            UserFacingCopy.pauseThisBotScopeNotice(botName: "비서 봇"),
            "비서 봇에만 적용합니다. 다른 봇은 그대로 작동합니다."
        )
    }

    #if os(macOS)
    @MainActor
    func testRoomCard409DoesNotForceCommittedStatus() async throws {
        PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
        let desk = try await ScreenActionDesk()
        for route in ["GET /api/health", "GET /api/mobile/devices"] { desk.server.reply(route, #"{"ok":true,"devices":[]}"#) }
        desk.server.reply("POST /api/mobile/push-token", #"{"ok":true,"registered":true}"#)
        desk.server.reply(
            "GET /api/bots/rooms/r-card",
            """
            {"room":{"roomId":"r-card","name":"카드 방","mode":"coordinator","state":"ACTIVE","memberCount":1,"maxHops":4,"turnSeq":1,"roomSendScope":"\(String(repeating: "a", count: 64))","ownerCards":[{"cardId":"card-409","kind":"action_proposal","roomId":"r-card","chainId":"c1","reason":"제안","status":"pending","options":[{"optionId":"opt-1","actionKind":"continue_with_bot","label":"이어가기"}]}]}}
            """
        )
        desk.server.reply(
            "POST /api/bots/rooms/r-card/cards/card-409/commit",
            status: 409,
            #"{"error":{"code":"http_409","message":"Conflict"}}"#
        )
        Container.shared.manager.reset()
        Scope.singleton.reset()
        defer {
            Container.shared.manager.reset()
            Scope.singleton.reset()
        }
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        let stores = AppStores(receivesSystemNotifications: false)
        let vpn = stores.connection.state.vpnStatus
        stores.connection.send(.loaded(profiles: [desk.profile], activeId: desk.profile.id, vpn: vpn))
        stores.roomDetail.send(.open(roomId: "r-card"))
        await waitForScreen("카드 방 로드") { stores.roomDetail.state.room?.ownerCards.first?.cardId == "card-409" }
        stores.roomDetail.send(.commitOwnerCard(cardId: "card-409", actionKind: .continueWithBot, optionId: "opt-1", params: [:], now: Date()))
        await waitForScreen("409 거절 후 상태 유지") { stores.roomDetail.state.errorMessage != nil && !stores.roomDetail.state.committingCardIds.contains("card-409") }
        XCTAssertNotEqual(stores.roomDetail.state.room?.ownerCards.first?.status, .committed)
        XCTAssertFalse(stores.roomDetail.state.errorMessage?.contains("Conflict") == true)
    }
    #endif
}
