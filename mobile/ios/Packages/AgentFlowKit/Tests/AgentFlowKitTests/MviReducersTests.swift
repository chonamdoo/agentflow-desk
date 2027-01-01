import AgentFlowAGUI
import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

final class MviReducersTests: XCTestCase {
    func testInboxReducerLoadsSortsAndSubmitsWithoutOptimisticRemoval() {
        let reducer = InboxReducer()
        let baseDate = Date(timeIntervalSince1970: 1_764_115_200)
        let lowRisk = ApprovalRequest(
            id: "apr-low",
            botId: "bot-1",
            botName: "Scout",
            runId: "run-1",
            actionId: "act-1",
            actionClass: .send,
            title: "Send digest",
            authorityTool: "mail.send",
            authorityTarget: "team@example.com",
            payloadSha256: "abc123",
            botExplanation: "Weekly update",
            reversible: true,
            tainted: false,
            policyEpoch: 2,
            createdAt: baseDate,
            expiresAt: baseDate.addingTimeInterval(600)
        )
        let highRisk = ApprovalRequest(
            id: "apr-high",
            botId: "bot-2",
            botName: "Treasurer",
            runId: "run-2",
            actionId: "act-2",
            actionClass: .financial,
            title: "Pay invoice",
            authorityTool: "stripe.transfer",
            authorityTarget: "vendor-42",
            payloadSha256: "def456",
            botExplanation: "Monthly cloud invoice",
            reversible: false,
            tainted: true,
            policyEpoch: 2,
            createdAt: baseDate,
            expiresAt: baseDate.addingTimeInterval(300)
        )

        let loadStep = reducer.reduce(state: InboxState(), intent: .load)
        XCTAssertTrue(loadStep.state.isLoading)
        XCTAssertEqual(loadStep.effects, [.fetchApprovals(generation: loadStep.state.loadGeneration)])

        let loadedStep = reducer.reduce(state: loadStep.state, intent: .loaded([lowRisk, highRisk], generation: loadStep.state.loadGeneration))
        XCTAssertFalse(loadedStep.state.isLoading)
        XCTAssertEqual(loadedStep.state.approvals.map(\.id), ["apr-high", "apr-low"])

        let decideStep = reducer.reduce(
            state: loadedStep.state,
            intent: .decide(approvalId: "apr-high", decision: .approve)
        )
        XCTAssertTrue(decideStep.state.pendingSubmissionIds.contains("apr-high"))
        XCTAssertEqual(decideStep.state.approvals.count, 2)
        XCTAssertEqual(
            decideStep.effects,
            [.executeDecision(approval: highRisk, decision: .approve, connection: 0, attempt: 1)]
        )

        let refusedStep = reducer.reduce(
            state: decideStep.state,
            intent: .decisionSubmitted(
                ApprovalOutcome(
                    approvalId: "apr-high",
                    decision: .approve,
                    acceptedByServer: false,
                    refusalCode: "policy_epoch_stale",
                    message: "Approval epoch changed"
                ),
                key: ApprovalDraftKey(approval: highRisk),
                connection: 0,
                attempt: 1
            )
        )
        XCTAssertFalse(refusedStep.state.pendingSubmissionIds.contains("apr-high"))
        XCTAssertEqual(refusedStep.state.refusalBanner, "[policy_epoch_stale] Approval epoch changed")
        XCTAssertTrue(refusedStep.effects.isEmpty)

        let acceptedStep = reducer.reduce(
            state: decideStep.state,
            intent: .decisionSubmitted(
                ApprovalOutcome(
                    approvalId: "apr-high",
                    decision: .approve,
                    acceptedByServer: true,
                    message: "Submitted"
                ),
                key: ApprovalDraftKey(approval: highRisk),
                connection: 0,
                attempt: 1
            )
        )
        let acceptedGeneration = acceptedStep.state.loadGeneration
        XCTAssertEqual(acceptedStep.effects, [.fetchApprovals(generation: acceptedGeneration)])
        let repeatDecision = InboxIntent.decide(approvalId: highRisk.id, decision: .deny, reason: "Changed")
        let stale = reducer.reduce(state: acceptedStep.state, intent: .loaded([highRisk, lowRisk], generation: acceptedGeneration))
        let retryLoad = reducer.reduce(state: stale.state, intent: .load).state
        let failedRefresh = reducer.reduce(state: retryLoad, intent: .loadFailed("Offline", generation: retryLoad.loadGeneration, unauthorized: false))
        for state in [decideStep.state, acceptedStep.state, stale.state, failedRefresh.state] {
            let repeated = reducer.reduce(state: state, intent: repeatDecision)
            XCTAssertTrue(repeated.effects.isEmpty)
            XCTAssertEqual(repeated.state, state)
        }

        let independent = reducer.reduce(
            state: stale.state,
            intent: .decide(approvalId: lowRisk.id, decision: .deny)
        )
        XCTAssertEqual(independent.effects, [.executeDecision(approval: lowRisk, decision: .deny, connection: 0, attempt: 2)])
        let refused = reducer.reduce(
            state: decideStep.state,
            intent: .decisionSubmitted(
                ApprovalOutcome(approvalId: highRisk.id, decision: .approve, acceptedByServer: false, refusalCode: "stale", message: "Stale"),
                key: ApprovalDraftKey(approval: highRisk),
                connection: 0,
                attempt: 1
            )
        )
        let refusedReload = reducer.reduce(state: refused.state, intent: .loaded([highRisk, lowRisk], generation: refused.state.loadGeneration))
        XCTAssertEqual(refusedReload.state.approvals.map(\.id), [highRisk.id, lowRisk.id])
        let failed = reducer.reduce(
            state: decideStep.state,
            intent: .decisionFailed(key: ApprovalDraftKey(approval: highRisk), message: "Offline", connection: 0, attempt: 1)
        )
        XCTAssertEqual(failed.state.decisionErrors[highRisk.id], "Offline")
        XCTAssertNil(failed.state.errorMessage)
        let listFailure = reducer.reduce(
            state: failed.state,
            intent: .loadFailed("HTTP 503", generation: failed.state.loadGeneration, unauthorized: false)
        )
        XCTAssertEqual(listFailure.state.errorMessage, "HTTP 503")
        XCTAssertEqual(listFailure.state.decisionErrors[highRisk.id], "Offline")
        let inFlight = reducer.reduce(state: failed.state, intent: .load).state
        let revoked = reducer.reduce(
            state: inFlight,
            intent: .loadFailed("Unauthorized", generation: inFlight.loadGeneration, unauthorized: true)
        )
        XCTAssertTrue(revoked.state.approvals.isEmpty)
        XCTAssertTrue(revoked.state.decisionErrors.isEmpty)
        XCTAssertEqual(revoked.effects, [.sessionUnauthorized])
        let scopeLost = reducer.reduce(state: inFlight, intent: .accessLost("mobile_scope_denied"))
        XCTAssertFalse(scopeLost.state.isLoading)
        XCTAssertTrue(scopeLost.state.approvals.isEmpty)
        XCTAssertTrue(scopeLost.state.pendingSubmissionIds.isEmpty)
        XCTAssertNil(scopeLost.state.selectedApprovalId)
        XCTAssertEqual(scopeLost.state.errorMessage, "mobile_scope_denied")
        XCTAssertTrue(scopeLost.effects.isEmpty)
        let restoredBeforeRevocation = reducer.reduce(
            state: scopeLost.state,
            intent: .loaded([highRisk], generation: inFlight.loadGeneration)
        )
        XCTAssertTrue(restoredBeforeRevocation.state.approvals.isEmpty)
        let reload = reducer.reduce(state: scopeLost.state, intent: .load).state
        let reauthorized = reducer.reduce(state: reload, intent: .loaded([highRisk], generation: reload.loadGeneration))
        XCTAssertEqual(reauthorized.state.approvals.map(\.id), [highRisk.id])
        XCTAssertNil(reauthorized.state.errorMessage)
        let switched = reducer.reduce(state: failed.state, intent: .resetForConnectionChange)
        XCTAssertTrue(switched.state.approvals.isEmpty)
        XCTAssertNil(switched.state.selectedApprovalId)
        let lateLoad = reducer.reduce(
            state: switched.state,
            intent: .loaded([highRisk], generation: failed.state.loadGeneration)
        )
        XCTAssertTrue(lateLoad.state.approvals.isEmpty)
        let retry = reducer.reduce(state: failed.state, intent: repeatDecision)
        XCTAssertEqual(retry.effects, [.executeDecision(approval: highRisk, decision: .deny, reason: "Changed", connection: 0, attempt: 2)])
        let nextLoad = reducer.reduce(state: retryLoad, intent: .load).state
        let refreshed = reducer.reduce(state: nextLoad, intent: .loaded([lowRisk], generation: nextLoad.loadGeneration))
        XCTAssertNil(refreshed.state.acceptedMessages[highRisk.id])
        XCTAssertEqual(refreshed.state.settledMessage(for: highRisk.id), "Submitted")
        XCTAssertTrue(reducer.reduce(state: refreshed.state, intent: repeatDecision).effects.isEmpty)
        let lateStale = reducer.reduce(state: refreshed.state, intent: .loaded([highRisk, lowRisk], generation: retryLoad.loadGeneration))
        XCTAssertTrue(lateStale.effects.isEmpty)
        XCTAssertEqual(lateStale.state.approvals.map(\.id), [lowRisk.id])
        XCTAssertTrue(reducer.reduce(state: lateStale.state, intent: repeatDecision).effects.isEmpty)
        let lateFailure = reducer.reduce(state: lateStale.state, intent: .loadFailed("Unauthorized", generation: retryLoad.loadGeneration, unauthorized: true))
        XCTAssertEqual(lateFailure.state, refreshed.state)
        XCTAssertTrue(lateFailure.effects.isEmpty)
        let reopenedLoad = reducer.reduce(state: refreshed.state, intent: .load).state
        let reopened = reducer.reduce(state: reopenedLoad, intent: .loaded([highRisk, lowRisk], generation: reopenedLoad.loadGeneration))
        XCTAssertNil(reopened.state.settledMessage(for: highRisk.id))
        XCTAssertEqual(reducer.reduce(state: reopened.state, intent: repeatDecision).effects, [.executeDecision(approval: highRisk, decision: .deny, reason: "Changed", connection: 0, attempt: 2)])
    }

    func testReadOnlyRefusalRevokesApprovalAccess() {
        XCTAssertTrue(DomainError.serverRefused(code: "mobile_readonly", message: "").revokesApprovalAccess)
        XCTAssertTrue(DomainError.approvalAccessCodes.contains("mobile_readonly"))
    }

    func testApprovalGateRevokesOnlyFromTheCurrentEpoch() {
        var gate = ApprovalAccessGate()
        let older = gate.begin()
        let newer = gate.begin()
        XCTAssertTrue(gate.revoke(older))
        XCTAssertFalse(gate.isCurrent(newer))
        XCTAssertFalse(gate.revoke(newer))
        let fresh = gate.begin()
        XCTAssertTrue(gate.isCurrent(fresh))
        gate.invalidate()
        XCTAssertFalse(gate.isCurrent(fresh))
        XCTAssertFalse(gate.revoke(fresh))
    }

    func testGlobalHaltReducerEnforcesTwoStepRelease() {
        let reducer = GlobalHaltReducer()
        let activeState = GlobalHaltState(
            estop: EstopState(active: true, estopEpoch: 4, reason: "Operator halt")
        )

        let premature = reducer.reduce(state: activeState, intent: .confirmRelease)
        XCTAssertTrue(premature.effects.isEmpty)
        XCTAssertNotNil(premature.state.errorMessage)

        let step1 = reducer.reduce(state: activeState, intent: .beginReleaseStep1)
        XCTAssertEqual(step1.state.releaseStep, .step1Review)

        let step2 = reducer.reduce(state: step1.state, intent: .advanceReleaseStep2)
        XCTAssertEqual(step2.state.releaseStep, .step2Biometric)

        let confirm = reducer.reduce(state: step2.state, intent: .confirmRelease)
        XCTAssertTrue(confirm.state.isSubmitting)
        XCTAssertEqual(confirm.effects, [.releaseEstop])

        let cleared = reducer.reduce(state: confirm.state, intent: .updated(.inactive))
        XCTAssertFalse(cleared.state.estop.active)
        XCTAssertEqual(cleared.state.releaseStep, .idle)
    }

    func testConnectionAndBotsAndProjectsReducers() {
        let connReducer = ConnectionReducer()
        let emptySubmit = connReducer.reduce(state: ConnectionState(), intent: .submitPairingURI("   "))
        XCTAssertNotNil(emptySubmit.state.errorMessage)
        XCTAssertTrue(emptySubmit.effects.isEmpty)

        let validSubmit = connReducer.reduce(
            state: ConnectionState(),
            intent: .submitPairingURI("agentflow://pair?host=https://desk.tail.ts.net&token=cds_abc")
        )
        XCTAssertFalse(validSubmit.state.isPairing)
        XCTAssertEqual(validSubmit.state.stage, .scanned)
        XCTAssertTrue(validSubmit.effects.isEmpty)
        XCTAssertEqual(validSubmit.state.pendingConfirmation?.rawURI, "agentflow://pair?host=https://desk.tail.ts.net&token=cds_abc")

        let existingProfile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk Primary",
            baseURL: URL(string: "https://desk.tail.ts.net")!
        )
        let seededState = ConnectionState(profiles: [existingProfile], activeProfileId: existingProfile.id)
        let deepLinkURI = "agentflow://pair?host=https://desk.tail.ts.net&token=cds_new_token"

        let deepLinkStep = connReducer.reduce(state: seededState, intent: .receiveDeepLinkURI(deepLinkURI))
        XCTAssertFalse(deepLinkStep.state.isPairing)
        XCTAssertEqual(deepLinkStep.state.stage, .scanned)
        XCTAssertTrue(deepLinkStep.effects.isEmpty)
        XCTAssertEqual(deepLinkStep.state.pendingConfirmation?.targetHost, "https://desk.tail.ts.net")
        XCTAssertEqual(deepLinkStep.state.pendingConfirmation?.transport, .tailscaleMagicDNS)
        XCTAssertEqual(deepLinkStep.state.pendingConfirmation?.willOverwriteExistingProfile, true)
        XCTAssertEqual(deepLinkStep.state.pendingConfirmation?.existingProfile, existingProfile)

        let cancelStep = connReducer.reduce(state: deepLinkStep.state, intent: .cancelPendingPairing)
        XCTAssertNil(cancelStep.state.pendingConfirmation)
        XCTAssertFalse(cancelStep.state.isPairing)
        XCTAssertTrue(cancelStep.effects.isEmpty)

        // The pairing exchange only runs after host check, scope and permissions, in order.
        let confirmStep = connReducer.reduce(state: deepLinkStep.state, intent: .confirmPendingPairing)
        XCTAssertEqual(confirmStep.state.stage, .hostCheck)
        XCTAssertFalse(confirmStep.state.isPairing)
        // Host check only reads the unauthenticated environment; no pairing exchange starts.
        XCTAssertEqual(confirmStep.effects.count, 1)
        if case .fetchHostEnvironment = confirmStep.effects.first {} else { XCTFail("expected an environment read, got \(confirmStep.effects)") }
        let prematureFinish = connReducer.reduce(state: confirmStep.state, intent: .finishPairing)
        XCTAssertTrue(prematureFinish.effects.isEmpty)
        let qrSummary = connReducer.reduce(state: confirmStep.state, intent: .hostCodeMatches)
        XCTAssertEqual(qrSummary.state.stage, .qrSummary)
        let scope = connReducer.reduce(state: qrSummary.state, intent: .qrSummaryConfirmed)
        XCTAssertEqual(scope.state.stage, .scope)
        let permissions = connReducer.reduce(state: scope.state, intent: .scopeAccepted)
        XCTAssertEqual(permissions.state.stage, .permissions)
        let finish = connReducer.reduce(state: permissions.state, intent: .finishPairing)
        XCTAssertTrue(finish.state.isPairing)
        XCTAssertEqual(finish.state.stage, .connecting)
        XCTAssertEqual(finish.effects, [.pairURI(deepLinkURI, attemptId: finish.state.pairingAttemptId)])

        let mismatch = connReducer.reduce(state: confirmStep.state, intent: .hostCodeMismatch)
        XCTAssertEqual(mismatch.state.stage, .failed(.codeMismatch))
        XCTAssertNil(mismatch.state.pendingConfirmation)

        let externalDeepLink = connReducer.reduce(
            state: seededState,
            intent: .receiveDeepLinkURI("agentflow://pair?host=https://evil.example&token=cds_hijack")
        )
        XCTAssertNil(externalDeepLink.state.pendingConfirmation)
        XCTAssertNotNil(externalDeepLink.state.errorMessage)
        XCTAssertTrue(externalDeepLink.effects.isEmpty)

        let botsReducer = BotsReducer()
        let bot = BotSummary(
            id: "bot-1",
            slug: "planner",
            displayName: "Planner",
            role: "pm",
            state: .working,
            cardState: .working,
            autonomyLevel: 2,
            policyEpoch: 3,
            pendingApprovals: 1,
            activeRunId: "run-99"
        )
        let botsLoaded = botsReducer.reduce(state: BotsState(), intent: .loaded([bot]))
        let selected = botsReducer.reduce(state: botsLoaded.state, intent: .selectBot("bot-1"))
        XCTAssertEqual(
            selected.effects,
            [.fetchBotDetail(botId: "bot-1"), .fetchWorkflowRuns(botId: "bot-1")]
        )

        let projectsReducer = ProjectsReducer()
        let project = ProjectSummary(
            id: "proj-1",
            name: "AgentFlow",
            path: "/repo",
            activeSessions: 2,
            needsYouCount: 1,
            cardState: .working
        )
        let projLoaded = projectsReducer.reduce(state: ProjectsState(), intent: .loaded([project]))
        XCTAssertEqual(projLoaded.state.selectedProjectId, "proj-1")
        XCTAssertEqual(projLoaded.effects, [.fetchIssues(projectId: "proj-1")])
    }

    func testConnectionReducerHaltsPollingOnUnauthorizedAndSchedulesPushOnPairingSucceeded() throws {
        let reducer = ConnectionReducer()
        let profile = RemoteHostProfile(
            id: "http://127.0.0.1:4317",
            label: "Local Desk",
            baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4317")),
            scope: .standard
        )

        let paired = reducer.reduce(state: ConnectionState(), intent: .pairingSucceeded(profile, attemptId: 0))
        XCTAssertFalse(paired.state.requiresRepair)
        XCTAssertTrue(paired.state.shouldPollInForeground)
        XCTAssertEqual(paired.effects, [.probeHealth(profile), .fetchDevices, .registerPendingPush])

        let unauthorized = reducer.reduce(state: paired.state, intent: .sessionUnauthorized)
        XCTAssertTrue(unauthorized.state.requiresRepair)
        XCTAssertFalse(unauthorized.state.shouldPollInForeground)
        XCTAssertNil(unauthorized.state.health)
        XCTAssertNotNil(unauthorized.state.errorMessage)

        let afterPublicHealth = reducer.reduce(
            state: unauthorized.state,
            intent: .healthChecked(ServerHealth(ok: true, name: "Desk", version: "0.7.12", uptimeSec: 30))
        )
        XCTAssertTrue(afterPublicHealth.state.requiresRepair)
        XCTAssertFalse(afterPublicHealth.state.shouldPollInForeground)
        XCTAssertEqual(afterPublicHealth.state.errorMessage, unauthorized.state.errorMessage)

        let repaired = reducer.reduce(state: unauthorized.state, intent: .pairingSucceeded(profile, attemptId: unauthorized.state.pairingAttemptId))
        XCTAssertEqual(repaired.state.pairedGeneration, unauthorized.state.pairedGeneration + 1)
        let stale = reducer.reduce(state: repaired.state, intent: .pairingSucceeded(profile, attemptId: unauthorized.state.pairingAttemptId))
        XCTAssertEqual(stale.state.pairedGeneration, repaired.state.pairedGeneration)
        XCTAssertFalse(repaired.state.requiresRepair)
        XCTAssertTrue(repaired.state.shouldPollInForeground)
    }

    @MainActor
    func testReadonlyProfileSkipsAutoBiometricKeyRegistration() {
        let currentDevice = PairedDevice(
            id: "dev-1",
            label: "iPhone",
            lastSeenAt: nil,
            isCurrent: true,
            scope: "mobile:readonly",
            biometricKeyRegistered: false
        )
        let directory = DeviceDirectory(devices: [currentDevice], push: ServerPushStatus(apns: true, fcm: false))

        XCTAssertFalse(
            AppStores.shouldAutoRegisterBiometricKey(
                scope: .readonly,
                existingPublicKey: "base64-spki",
                directory: directory
            )
        )
        XCTAssertTrue(
            AppStores.shouldAutoRegisterBiometricKey(
                scope: .standard,
                existingPublicKey: "base64-spki",
                directory: directory
            )
        )
        XCTAssertFalse(
            AppStores.shouldAutoRegisterBiometricKey(
                scope: .standard,
                existingPublicKey: nil,
                directory: directory
            )
        )
    }

    func testQrScannerGateRearmsAfterInvalidScanAndSuppressesImmediateDuplicate() {
        var gate = QrScannerGate(rearmDelay: 0.5, duplicateSuppressionInterval: 1.5)
        let t0 = Date(timeIntervalSince1970: 1_764_115_200)

        XCTAssertTrue(gate.shouldDeliver("invalid-qr", at: t0))
        XCTAssertFalse(gate.shouldDeliver("valid-qr", at: t0.addingTimeInterval(0.1)))

        gate.markRejected("invalid-qr", at: t0)
        gate.rearm()

        XCTAssertFalse(gate.shouldDeliver("invalid-qr", at: t0.addingTimeInterval(0.6)))
        XCTAssertTrue(gate.shouldDeliver("agentflow://pair?host=http://127.0.0.1:4317&token=cds_ok", at: t0.addingTimeInterval(0.6)))

        gate.rearm()
        XCTAssertTrue(gate.shouldDeliver("invalid-qr", at: t0.addingTimeInterval(2.0)))
    }

    @MainActor
    func testBotLiveStreamViewModelReconnectsOnForegroundResume() async throws {
        let streamClient = RecordingAgUiStreamClient()
        let tokenStore = InMemoryTestTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore)
        let profile = RemoteHostProfile(
            id: "http://127.0.0.1:4317",
            label: "Local Desk",
            baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4317"))
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_tok")
        _ = try await profileStore.selectProfile(id: profile.id)

        let vm = BotLiveStreamViewModel(client: streamClient, profileStore: profileStore)
        vm.connect(botId: "bot-1", runId: "run-1")
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertEqual(streamClient.streamURLs.count, 1)

        vm.reconnect()
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertEqual(streamClient.streamURLs.count, 2)
        XCTAssertEqual(streamClient.streamURLs.last?.absoluteString, "http://127.0.0.1:4317/api/ag-ui/bots/bot-1/stream?runId=run-1")
        vm.disconnect()
    }

    func testProjectSessionReducerOpenSendAndErrorTransitions() {
        let reducer = ProjectSessionReducer()
        let cached = ProjectSessionSummary(
            id: "sess-1",
            projectId: "proj-desk",
            title: "하잉",
            status: "idle"
        )
        let opened = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-1", projectName: "agentflow-desk", cachedSession: cached)
        )
        XCTAssertTrue(opened.state.isLoading)
        XCTAssertTrue(opened.state.isFetching)
        XCTAssertEqual(opened.state.loadGeneration, 1)
        XCTAssertEqual(opened.state.session?.title, "하잉")
        XCTAssertEqual(opened.effects, [.cancelPendingStopSubagents, .fetchSession(sessionId: "sess-1", generation: 1)])

        let detail = ProjectSessionDetail(
            session: cached,
            messages: [
                ProjectSessionMessage(id: "m1", role: .user, content: "하잉"),
                ProjectSessionMessage(id: "m2", role: .assistant, content: "안녕하세요")
            ]
        )
        let loaded = reducer.reduce(state: opened.state, intent: .loaded(detail, generation: 1))
        XCTAssertFalse(loaded.state.isLoading)
        XCTAssertFalse(loaded.state.isFetching)
        XCTAssertEqual(loaded.state.messages.count, 2)

        let edited = reducer.reduce(state: loaded.state, intent: .updateComposer("  다음 작업  "))
        let sending = reducer.reduce(state: edited.state, intent: .sendMessage)
        XCTAssertTrue(sending.state.isSending)
        XCTAssertEqual(sending.state.activeSendToken, 1)
        guard sending.effects.count == 1,
              case .postMessage(let sendSessionId, let sendText, let sendToken, let sendModel, let sendAttachments, let sendClientMessageId)? = sending.effects.first else {
            return XCTFail("Expected single postMessage effect")
        }
        XCTAssertEqual(sendSessionId, "sess-1")
        XCTAssertEqual(sendText, "다음 작업")
        XCTAssertEqual(sendToken, 1)
        XCTAssertNil(sendModel)
        XCTAssertTrue(sendAttachments.isEmpty)
        XCTAssertFalse(sendClientMessageId.isEmpty)

        let sent = reducer.reduce(state: sending.state, intent: .messageSent(sessionId: "sess-1", sentText: "다음 작업", sendToken: 1))
        XCTAssertFalse(sent.state.isSending)
        XCTAssertNil(sent.state.activeSendToken)
        XCTAssertTrue(sent.state.isFetching)
        XCTAssertEqual(sent.state.loadGeneration, 2)
        XCTAssertEqual(sent.state.composerText, "")
        XCTAssertEqual(sent.effects, [.fetchSession(sessionId: "sess-1", generation: 2)])

        let failed = reducer.reduce(state: sending.state, intent: .sendFailed(sessionId: "sess-1", message: "전송 오류", sendToken: 1))
        XCTAssertFalse(failed.state.isSending)
        XCTAssertNil(failed.state.activeSendToken)
        XCTAssertEqual(failed.state.errorMessage, "전송 오류")
    }

    func testProjectSessionDraftPreservationAndLinkedAfCardStatePreservation() {
        let reducer = ProjectSessionReducer()
        let cached = ProjectSessionSummary(
            id: "sess-1",
            projectId: "proj-desk",
            title: "연결 대화",
            status: "running",
            afRun: "run_42",
            linkedCardState: .working
        )
        let opened = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-1", projectName: "agentflow-desk", cachedSession: cached)
        )
        let detailWithoutAf = ProjectSessionDetail(
            session: ProjectSessionSummary(
                id: "sess-1",
                projectId: "proj-desk",
                title: "연결 대화",
                status: "running",
                afRun: "run_42"
            ),
            messages: []
        )
        let loaded = reducer.reduce(state: opened.state, intent: .loaded(detailWithoutAf, generation: 1))
        XCTAssertEqual(loaded.state.session?.linkedCardState, .working)

        let draft = reducer.reduce(state: loaded.state, intent: .updateComposer("첫 메시지"))
        let sending = reducer.reduce(state: draft.state, intent: .sendMessage)
        let editedWhileWaiting = reducer.reduce(state: sending.state, intent: .updateComposer("기다리며 쓴 다음 초안"))
        let sentSameSession = reducer.reduce(
            state: editedWhileWaiting.state,
            intent: .messageSent(sessionId: "sess-1", sentText: "첫 메시지", sendToken: 1)
        )
        XCTAssertFalse(sentSameSession.state.isSending)
        XCTAssertEqual(sentSameSession.state.composerText, "기다리며 쓴 다음 초안")

        let switched = reducer.reduce(
            state: sending.state,
            intent: .open(sessionId: "sess-2", projectName: "agentflow-desk", cachedSession: nil)
        )
        let typedInOtherSession = reducer.reduce(state: switched.state, intent: .updateComposer("세션2 초안"))
        let staleSent = reducer.reduce(
            state: typedInOtherSession.state,
            intent: .messageSent(sessionId: "sess-1", sentText: "첫 메시지", sendToken: 1)
        )
        XCTAssertEqual(staleSent.state.sessionId, "sess-2")
        XCTAssertEqual(staleSent.state.composerText, "세션2 초안")
        XCTAssertTrue(staleSent.effects.isEmpty)
    }

    func testProjectSessionConcurrentSendRaceAcrossSessionSwitchABAGuardsSecondSend() {
        let reducer = ProjectSessionReducer()
        let openA1 = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-A", projectName: "proj", cachedSession: nil)
        )
        let draftA1 = reducer.reduce(state: openA1.state, intent: .updateComposer("hi"))
        let sendA1 = reducer.reduce(state: draftA1.state, intent: .sendMessage)
        XCTAssertEqual(sendA1.state.activeSendToken, 1)
        XCTAssertTrue(sendA1.state.isSending)

        let switchB = reducer.reduce(
            state: sendA1.state,
            intent: .open(sessionId: "sess-B", projectName: "proj", cachedSession: nil)
        )
        XCTAssertFalse(switchB.state.isSending)
        XCTAssertNil(switchB.state.activeSendToken)

        let switchA2 = reducer.reduce(
            state: switchB.state,
            intent: .open(sessionId: "sess-A", projectName: "proj", cachedSession: nil)
        )
        let draftA2 = reducer.reduce(state: switchA2.state, intent: .updateComposer("hi"))
        let sendA2 = reducer.reduce(state: draftA2.state, intent: .sendMessage)
        XCTAssertEqual(sendA2.state.activeSendToken, 2)
        XCTAssertTrue(sendA2.state.isSending)

        let staleFailure = reducer.reduce(
            state: sendA2.state,
            intent: .sendFailed(sessionId: "sess-A", message: "old error", sendToken: 1)
        )
        XCTAssertTrue(staleFailure.state.isSending)
        XCTAssertNil(staleFailure.state.errorMessage)

        let staleCompletion = reducer.reduce(
            state: staleFailure.state,
            intent: .messageSent(sessionId: "sess-A", sentText: "hi", sendToken: 1)
        )
        XCTAssertTrue(staleCompletion.state.isSending)
        XCTAssertEqual(staleCompletion.state.composerText, "hi")
        XCTAssertTrue(staleCompletion.effects.isEmpty)

        let currentCompletion = reducer.reduce(
            state: staleCompletion.state,
            intent: .messageSent(sessionId: "sess-A", sentText: "hi", sendToken: 2)
        )
        XCTAssertFalse(currentCompletion.state.isSending)
        XCTAssertNil(currentCompletion.state.activeSendToken)
        XCTAssertEqual(currentCompletion.state.composerText, "")
    }

    func testProjectSessionRefreshDeduplicatesOverlappingFetchAndIgnoresStaleGeneration() {
        let reducer = ProjectSessionReducer()
        let session = ProjectSessionSummary(id: "sess-1", projectId: "proj", title: "대화", status: "idle")
        let opened = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-1", projectName: "proj", cachedSession: session)
        )
        XCTAssertTrue(opened.state.isFetching)
        XCTAssertEqual(opened.state.loadGeneration, 1)

        let overlappingRefresh = reducer.reduce(state: opened.state, intent: .refresh)
        XCTAssertTrue(overlappingRefresh.effects.isEmpty)
        XCTAssertEqual(overlappingRefresh.state.loadGeneration, 1)

        let initialLoaded = reducer.reduce(
            state: overlappingRefresh.state,
            intent: .loaded(
                ProjectSessionDetail(
                    session: session,
                    messages: [ProjectSessionMessage(id: "m1", role: .user, content: "first")]
                ),
                generation: 1
            )
        )
        XCTAssertFalse(initialLoaded.state.isFetching)

        let refresh2 = reducer.reduce(state: initialLoaded.state, intent: .refresh)
        XCTAssertTrue(refresh2.state.isFetching)
        XCTAssertEqual(refresh2.state.loadGeneration, 2)
        XCTAssertEqual(refresh2.effects, [.fetchSession(sessionId: "sess-1", generation: 2)])

        let draft = reducer.reduce(state: refresh2.state, intent: .updateComposer("new message"))
        let sending = reducer.reduce(state: draft.state, intent: .sendMessage)
        let sent = reducer.reduce(
            state: sending.state,
            intent: .messageSent(sessionId: "sess-1", sentText: "new message", sendToken: 1)
        )
        XCTAssertEqual(sent.state.loadGeneration, 3)
        XCTAssertTrue(sent.state.isFetching)

        let staleDetail = ProjectSessionDetail(
            session: session,
            messages: [ProjectSessionMessage(id: "m-old", role: .assistant, content: "stale")]
        )
        let ignoredStale = reducer.reduce(state: sent.state, intent: .loaded(staleDetail, generation: 2))
        XCTAssertTrue(ignoredStale.state.isFetching)
        XCTAssertEqual(ignoredStale.state.messages.map(\.id), ["m1"])

        let ignoredStaleFailure = reducer.reduce(
            state: ignoredStale.state,
            intent: .loadFailed("stale failure", generation: 2)
        )
        XCTAssertTrue(ignoredStaleFailure.state.isFetching)
        XCTAssertNil(ignoredStaleFailure.state.errorMessage)

        let freshDetail = ProjectSessionDetail(
            session: session,
            messages: [
                ProjectSessionMessage(id: "m1", role: .user, content: "first"),
                ProjectSessionMessage(id: "m2", role: .user, content: "new message")
            ]
        )
        let appliedFresh = reducer.reduce(state: ignoredStaleFailure.state, intent: .loaded(freshDetail, generation: 3))
        XCTAssertFalse(appliedFresh.state.isFetching)
        XCTAssertFalse(appliedFresh.state.isLoading)
        XCTAssertEqual(appliedFresh.state.messages.map(\.id), ["m1", "m2"])
    }

    func testProjectSessionQueuedMessageDoubleTapAndFailurePreservation() {
        let reducer = ProjectSessionReducer()
        let queued = QueuedSessionMessage(id: "turn-q1", sessionId: "sess-1", text: "먼저 처리해 줘", sender: "user")
        var state = ProjectSessionState(sessionId: "sess-1")
        state.queuedMessages = [queued]

        let first = reducer.reduce(state: state, intent: .sendQueuedMessageNow(messageId: "turn-q1"))
        XCTAssertEqual(first.effects, [.postSendQueuedNow(sessionId: "sess-1", messageId: "turn-q1")])
        let second = reducer.reduce(state: first.state, intent: .sendQueuedMessageNow(messageId: "turn-q1"))
        XCTAssertTrue(second.effects.isEmpty)

        state = reducer.reduce(
            state: first.state,
            intent: .queuedMessageActionFailed(sessionId: "sess-1", messageId: "turn-q1", code: nil, message: "이미 전송됨")
        ).state
        XCTAssertEqual(state.queuedMessages, [queued])
        XCTAssertNil(state.queueActionMessageId)
        XCTAssertEqual(state.queueNotice, "이미 전송됨")
    }

    func testNotificationsReducerDismissLockAndFailurePreservation() {
        let reducer = NotificationsReducer()
        let item = NotificationItem(id: "inb-1", title: "실패 알림", kind: .blocked, isError: true, createdAt: nil)
        let firstDismiss = reducer.reduce(state: NotificationsState(items: [item]), intent: .dismiss("inb-1"))
        XCTAssertEqual(firstDismiss.effects, [.dismissNotification(id: "inb-1")])
        XCTAssertEqual(firstDismiss.state.dismissingIds, ["inb-1"])
        XCTAssertTrue(reducer.reduce(state: firstDismiss.state, intent: .dismiss("inb-1")).effects.isEmpty)
        XCTAssertTrue(reducer.reduce(state: firstDismiss.state, intent: .resolve("inb-1")).effects.isEmpty)
        XCTAssertTrue(reducer.reduce(state: firstDismiss.state, intent: .retry("inb-1")).effects.isEmpty)

        let dismissFailed = reducer.reduce(
            state: firstDismiss.state,
            intent: .dismissFailed(id: "inb-1", message: "권한 없음")
        ).state
        XCTAssertEqual(dismissFailed.items, [item])
        XCTAssertTrue(dismissFailed.dismissingIds.isEmpty)
        XCTAssertEqual(dismissFailed.dismissNotice, "권한 없음")

        let firstResolve = reducer.reduce(state: dismissFailed, intent: .resolve("inb-1"))
        XCTAssertEqual(firstResolve.effects, [.resolveNotification(id: "inb-1")])
        XCTAssertEqual(firstResolve.state.mutatingIds, ["inb-1"])
        XCTAssertTrue(reducer.reduce(state: firstResolve.state, intent: .resolve("inb-1")).effects.isEmpty)
        XCTAssertTrue(reducer.reduce(state: firstResolve.state, intent: .retry("inb-1")).effects.isEmpty)
        XCTAssertTrue(reducer.reduce(state: firstResolve.state, intent: .dismiss("inb-1")).effects.isEmpty)

        let resolveFailed = reducer.reduce(
            state: firstResolve.state,
            intent: .actionFailed(id: "inb-1", message: "해결 실패")
        ).state
        XCTAssertEqual(resolveFailed.items, [item])
        XCTAssertTrue(resolveFailed.mutatingIds.isEmpty)
        XCTAssertEqual(resolveFailed.actionError, "해결 실패")

        let firstRetry = reducer.reduce(state: resolveFailed, intent: .retry("inb-1"))
        XCTAssertEqual(firstRetry.effects, [.retryNotification(id: "inb-1")])
        XCTAssertEqual(firstRetry.state.mutatingIds, ["inb-1"])
        XCTAssertTrue(reducer.reduce(state: firstRetry.state, intent: .retry("inb-1")).effects.isEmpty)
        XCTAssertTrue(reducer.reduce(state: firstRetry.state, intent: .resolve("inb-1")).effects.isEmpty)
        XCTAssertTrue(reducer.reduce(state: firstRetry.state, intent: .dismiss("inb-1")).effects.isEmpty)

        let reloadedEmpty = reducer.reduce(state: firstRetry.state, intent: .loaded([])).state
        XCTAssertTrue(reloadedEmpty.mutatingIds.isEmpty)
        XCTAssertTrue(reloadedEmpty.dismissingIds.isEmpty)
    }

    func testNotificationsProtectionAndOfflineMutationGate() {
        let wreqItem = NotificationItem(id: "wreq-123", title: "작업 요청", kind: .info, isError: false, createdAt: nil)
        let afItem = NotificationItem(id: "af:run-1", title: "AF 항목", kind: .info, isError: false, createdAt: nil)
        let standardItem = NotificationItem(id: "inb-42", title: "일반 알림", kind: .info, isError: false, createdAt: nil)
        XCTAssertTrue(wreqItem.isProtectedForSift)
        XCTAssertTrue(afItem.isProtectedForSift)
        XCTAssertFalse(standardItem.isProtectedForSift)

        XCTAssertFalse(NotificationsView.canRunMutationAction(canMutate: true, isOffline: true, isMutating: false))
        XCTAssertFalse(NotificationsView.canRunDismissAction(canDismiss: true, isOffline: true, isMutating: false))
        XCTAssertTrue(NotificationsView.canRunMutationAction(canMutate: true, isOffline: false, isMutating: false))
        XCTAssertTrue(NotificationsView.canRunDismissAction(canDismiss: true, isOffline: false, isMutating: false))
        XCTAssertNotNil(
            NotificationsView.effectiveBlockedReason(
                canMutate: true,
                isOffline: true,
                mutationBlockedReason: nil
            )
        )
        XCTAssertNil(
            NotificationsView.effectiveBlockedReason(
                canMutate: true,
                isOffline: false,
                mutationBlockedReason: nil
            )
        )
    }

    func testRoomReducerUpdateMembersSendsTurnSeqAndPreservesCoordinator() {
        let reducer = RoomDetailReducer()
        let room = RoomSummary(
            id: "room-1",
            name: "회의실",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 4,
            coordinatorBotId: "bot-2",
            turnSeq: 7,
            members: ["bot-1", "bot-2"]
        )
        let initial = RoomDetailState(roomId: "room-1", room: room)
        let request = UUID()
        let pending = reducer.reduce(state: initial, intent: .readMembers(roomId: room.id, request: request))
        XCTAssertEqual(pending.effects, [.fetchMembers(roomId: room.id, request: request)])
        let loading = reducer.reduce(state: pending.state, intent: .loaded(room))
        XCTAssertNil(loading.state.memberRead?.source)
        let state = reducer.reduce(state: loading.state, intent: .receivedMembers(request: request, room: room)).state
        let kept = reducer.reduce(
            state: state,
            intent: .updateMembers(name: "새 이름", botIds: ["bot-1", "bot-2"], mode: "coordinator", request: request)
        )
        XCTAssertEqual(
            kept.effects,
            [.patchRoom(request: request, source: room, name: "새 이름", botIds: nil, mode: nil, coordinatorBotId: nil)]
        )

        let replaced = reducer.reduce(
            state: state,
            intent: .updateMembers(name: "새 이름", botIds: ["bot-1", "bot-3"], mode: "coordinator", request: request)
        )
        XCTAssertEqual(
            replaced.effects,
            [.patchRoom(request: request, source: room, name: "새 이름", botIds: ["bot-1", "bot-3"], mode: nil, coordinatorBotId: "bot-1")]
        )

        let realtimeBumpedRoom = RoomSummary(
            id: "room-1",
            name: "회의실",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 4,
            coordinatorBotId: "bot-2",
            turnSeq: 12,
            members: ["bot-1", "bot-2"]
        )
        let otherDevice = RoomSummary(
            id: room.id, name: realtimeBumpedRoom.name, mode: "coordinator", state: "IDLE",
            memberCount: 3, maxHops: 4, coordinatorBotId: "bot-2", turnSeq: 12,
            members: ["bot-1", "bot-2", "bot-3"]
        )
        let received = reducer.reduce(state: kept.state, intent: .loaded(otherDevice))
        let delayed = reducer.reduce(state: received.state, intent: .roomUpdated(realtimeBumpedRoom, request: request))
        XCTAssertEqual(delayed.state.room?.members, otherDevice.members)
        XCTAssertFalse(delayed.state.isUpdatingMembers)
        XCTAssertEqual(delayed.effects, [.fetchRoom(roomId: room.id)])
        let conflict = reducer.reduce(state: kept.state, intent: .updateFailed("다시 확인", request: request, conflict: true))
        XCTAssertTrue(conflict.state.needsMemberRefresh)
        XCTAssertEqual(conflict.effects, [.fetchRoom(roomId: room.id)])
        let fresh = reducer.reduce(state: conflict.state, intent: .loaded(otherDevice))
        XCTAssertFalse(fresh.state.needsMemberRefresh)
        let reopenedAfterConflict = reducer.reduce(state: fresh.state, intent: .readMembers(roomId: room.id, request: UUID()))
        XCTAssertNil(reopenedAfterConflict.state.memberSaveError)
        for original in [room, realtimeBumpedRoom] {
            let begin = reducer.reduce(
                state: RoomDetailState(roomId: room.id, room: original),
                intent: .readMembers(roomId: room.id, request: request)
            )
            let ready = reducer.reduce(state: begin.state, intent: .receivedMembers(request: request, room: original))
            let changed = reducer.reduce(state: ready.state, intent: .loaded(otherDevice))
            let stale = reducer.reduce(
                state: changed.state,
                intent: .updateMembers(name: "옛 초안", botIds: ["bot-1", "bot-2"], mode: "coordinator", request: request)
            )
            XCTAssertEqual(stale.effects, [.fetchRoom(roomId: room.id)])
            XCTAssertNotNil(stale.state.memberSaveError)
            XCTAssertEqual(stale.state.room?.members, otherDevice.members)
        }
        let dismissed = reducer.reduce(state: replaced.state, intent: .closeMembers(request: request))
        XCTAssertTrue(dismissed.state.canReplaceMembers(request: request, snapshot: room))
        let elsewhere = reducer.reduce(state: dismissed.state, intent: .open(roomId: "room-2"))
        XCTAssertTrue(elsewhere.state.canReplaceMembers(request: request, snapshot: room))
        let extra = RoomSummary(
            id: room.id, name: room.name, mode: room.mode, state: "IDLE",
            memberCount: 3, maxHops: 4, coordinatorBotId: "bot-2", turnSeq: room.turnSeq,
            members: room.members + ["bot-4"]
        )
        let card = reducer.reduce(
            state: elsewhere.state,
            intent: .ownerCardCommitted(cardId: "approval", result: RoomCardCommitResult(room: extra))
        )
        XCTAssertEqual(card.state.room, elsewhere.state.room)
        XCTAssertFalse(card.state.canReplaceMembers(request: request, snapshot: room))
        let closedConflict = reducer.reduce(state: dismissed.state, intent: .updateFailed("다시 확인", request: request, conflict: true))
        XCTAssertTrue(closedConflict.state.needsMemberRefresh)
        XCTAssertEqual(closedConflict.effects, [.fetchRoom(roomId: room.id)])
        let listed = reducer.reduce(state: elsewhere.state, intent: .observedRooms([extra]))
        let staleList = reducer.reduce(state: listed.state, intent: .observedRooms([room]))
        XCTAssertFalse(staleList.state.canReplaceMembers(request: request, snapshot: room))
        let unchanged = reducer.reduce(state: elsewhere.state, intent: .observedRooms([room]))
        XCTAssertTrue(unchanged.state.canReplaceMembers(request: request, snapshot: room))
        let older = extra.applying(RoomSummaryPatch(roomId: room.id, turnSeq: room.turnSeq - 1))
        let ignoredList = reducer.reduce(state: elsewhere.state, intent: .observedRooms([older]))
        XCTAssertTrue(ignoredList.state.canReplaceMembers(request: request, snapshot: room))
        let observedLater = reducer.reduce(state: dismissed.state, intent: .observedRooms([otherDevice]))
        let overtaken = reducer.reduce(state: observedLater.state, intent: .roomUpdated(realtimeBumpedRoom, request: request))
        XCTAssertEqual(overtaken.state.room, dismissed.state.room)
        XCTAssertEqual(overtaken.effects, [.fetchRoom(roomId: room.id)])
        XCTAssertTrue(overtaken.state.needsMemberRefresh)
        let confirmed = reducer.reduce(state: dismissed.state, intent: .roomUpdated(otherDevice, request: request))
        XCTAssertEqual(confirmed.state.room?.members, otherDevice.members)
        XCTAssertNil(confirmed.state.memberRead)
        XCTAssertTrue(confirmed.effects.isEmpty)
        let observed = reducer.reduce(state: dismissed.state, intent: .loaded(otherDevice))
        let rewound = reducer.reduce(state: observed.state, intent: .roomStopped(room))
        XCTAssertFalse(rewound.state.canReplaceMembers(request: request, snapshot: room))
        let left = reducer.reduce(state: kept.state, intent: .open(roomId: "room-2"))
        let returned = reducer.reduce(state: left.state, intent: .open(roomId: room.id))
        let current = reducer.reduce(state: returned.state, intent: .loaded(otherDevice))
        let late = reducer.reduce(state: current.state, intent: .roomUpdated(realtimeBumpedRoom, request: request))
        XCTAssertEqual(late.state.room, current.state.room)
        XCTAssertEqual(late.state.memberSaveRevision, current.state.memberSaveRevision)
        XCTAssertFalse(late.state.isUpdatingMembers)
        XCTAssertTrue(late.state.memberSaves.isEmpty)
        XCTAssertEqual(late.effects, [.fetchRoom(roomId: room.id)])
        let retry = UUID()
        let opening = reducer.reduce(state: current.state, intent: .readMembers(roomId: room.id, request: retry))
        let reopenedDuringSave = reducer.reduce(state: opening.state, intent: .receivedMembers(request: retry, room: otherDevice))
        let earlier = realtimeBumpedRoom.applying(RoomSummaryPatch(roomId: room.id, turnSeq: otherDevice.turnSeq - 1))
        let olderSuccess = reducer.reduce(state: reopenedDuringSave.state, intent: .roomUpdated(earlier, request: request))
        XCTAssertEqual(olderSuccess.state.memberRead, reopenedDuringSave.state.memberRead)
        XCTAssertFalse(olderSuccess.state.needsMemberRefresh)
        XCTAssertEqual(olderSuccess.state.room?.members, otherDevice.members)
        let oldFailure = reducer.reduce(state: reopenedDuringSave.state, intent: .updateFailed("지난 저장", request: request, conflict: true))
        XCTAssertFalse(oldFailure.state.isUpdatingMembers)
        XCTAssertNil(oldFailure.state.memberSaveError)
        XCTAssertNil(oldFailure.state.errorMessage)
        XCTAssertEqual(oldFailure.state.memberRead, reopenedDuringSave.state.memberRead)
        XCTAssertEqual(oldFailure.state.memberSaveRevision, reopenedDuringSave.state.memberSaveRevision)
        XCTAssertEqual(oldFailure.effects, [.fetchRoom(roomId: room.id)])
        let offline = reducer.reduce(state: oldFailure.state, intent: .loadFailed("연결 끊김", roomId: room.id))
        XCTAssertFalse(offline.state.needsMemberRefresh)
        let afterRetry = reducer.reduce(
            state: offline.state,
            intent: .updateMembers(name: "최신 초안", botIds: otherDevice.members, mode: otherDevice.mode, request: retry)
        )
        XCTAssertTrue(afterRetry.state.canReplaceMembers(request: retry, snapshot: otherDevice))
        let failed = reducer.reduce(state: pending.state, intent: .receivedMembers(request: request, room: nil))
        XCTAssertEqual(failed.state.memberRead?.failed, true)
        let reopened = reducer.reduce(state: failed.state, intent: .readMembers(roomId: room.id, request: retry))
        let ignored = reducer.reduce(state: reopened.state, intent: .receivedMembers(request: request, room: room))
        XCTAssertNil(ignored.state.memberRead?.source)
        let closed = reducer.reduce(state: reopened.state, intent: .closeMembers(request: retry))
        let cancelled = reducer.reduce(state: closed.state, intent: .receivedMembers(request: retry, room: otherDevice))
        XCTAssertEqual(cancelled.state, closed.state)
        let racing = reducer.reduce(state: reopened.state, intent: .loaded(otherDevice))
        let stopped = reducer.reduce(state: racing.state, intent: .roomStopped(room))
        let intermediate = RoomSummary(
            id: room.id, name: room.name, mode: room.mode, state: "IDLE",
            memberCount: 2, maxHops: 4, coordinatorBotId: "bot-2", turnSeq: 8, members: room.members
        )
        let outOfOrder = reducer.reduce(state: stopped.state, intent: .receivedMembers(request: retry, room: intermediate))
        XCTAssertNil(outOfOrder.state.memberRead?.source)
        XCTAssertEqual(outOfOrder.state.room?.turnSeq, otherDevice.turnSeq)
        let listedDuringRead = reducer.reduce(state: reopened.state, intent: .observedRooms([otherDevice]))
        let lower = reducer.reduce(state: listedDuringRead.state, intent: .receivedMembers(request: retry, room: intermediate))
        XCTAssertNil(lower.state.memberRead?.source)
        let same = reducer.reduce(state: listedDuringRead.state, intent: .receivedMembers(request: retry, room: otherDevice))
        XCTAssertEqual(same.state.memberRead?.source, otherDevice)
        let staleRead = reducer.reduce(state: racing.state, intent: .receivedMembers(request: retry, room: realtimeBumpedRoom))
        XCTAssertEqual(staleRead.state.room?.members, otherDevice.members)
        XCTAssertNil(staleRead.state.memberRead?.source)
        let latest = reducer.reduce(state: reopened.state, intent: .receivedMembers(request: retry, room: otherDevice))
        XCTAssertEqual(latest.state.memberRead?.source, otherDevice)
        let valid = reducer.reduce(
            state: latest.state,
            intent: .updateMembers(name: nil, botIds: ["bot-1", "bot-2"], mode: "coordinator", request: retry)
        )
        XCTAssertEqual(valid.effects, [.patchRoom(request: retry, source: otherDevice, name: nil, botIds: ["bot-1", "bot-2"], mode: nil, coordinatorBotId: "bot-2")])
        let superseded = reducer.reduce(state: valid.state, intent: .updateFailed("늦은 응답", request: request, conflict: true))
        XCTAssertEqual(superseded.state, valid.state)
    }

    func testEditRoomMembersPreservesExistingMembersWhileFilteringNewCandidates() {
        let existingScheduleBot = BotSummary(
            id: "bot-sched-existing",
            slug: "schedule-existing",
            displayName: "기존 예약 봇",
            role: "schedule_only",
            state: .idle,
            cardState: .idle,
            autonomyLevel: 0,
            policyEpoch: 1,
            pendingApprovals: 0
        )
        let newScheduleBot = BotSummary(
            id: "bot-sched-new",
            slug: "cron-new",
            displayName: "새 예약 봇",
            role: "cron",
            state: .idle,
            cardState: .idle,
            autonomyLevel: 0,
            policyEpoch: 1,
            pendingApprovals: 0
        )
        let regularBotA = BotSummary(
            id: "bot-a",
            slug: "alpha",
            displayName: "알파",
            role: "ops",
            state: .idle,
            cardState: .idle,
            autonomyLevel: 0,
            policyEpoch: 1,
            pendingApprovals: 0
        )
        let regularBotB = BotSummary(
            id: "bot-b",
            slug: "beta",
            displayName: "베타",
            role: "ops",
            state: .idle,
            cardState: .idle,
            autonomyLevel: 0,
            policyEpoch: 1,
            pendingApprovals: 0
        )
        let room = RoomSummary(
            id: "room-edit",
            name: "기존 그룹",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 4,
            coordinatorBotId: "bot-a",
            turnSeq: 5,
            members: ["bot-a", "bot-sched-existing"]
        )
        let initialIds = EditRoomMembersSheetView.initialMemberIds(for: room)
        XCTAssertEqual(initialIds, ["bot-a", "bot-sched-existing"])
        let changed = RoomSummary(
            id: room.id, name: room.name, mode: room.mode, state: room.state, memberCount: 2,
            maxHops: room.maxHops, coordinatorBotId: room.coordinatorBotId, turnSeq: room.turnSeq,
            members: ["bot-a", "bot-b"]
        )
        XCTAssertFalse(EditRoomMembersSheetView.changedSinceOpening(room, live: room))
        XCTAssertTrue(EditRoomMembersSheetView.changedSinceOpening(room, live: changed))

        let selectable = EditRoomMembersSheetView.selectableBots(
            from: [existingScheduleBot, newScheduleBot, regularBotA, regularBotB],
            preservingMemberIds: Set(initialIds)
        )
        XCTAssertEqual(selectable.map(\.id), ["bot-sched-existing", "bot-a", "bot-b"])
    }

    func testSideChatCapabilityNestingAndStaleCompletionGuards() {
        let normalSession = ProjectSessionSummary(
            id: "sess-1",
            projectId: "proj-1",
            title: "일반 대화",
            status: "idle",
            provider: "claude",
            isSideChat: false
        )
        let nestedSideChat = ProjectSessionSummary(
            id: "sess-side",
            projectId: "proj-1",
            title: "곁가지 대화",
            status: "idle",
            provider: "claude",
            isSideChat: true
        )
        let supportedCaps = PhaseBServerCapabilities.resolve(
            schema: 1,
            items: [PhaseBCapabilityContract.sessionsSideChat: .available]
        )
        let disabledCaps = PhaseBServerCapabilities.resolve(
            schema: 1,
            items: [PhaseBCapabilityContract.sessionsSideChat: .unavailable(reason: "disabled")]
        )
        let missingKeyCaps = PhaseBServerCapabilities.resolve(schema: 1, items: [:])
        let unknownSchemaCaps = PhaseBServerCapabilities.resolve(
            schema: 2,
            items: [PhaseBCapabilityContract.sessionsSideChat: .available]
        )

        let readOnlyProviders = ProviderDirectory([
            ProviderEntry(id: .claude, displayName: "Claude", supportsReadOnly: true),
            ProviderEntry(id: .codex, displayName: "Codex", supportsReadOnly: true),
            ProviderEntry(id: .agy, displayName: "Antigravity", supportsReadOnly: true),
        ])
        let writeOnlyProviders = ProviderDirectory([
            ProviderEntry(id: .claude, displayName: "Claude", supportsReadOnly: false),
            ProviderEntry(id: .codex, displayName: "Codex", supportsReadOnly: false),
            ProviderEntry(id: .agy, displayName: "Antigravity", supportsReadOnly: false),
        ])
        for blocked in [writeOnlyProviders, knownProviders, ProviderDirectory()] {
            XCTAssertFalse(
                ProjectSessionView.canOpenSideChat(
                    writable: true,
                    hasProjectRepository: true,
                    session: normalSession,
                    capabilities: supportedCaps,
                    providers: blocked
                )
            )
        }

        XCTAssertTrue(
            ProjectSessionView.canOpenSideChat(
                writable: true,
                hasProjectRepository: true,
                session: normalSession,
                capabilities: supportedCaps,
                providers: readOnlyProviders
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canOpenSideChat(
                writable: true,
                hasProjectRepository: true,
                session: nestedSideChat,
                capabilities: supportedCaps,
                providers: readOnlyProviders
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canOpenSideChat(
                writable: true,
                hasProjectRepository: true,
                session: normalSession,
                capabilities: disabledCaps,
                providers: readOnlyProviders
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canOpenSideChat(
                writable: true,
                hasProjectRepository: true,
                session: normalSession,
                capabilities: missingKeyCaps,
                providers: readOnlyProviders
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canOpenSideChat(
                writable: true,
                hasProjectRepository: true,
                session: normalSession,
                capabilities: unknownSchemaCaps,
                providers: readOnlyProviders
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canOpenSideChat(
                writable: true,
                hasProjectRepository: true,
                session: normalSession,
                capabilities: nil,
                providers: readOnlyProviders
            )
        )

        XCTAssertNil(
            ProjectSessionView.sideChatUnavailableReason(
                writable: true,
                hasProjectRepository: true,
                session: normalSession,
                capabilities: supportedCaps,
                providers: readOnlyProviders
            )
        )
        XCTAssertNotNil(
            ProjectSessionView.sideChatUnavailableReason(
                writable: true,
                hasProjectRepository: true,
                session: nestedSideChat,
                capabilities: supportedCaps,
                providers: readOnlyProviders
            )
        )
        XCTAssertNotNil(
            ProjectSessionView.sideChatUnavailableReason(
                writable: true,
                hasProjectRepository: true,
                session: normalSession,
                capabilities: disabledCaps,
                providers: readOnlyProviders
            )
        )
        XCTAssertNotNil(
            ProjectSessionView.sideChatUnavailableReason(
                writable: true,
                hasProjectRepository: true,
                session: normalSession,
                capabilities: missingKeyCaps,
                providers: readOnlyProviders
            )
        )
        XCTAssertNotNil(
            ProjectSessionView.sideChatUnavailableReason(
                writable: false,
                hasProjectRepository: true,
                session: normalSession,
                capabilities: supportedCaps,
                providers: readOnlyProviders
            )
        )

        let targetId = UUID()
        let context = ProjectSessionView.SideActionRequestContext(
            generation: 3,
            sessionId: "sess-1",
            hostId: "host-a",
            authContextKey: "auth-1",
            targetId: targetId
        )
        XCTAssertTrue(
            context.matches(
                currentGeneration: 3,
                currentSessionId: "sess-1",
                currentHostId: "host-a",
                currentAuthContextKey: "auth-1",
                currentTargetId: targetId
            )
        )
        XCTAssertFalse(
            context.matches(
                currentGeneration: 3,
                currentSessionId: "sess-1",
                currentHostId: "host-a",
                currentAuthContextKey: "auth-1",
                currentTargetId: nil
            )
        )
        XCTAssertFalse(
            context.matches(
                currentGeneration: 3,
                currentSessionId: "sess-2",
                currentHostId: "host-a",
                currentAuthContextKey: "auth-1",
                currentTargetId: targetId
            )
        )
        XCTAssertFalse(
            context.matches(
                currentGeneration: 3,
                currentSessionId: "sess-1",
                currentHostId: "host-b",
                currentAuthContextKey: "auth-1",
                currentTargetId: targetId
            )
        )
        XCTAssertFalse(
            context.matches(
                currentGeneration: 4,
                currentSessionId: "sess-1",
                currentHostId: "host-a",
                currentAuthContextKey: "auth-1",
                currentTargetId: targetId
            )
        )
        XCTAssertFalse(
            context.matches(
                currentGeneration: 3,
                currentSessionId: "sess-1",
                currentHostId: "host-a",
                currentAuthContextKey: "auth-2",
                currentTargetId: targetId
            )
        )
        XCTAssertFalse(
            context.matches(
                currentGeneration: 3,
                currentSessionId: "sess-1",
                currentHostId: "host-a",
                currentAuthContextKey: "auth-1",
                currentTargetId: targetId,
                isDisconnected: true,
                requiresRepair: false
            )
        )
        XCTAssertFalse(
            context.matches(
                currentGeneration: 3,
                currentSessionId: "sess-1",
                currentHostId: "host-a",
                currentAuthContextKey: "auth-1",
                currentTargetId: targetId,
                isDisconnected: false,
                requiresRepair: true
            )
        )

        let connectionReducer = ConnectionReducer()
        let baseURL = URL(string: "http://127.0.0.1:4317")!
        let standardProfile = RemoteHostProfile(
            id: "host-a",
            label: "Desk",
            baseURL: baseURL,
            scope: .standard
        )
        let readonlyProfile = RemoteHostProfile(
            id: "host-a",
            label: "Desk",
            baseURL: baseURL,
            scope: .readonly
        )
        let paired = connectionReducer.reduce(
            state: ConnectionState(),
            intent: .pairingSucceeded(standardProfile, attemptId: 0)
        ).state
        let initialAuthKey = ProjectSessionView.liveAuthContextKey(
            propAuthContextKey: nil,
            connectionState: paired
        )
        let liveContext = ProjectSessionView.SideActionRequestContext(
            generation: 1,
            sessionId: "sess-1",
            hostId: paired.activeProfile?.id,
            authContextKey: initialAuthKey,
            targetId: targetId
        )
        XCTAssertTrue(
            liveContext.matches(
                currentGeneration: 1,
                currentSessionId: "sess-1",
                currentHostId: paired.activeProfile?.id,
                currentAuthContextKey: ProjectSessionView.liveAuthContextKey(
                    propAuthContextKey: initialAuthKey,
                    connectionState: paired
                ),
                currentTargetId: targetId,
                isDisconnected: false,
                requiresRepair: paired.requiresRepair
            )
        )

        let unauthorized = connectionReducer.reduce(
            state: paired,
            intent: .sessionUnauthorized
        ).state
        XCTAssertFalse(
            liveContext.matches(
                currentGeneration: 1,
                currentSessionId: "sess-1",
                currentHostId: unauthorized.activeProfile?.id,
                currentAuthContextKey: ProjectSessionView.liveAuthContextKey(
                    propAuthContextKey: initialAuthKey,
                    connectionState: unauthorized
                ),
                currentTargetId: targetId,
                isDisconnected: false,
                requiresRepair: unauthorized.requiresRepair
            )
        )

        let repairedSameHost = connectionReducer.reduce(
            state: unauthorized,
            intent: .pairingSucceeded(standardProfile, attemptId: unauthorized.pairingAttemptId)
        ).state
        XCTAssertFalse(
            liveContext.matches(
                currentGeneration: 1,
                currentSessionId: "sess-1",
                currentHostId: repairedSameHost.activeProfile?.id,
                currentAuthContextKey: ProjectSessionView.liveAuthContextKey(
                    propAuthContextKey: initialAuthKey,
                    connectionState: repairedSameHost
                ),
                currentTargetId: targetId,
                isDisconnected: false,
                requiresRepair: repairedSameHost.requiresRepair
            )
        )

        let downgradedSameHost = connectionReducer.reduce(
            state: paired,
            intent: .pairingSucceeded(readonlyProfile, attemptId: paired.pairingAttemptId)
        ).state
        XCTAssertFalse(
            liveContext.matches(
                currentGeneration: 1,
                currentSessionId: "sess-1",
                currentHostId: downgradedSameHost.activeProfile?.id,
                currentAuthContextKey: ProjectSessionView.liveAuthContextKey(
                    propAuthContextKey: initialAuthKey,
                    connectionState: downgradedSameHost
                ),
                currentTargetId: targetId,
                isDisconnected: false,
                requiresRepair: downgradedSameHost.requiresRepair
            )
        )
    }

    func testSkillScriptApprovalRefreshesWhenDecidedOnAnotherDeviceAndBlocksDuplicateTap() {
        let reducer = InboxReducer()
        let baseDate = Date(timeIntervalSince1970: 1_764_115_200)
        let approval = ApprovalRequest(
            id: "apr-script-1",
            cardId: "apr:apr-script-1",
            source: .botApproval,
            botId: "bot-1",
            botName: "Helper",
            runId: "run-1",
            actionId: "skill_script:sk-script",
            actionClass: .writeExternal,
            title: "스크립트가 든 스킬을 쓸까요?",
            authorityTool: "skill_script",
            authorityTarget: "Script Skill",
            payloadSha256: String(repeating: "a", count: 64),
            botExplanation: "Pending human review.",
            reversible: false,
            tainted: true,
            policyEpoch: 3,
            createdAt: baseDate,
            expiresAt: baseDate.addingTimeInterval(600),
            skillScript: SkillScriptApproval(
                skillId: "sk-script",
                skillName: "Script Skill",
                treeSha256: String(repeating: "b", count: 64),
                files: [SkillScriptFile(relPath: "scripts/run.sh", sha256: String(repeating: "c", count: 64), bytes: 128)],
                keptUntil: "content_or_policy_change"
            )
        )

        let approveReason = approval.biometricReason(for: .approve)
        let denyReason = approval.biometricReason(for: .deny)
        XCTAssertFalse(approveReason.contains("skill_script"))
        XCTAssertFalse(denyReason.contains("skill_script"))
        XCTAssertTrue(approveReason.contains("Script Skill"))
        XCTAssertTrue(denyReason.contains("Script Skill"))

        let loaded = reducer.reduce(state: InboxState(), intent: .loaded([approval], generation: 0))
        let firstTap = reducer.reduce(state: loaded.state, intent: .decide(approvalId: approval.id, decision: .approve))
        XCTAssertEqual(firstTap.effects, [.executeDecision(approval: approval, decision: .approve, connection: 0, attempt: 1)])

        let duplicateTap = reducer.reduce(state: firstTap.state, intent: .decide(approvalId: approval.id, decision: .approve))
        XCTAssertTrue(duplicateTap.effects.isEmpty)
        XCTAssertEqual(duplicateTap.state, firstTap.state)

        for code in ["approval_not_pending", "ticket_already_consumed", "approval_expired", "policy_epoch_mismatch", "approval_already_consumed"] {
            let elsewhere = reducer.reduce(
                state: firstTap.state,
                intent: .decisionSubmitted(
                    ApprovalOutcome(
                        approvalId: approval.id,
                        decision: .approve,
                        acceptedByServer: false,
                        refusalCode: code,
                        message: "Approval apr-script-1 cannot be approved"
                    ),
                    key: ApprovalDraftKey(approval: approval),
                    connection: 0,
                    attempt: 1
                )
            )
            XCTAssertEqual(elsewhere.effects, [.fetchApprovals(generation: elsewhere.state.loadGeneration)], code)
            XCTAssertTrue(UserFacingCopy.containsHangul(UserFacingCopy.refusalMessageKo(code: code, fallback: "")), code)
            let refreshed = reducer.reduce(state: elsewhere.state, intent: .loaded([], generation: elsewhere.state.loadGeneration))
            XCTAssertTrue(refreshed.state.approvals.isEmpty, code)
            XCTAssertEqual(refreshed.state.refusals[approval.id]?.code, code, code)
        }
    }

    func testInboxReducerCapsSettledElsewhereRefusalsAtTwentyWhileKeepingLiveRefusals() {
        let reducer = InboxReducer()
        let baseDate = Date(timeIntervalSince1970: 1_700_000_000)
        func makeApproval(_ id: String) -> ApprovalRequest {
            ApprovalRequest(
                id: id,
                cardId: "card:\(id)",
                source: .botApproval,
                botId: "bot-1",
                botName: "Helper",
                runId: "run-\(id)",
                actionId: "act-\(id)",
                actionClass: .writeExternal,
                title: "Approve \(id)",
                authorityTool: "send",
                authorityTarget: "target",
                payloadSha256: String(repeating: "a", count: 64),
                botExplanation: "Check",
                reversible: false,
                tainted: false,
                policyEpoch: 1,
                createdAt: baseDate,
                expiresAt: baseDate.addingTimeInterval(600)
            )
        }

        var state = InboxState()
        for index in 1...25 {
            let approval = makeApproval("settled-\(index)")
            state = reducer.reduce(state: state, intent: .loaded([approval], generation: state.loadGeneration)).state
            let decide = reducer.reduce(state: state, intent: .decide(approvalId: approval.id, decision: .approve))
            state = decide.state
            state = reducer.reduce(
                state: state,
                intent: .decisionSubmitted(
                    ApprovalOutcome(
                        approvalId: approval.id,
                        decision: .approve,
                        acceptedByServer: false,
                        refusalCode: "approval_already_consumed",
                        message: "already consumed"
                    ),
                    key: ApprovalDraftKey(approval: approval),
                    connection: 0,
                    attempt: index
                )
            ).state
            state = reducer.reduce(state: state, intent: .loaded([], generation: state.loadGeneration)).state
        }

        XCTAssertEqual(state.refusals.count, InboxState.settledRefusalLimit)
        for index in 1...5 {
            XCTAssertNil(state.refusals["settled-\(index)"])
        }
        for index in 6...25 {
            XCTAssertEqual(state.refusals["settled-\(index)"]?.code, "approval_already_consumed")
        }

        let liveApproval = makeApproval("live-1")
        state = reducer.reduce(state: state, intent: .loaded([liveApproval], generation: state.loadGeneration)).state
        state = reducer.reduce(state: state, intent: .decide(approvalId: liveApproval.id, decision: .approve)).state
        state = reducer.reduce(
            state: state,
            intent: .decisionSubmitted(
                ApprovalOutcome(
                    approvalId: liveApproval.id,
                    decision: .approve,
                    acceptedByServer: false,
                    refusalCode: "busy",
                    message: "busy"
                ),
                key: ApprovalDraftKey(approval: liveApproval),
                connection: 0,
                attempt: 26
            )
        ).state
        state = reducer.reduce(state: state, intent: .loaded([liveApproval], generation: state.loadGeneration)).state
        XCTAssertEqual(state.refusals[liveApproval.id]?.code, "busy")
        XCTAssertEqual(state.refusals.count, InboxState.settledRefusalLimit + 1)
    }

    func testInboxReducerCapsOffListRefusalsImmediatelyOnDecisionSubmitted() {
        let reducer = InboxReducer()
        let baseDate = Date(timeIntervalSince1970: 1_700_000_000)
        func makeApproval(_ id: String) -> ApprovalRequest {
            ApprovalRequest(
                id: id,
                cardId: "card:\(id)",
                source: .botApproval,
                botId: "bot-1",
                botName: "Helper",
                runId: "run-\(id)",
                actionId: "act-\(id)",
                actionClass: .writeExternal,
                title: "Approve \(id)",
                authorityTool: "send",
                authorityTarget: "target",
                payloadSha256: String(repeating: "a", count: 64),
                botExplanation: "Check",
                reversible: false,
                tainted: false,
                policyEpoch: 1,
                createdAt: baseDate,
                expiresAt: baseDate.addingTimeInterval(600)
            )
        }

        var state = InboxState()
        for index in 1...InboxState.settledRefusalLimit {
            let approval = makeApproval("settled-\(index)")
            state = reducer.reduce(state: state, intent: .loaded([approval], generation: state.loadGeneration)).state
            state = reducer.reduce(state: state, intent: .decide(approvalId: approval.id, decision: .approve)).state
            state = reducer.reduce(
                state: state,
                intent: .decisionSubmitted(
                    ApprovalOutcome(
                        approvalId: approval.id,
                        decision: .approve,
                        acceptedByServer: false,
                        refusalCode: "approval_already_consumed",
                        message: "already consumed"
                    ),
                    key: ApprovalDraftKey(approval: approval),
                    connection: 0,
                    attempt: index
                )
            ).state
            state = reducer.reduce(state: state, intent: .loaded([], generation: state.loadGeneration)).state
        }

        let offListSettled = makeApproval("settled-21")
        state = reducer.reduce(state: state, intent: .loaded([offListSettled], generation: state.loadGeneration)).state
        state = reducer.reduce(state: state, intent: .decide(approvalId: offListSettled.id, decision: .approve)).state
        state = reducer.reduce(state: state, intent: .loaded([], generation: state.loadGeneration)).state
        state = reducer.reduce(
            state: state,
            intent: .decisionSubmitted(
                ApprovalOutcome(
                    approvalId: offListSettled.id,
                    decision: .approve,
                    acceptedByServer: false,
                    refusalCode: "approval_already_consumed",
                    message: "already consumed"
                ),
                key: ApprovalDraftKey(approval: offListSettled),
                connection: 0,
                attempt: InboxState.settledRefusalLimit + 1
            )
        ).state

        XCTAssertEqual(state.refusals.count, InboxState.settledRefusalLimit)
        XCTAssertNil(state.refusals["settled-1"])
        XCTAssertEqual(state.refusals["settled-2"]?.code, "approval_already_consumed")
        XCTAssertEqual(state.refusals[offListSettled.id]?.code, "approval_already_consumed")
        XCTAssertNil(state.outcomeKeys["settled-1"])

        let offListTransient = makeApproval("transient-offlist")
        state = reducer.reduce(state: state, intent: .loaded([offListTransient], generation: state.loadGeneration)).state
        state = reducer.reduce(state: state, intent: .decide(approvalId: offListTransient.id, decision: .approve)).state
        state = reducer.reduce(state: state, intent: .loaded([], generation: state.loadGeneration)).state
        state = reducer.reduce(
            state: state,
            intent: .decisionSubmitted(
                ApprovalOutcome(
                    approvalId: offListTransient.id,
                    decision: .approve,
                    acceptedByServer: false,
                    refusalCode: "busy",
                    message: "busy"
                ),
                key: ApprovalDraftKey(approval: offListTransient),
                connection: 0,
                attempt: InboxState.settledRefusalLimit + 2
            )
        ).state

        XCTAssertEqual(state.refusals.count, InboxState.settledRefusalLimit)
        XCTAssertNil(state.refusals[offListTransient.id])
        XCTAssertEqual(state.refusalBanner, "[busy] busy")
    }

    @MainActor
    func testCaptureSkillScriptApprovalDetailAtNarrowWidths() throws {
        #if canImport(AppKit)
        guard let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_SKILL_SCRIPT_DIR"],
              !outputDir.isEmpty else {
            return
        }
        try FileManager.default.createDirectory(atPath: outputDir, withIntermediateDirectories: true)
        let baseDate = Date().addingTimeInterval(-120)
        let approval = ApprovalRequest(
            id: "apr-script-1",
            cardId: "apr:apr-script-1",
            source: .botApproval,
            botId: "bot-1",
            botName: "Helper",
            runId: "run-1",
            actionId: "skill_script:sk-script",
            actionClass: .writeExternal,
            title: "스크립트가 든 스킬을 쓸까요?",
            authorityTool: "skill_script",
            authorityTarget: "Script Skill",
            payloadSha256: String(repeating: "a", count: 64),
            botExplanation: "Pending human review.",
            reversible: false,
            tainted: true,
            policyEpoch: 3,
            createdAt: baseDate,
            expiresAt: baseDate.addingTimeInterval(600),
            skillScript: SkillScriptApproval(
                skillId: "sk-script",
                skillName: "배포 보조 스킬",
                treeSha256: String(repeating: "b", count: 64),
                files: [
                    SkillScriptFile(relPath: "scripts/deploy-very-long-filename-check.sh", sha256: String(repeating: "c", count: 64), bytes: 1284)
                ],
                keptUntil: "content_or_policy_change"
            )
        )
        let store = InboxStore(initialState: InboxState(approvals: [approval]), reducer: InboxReducer()) { _, _ in }
        let configs: [(String, ColorScheme, CGFloat, MobileScope)] = [
            ("detail-standard-light-320.png", .light, 320, .standard),
            ("detail-standard-dark-320.png", .dark, 320, .standard),
            ("detail-standard-light-375.png", .light, 375, .standard),
            ("detail-standard-dark-375.png", .dark, 375, .standard),
            ("detail-readonly-light-320.png", .light, 320, .readonly),
            ("detail-readonly-dark-320.png", .dark, 320, .readonly)
        ]
        for (name, scheme, width, scope) in configs {
            let palette = AgentFlowPalette.resolved(for: scheme)
            let detail = ApprovalDetailView(approvalId: approval.id, inbox: store, sessionScope: scope)
            let view = detail.content(approval, state: store.state, palette: palette)
                .padding(AgentFlowSpace.u3)
                .frame(width: width)
                .fixedSize(horizontal: false, vertical: true)
                .background(palette.bg)
                .environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: view)
            renderer.proposedSize = .init(width: width, height: nil)
            renderer.scale = 2
            guard let cgImage = renderer.cgImage,
                  let png = NSBitmapImageRep(cgImage: cgImage).representation(using: .png, properties: [:]) else {
                XCTFail("Failed to render \(name)")
                continue
            }
            try png.write(to: URL(fileURLWithPath: "\(outputDir)/\(name)"))
        }
        #endif
    }

    func testProjectSessionReusesClientMessageIdOnRetryAndRotatesOnEditOrSuccess() {
        let reducer = ProjectSessionReducer()
        let sessionA = ProjectSessionSummary(id: "sess-a", projectId: "proj", title: "A", status: "idle")
        let sessionB = ProjectSessionSummary(id: "sess-b", projectId: "proj", title: "B", status: "idle")
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-a", projectName: "proj", cachedSession: sessionA)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(
                ProjectSessionDetail(
                    session: sessionA,
                    messages: [ProjectSessionMessage(id: "m1", role: .assistant, content: "선택해 주세요")]
                ),
                generation: state.loadGeneration
            )
        ).state

        state = reducer.reduce(state: state, intent: .updateComposer("hello")).state
        let firstSend = reducer.reduce(state: state, intent: .sendMessage)
        guard case .postMessage(_, _, let token1, _, _, let id1)? = firstSend.effects.first else {
            return XCTFail("Expected first postMessage effect")
        }
        XCTAssertFalse(id1.isEmpty)
        XCTAssertTrue(reducer.reduce(state: firstSend.state, intent: .sendMessage).effects.isEmpty)

        state = reducer.reduce(
            state: firstSend.state,
            intent: .sendFailed(sessionId: "sess-a", message: "lost", sendToken: token1, preserveClientMessageId: true)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .open(sessionId: "sess-b", projectName: "proj", cachedSession: sessionB)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .open(sessionId: "sess-a", projectName: "proj", cachedSession: sessionA)
        ).state
        let retrySend = reducer.reduce(state: state, intent: .sendMessage)
        guard case .postMessage(_, _, let token2, _, _, let id2)? = retrySend.effects.first else {
            return XCTFail("Expected retry postMessage effect")
        }
        XCTAssertEqual(id2, id1)

        state = reducer.reduce(
            state: retrySend.state,
            intent: .sendFailed(sessionId: "sess-a", message: "conflict", sendToken: token2, preserveClientMessageId: false)
        ).state
        let afterConflictSend = reducer.reduce(state: state, intent: .sendMessage)
        guard case .postMessage(_, _, let token3, _, _, let id3)? = afterConflictSend.effects.first else {
            return XCTFail("Expected postMessage after conflict")
        }
        XCTAssertNotEqual(id3, id1)

        state = reducer.reduce(
            state: afterConflictSend.state,
            intent: .sendFailed(sessionId: "sess-a", message: "lost", sendToken: token3)
        ).state
        state = reducer.reduce(state: state, intent: .updateComposer("edited")).state
        state = reducer.reduce(state: state, intent: .updateComposer("hello")).state
        let afterEditSend = reducer.reduce(state: state, intent: .sendMessage)
        guard case .postMessage(_, _, let token4, _, _, let id4)? = afterEditSend.effects.first else {
            return XCTFail("Expected postMessage after edit")
        }
        XCTAssertNotEqual(id4, id3)

        let attachment = ChatAttachmentDraft(name: "a.png", mimeType: "image/png", dataBase64: "AA==", sizeBytes: 1)
        state = reducer.reduce(
            state: afterEditSend.state,
            intent: .sendFailed(sessionId: "sess-a", message: "lost", sendToken: token4)
        ).state
        state = reducer.reduce(state: state, intent: .updateAttachments([attachment])).state
        let withAttachmentSend = reducer.reduce(state: state, intent: .sendMessage)
        guard case .postMessage(_, _, let token5, _, _, let id5)? = withAttachmentSend.effects.first else {
            return XCTFail("Expected postMessage with attachment")
        }
        XCTAssertNotEqual(id5, id4)

        state = reducer.reduce(
            state: withAttachmentSend.state,
            intent: .messageSent(sessionId: "sess-a", sentText: "hello", sendToken: token5)
        ).state
        state = reducer.reduce(state: state, intent: .updateComposer("hello")).state
        state = reducer.reduce(state: state, intent: .updateAttachments([attachment])).state
        let intentionalResend = reducer.reduce(state: state, intent: .sendMessage)
        guard case .postMessage(_, _, let token6, _, _, let id6)? = intentionalResend.effects.first else {
            return XCTFail("Expected intentional resend postMessage")
        }
        XCTAssertNotEqual(id6, id5)
        state = reducer.reduce(
            state: intentionalResend.state,
            intent: .messageSent(sessionId: "sess-a", sentText: "hello", sendToken: token6)
        ).state
        for _ in 0..<ProjectSessionState.maxAwaitingReplyIdlePolls {
            state = reducer.reduce(
                state: state,
                intent: .loaded(
                    ProjectSessionDetail(
                        session: sessionA,
                        messages: [ProjectSessionMessage(id: "m1", role: .assistant, content: "선택해 주세요")]
                    ),
                    generation: state.loadGeneration
                )
            ).state
        }

        let choice1 = reducer.reduce(state: state, intent: .submitChoice("옵션 A"))
        guard case .postMessage(_, _, let choiceToken1, _, _, let choiceId1)? = choice1.effects.first else {
            return XCTFail("Expected first choice postMessage")
        }
        let choiceFailed = reducer.reduce(
            state: choice1.state,
            intent: .sendFailed(sessionId: "sess-a", message: "lost", sendToken: choiceToken1)
        ).state
        let choice2 = reducer.reduce(state: choiceFailed, intent: .submitChoice("옵션 A"))
        guard case .postMessage(_, _, let choiceToken2, _, _, let choiceId2)? = choice2.effects.first else {
            return XCTFail("Expected retry choice postMessage")
        }
        XCTAssertEqual(choiceId2, choiceId1)
        var choiceLoaded = reducer.reduce(
            state: choice2.state,
            intent: .messageSent(sessionId: "sess-a", sentText: "옵션 A", sendToken: choiceToken2)
        ).state
        for _ in 0..<ProjectSessionState.maxAwaitingReplyIdlePolls {
            choiceLoaded = reducer.reduce(
                state: choiceLoaded,
                intent: .loaded(
                    ProjectSessionDetail(
                        session: sessionA,
                        messages: [ProjectSessionMessage(id: "m1", role: .assistant, content: "선택해 주세요")]
                    ),
                    generation: choiceLoaded.loadGeneration
                )
            ).state
        }
        let choice3 = reducer.reduce(state: choiceLoaded, intent: .submitChoice("옵션 A"))
        guard case .postMessage(_, _, _, _, _, let choiceId3)? = choice3.effects.first else {
            return XCTFail("Expected post-success choice postMessage")
        }
        XCTAssertNotEqual(choiceId3, choiceId1)

        XCTAssertEqual(SessionClientMessageIdPolicy.resolve("  cmid-1  "), "cmid-1")
        XCTAssertFalse(SessionClientMessageIdPolicy.resolve("   ").isEmpty)
        XCTAssertFalse(SessionClientMessageIdPolicy.resolve(String(repeating: "a", count: 257)).isEmpty)
        XCTAssertTrue(SessionClientMessageIdPolicy.shouldPreserve(after: DomainError.transportFailure(.connectionLost, "lost")))
        XCTAssertTrue(SessionClientMessageIdPolicy.shouldPreserve(after: DomainError.serverRefused(code: "http_500", message: "err")))
        XCTAssertFalse(SessionClientMessageIdPolicy.shouldPreserve(after: DomainError.unauthorized))
        XCTAssertFalse(SessionClientMessageIdPolicy.shouldPreserve(after: DomainError.serverRefused(code: "idempotency_key_conflict", message: "conflict")))
        XCTAssertFalse(SessionClientMessageIdPolicy.shouldPreserve(after: DomainError.serverRefused(code: "invalid_client_message_id", message: "bad")))
        XCTAssertFalse(SessionClientMessageIdPolicy.shouldPreserve(after: ConversationRecallApiError(statusCode: 409, code: "idempotency_key_conflict", message: "conflict")))
        XCTAssertFalse(SessionClientMessageIdPolicy.shouldPreserve(after: ConversationRecallApiError(statusCode: 401, code: "http_401", message: "auth")))
    }
}

private final class RecordingAgUiStreamClient: AgUiStreamingClient, @unchecked Sendable {
    private let lock = NSLock()
    private var urls: [URL] = []

    var streamURLs: [URL] {
        lock.lock()
        defer { lock.unlock() }
        return urls
    }

    func stream(url: URL, bearerToken: String?) -> AsyncStream<AgUiStreamOutput> {
        lock.lock()
        urls.append(url)
        lock.unlock()
        return AsyncStream { continuation in
            continuation.yield(.status(.connected))
            continuation.finish()
        }
    }
}

private final class InMemoryTestTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.lock()
        storage[key] = token
        lock.unlock()
    }

    func loadToken(forKey key: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return storage[key]
    }

    func deleteToken(forKey key: String) {
        lock.lock()
        storage.removeValue(forKey: key)
        lock.unlock()
    }
}
