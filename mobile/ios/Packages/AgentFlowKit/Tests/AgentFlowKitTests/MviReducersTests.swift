import AgentFlowAGUI
import AgentFlowData
import AgentFlowDomain
import AgentFlowFeatures
import Foundation
import XCTest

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
            expiresAt: baseDate.addingTimeInterval(600),
            narrowerOptionLabel: "Send once"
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
            [.executeDecision(approval: highRisk, decision: .approve)]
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
                )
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
                )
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
        XCTAssertEqual(independent.effects, [.executeDecision(approval: lowRisk, decision: .deny)])
        let refused = reducer.reduce(
            state: decideStep.state,
            intent: .decisionSubmitted(
                ApprovalOutcome(approvalId: highRisk.id, decision: .approve, acceptedByServer: false, refusalCode: "stale", message: "Stale")
            )
        )
        let refusedReload = reducer.reduce(state: refused.state, intent: .loaded([highRisk, lowRisk], generation: refused.state.loadGeneration))
        XCTAssertEqual(refusedReload.state.approvals.map(\.id), [highRisk.id, lowRisk.id])
        let failed = reducer.reduce(
            state: decideStep.state,
            intent: .decisionFailed(approvalId: highRisk.id, message: "Offline")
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
        let settledRevocation = reducer.reduce(
            state: failed.state,
            intent: .accessLost("mobile_scope_denied", generation: failed.state.loadGeneration)
        )
        XCTAssertEqual(settledRevocation.state, failed.state)
        let scopeLost = reducer.reduce(
            state: inFlight,
            intent: .accessLost("mobile_scope_denied", generation: inFlight.loadGeneration)
        )
        XCTAssertFalse(scopeLost.state.isLoading)
        XCTAssertTrue(scopeLost.state.approvals.isEmpty)
        XCTAssertEqual(scopeLost.state.errorMessage, "mobile_scope_denied")
        XCTAssertTrue(scopeLost.effects.isEmpty)
        let olderLoad = reducer.reduce(state: failed.state, intent: .load).state
        let newerLoad = reducer.reduce(state: olderLoad, intent: .load).state
        let olderRevoked = reducer.reduce(
            state: newerLoad,
            intent: .accessLost("mobile_scope_denied", generation: olderLoad.loadGeneration)
        )
        XCTAssertTrue(olderRevoked.state.approvals.isEmpty)
        XCTAssertTrue(olderRevoked.state.isLoading)
        let newerOffline = reducer.reduce(
            state: olderRevoked.state,
            intent: .loadFailed("Offline", generation: newerLoad.loadGeneration, unauthorized: false)
        )
        XCTAssertTrue(newerOffline.state.approvals.isEmpty)
        XCTAssertFalse(newerOffline.state.isLoading)
        let decisionRevoked = reducer.reduce(state: failed.state, intent: .accessLost("forbidden", generation: nil))
        XCTAssertTrue(decisionRevoked.state.approvals.isEmpty)
        XCTAssertTrue(decisionRevoked.state.pendingSubmissionIds.isEmpty)
        XCTAssertNil(decisionRevoked.state.selectedApprovalId)
        let reauthorized = reducer.reduce(
            state: olderRevoked.state,
            intent: .loaded([highRisk], generation: newerLoad.loadGeneration)
        )
        XCTAssertEqual(reauthorized.state.approvals.map(\.id), [highRisk.id])
        XCTAssertNil(reauthorized.state.errorMessage)
        let lateRevocation = reducer.reduce(
            state: reauthorized.state,
            intent: .accessLost("mobile_scope_denied", generation: olderLoad.loadGeneration)
        )
        XCTAssertEqual(lateRevocation.state.approvals.map(\.id), [highRisk.id])
        let lateUnauthorized = reducer.reduce(
            state: reauthorized.state,
            intent: .loadFailed("Unauthorized", generation: olderLoad.loadGeneration, unauthorized: true)
        )
        XCTAssertEqual(lateUnauthorized.state.approvals.map(\.id), [highRisk.id])
        XCTAssertTrue(lateUnauthorized.effects.isEmpty)
        let olderUnauthorized = reducer.reduce(
            state: newerLoad,
            intent: .loadFailed("Unauthorized", generation: olderLoad.loadGeneration, unauthorized: true)
        )
        XCTAssertTrue(olderUnauthorized.state.approvals.isEmpty)
        XCTAssertEqual(olderUnauthorized.effects, [.sessionUnauthorized])
        let offlineAfterUnauthorized = reducer.reduce(
            state: olderUnauthorized.state,
            intent: .loadFailed("Offline", generation: newerLoad.loadGeneration, unauthorized: false)
        )
        XCTAssertTrue(offlineAfterUnauthorized.state.approvals.isEmpty)
        let switched = reducer.reduce(state: failed.state, intent: .resetForConnectionChange)
        let previousHost = reducer.reduce(state: switched.state, intent: .accessLost("No profile", generation: failed.state.loadGeneration))
        XCTAssertNil(previousHost.state.errorMessage)
        XCTAssertTrue(switched.state.approvals.isEmpty)
        XCTAssertNil(switched.state.selectedApprovalId)
        let lateLoad = reducer.reduce(
            state: switched.state,
            intent: .loaded([highRisk], generation: failed.state.loadGeneration)
        )
        XCTAssertTrue(lateLoad.state.approvals.isEmpty)
        let retry = reducer.reduce(state: failed.state, intent: repeatDecision)
        XCTAssertEqual(retry.effects, [.executeDecision(approval: highRisk, decision: .deny, reason: "Changed")])
        let nextLoad = reducer.reduce(state: retryLoad, intent: .load).state
        let refreshed = reducer.reduce(state: nextLoad, intent: .loaded([lowRisk], generation: nextLoad.loadGeneration))
        XCTAssertNil(refreshed.state.acceptedMessages[highRisk.id])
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
        XCTAssertEqual(reducer.reduce(state: reopened.state, intent: repeatDecision).effects, [.executeDecision(approval: highRisk, decision: .deny, reason: "Changed")])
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
            [.fetchBotDetail(botId: "bot-1"), .fetchWorkflowRuns(botId: "bot-1"), .fetchRunDiff(runId: "run-99")]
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
        XCTAssertEqual(opened.effects, [.fetchSession(sessionId: "sess-1", generation: 1)])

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
        XCTAssertEqual(sending.effects, [.postMessage(sessionId: "sess-1", text: "다음 작업", sendToken: 1)])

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

    func testProjectSessionResolvedCardStateUpdatesWorkingToPrOpenOnPoll() {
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
        let initialLoaded = reducer.reduce(
            state: opened.state,
            intent: .loaded(ProjectSessionDetail(session: cached, messages: [], hasResolvedCardState: true), generation: 1)
        )
        XCTAssertEqual(initialLoaded.state.session?.linkedCardState, .working)

        let refreshed = reducer.reduce(state: initialLoaded.state, intent: .refresh)
        let prOpenSession = ProjectSessionSummary(
            id: "sess-1",
            projectId: "proj-desk",
            title: "연결 대화",
            status: "completed",
            afRun: "run_42",
            linkedCardState: .prOpen
        )
        let polled = reducer.reduce(
            state: refreshed.state,
            intent: .loaded(ProjectSessionDetail(session: prOpenSession, messages: [], hasResolvedCardState: true), generation: 2)
        )
        XCTAssertEqual(polled.state.session?.linkedCardState, .prOpen)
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

    @MainActor
    func testProjectSessionSyncLoopPollsActive2sUpTo620sAndIdle5sUntilCancelled() async {
        let policy = ProjectSessionPollPolicy.default
        XCTAssertEqual(policy.activeIntervalSeconds, 2)
        XCTAssertEqual(policy.idleIntervalSeconds, 5)
        XCTAssertEqual(policy.maxActivePolls, 310)
        XCTAssertEqual(Double(policy.maxActivePolls) * policy.activeIntervalSeconds, 620)

        var activePolls = 0
        for expectedPoll in 1...310 {
            let step = policy.nextStep(isActiveTurn: true, activePolls: activePolls)
            XCTAssertEqual(step.delaySeconds, 2)
            XCTAssertEqual(step.nextActivePolls, expectedPoll)
            activePolls = step.nextActivePolls
        }
        let cappedStep = policy.nextStep(isActiveTurn: true, activePolls: activePolls)
        XCTAssertEqual(cappedStep.delaySeconds, 5)
        XCTAssertEqual(cappedStep.nextActivePolls, 310)

        let idleStep = policy.nextStep(isActiveTurn: false, activePolls: cappedStep.nextActivePolls)
        XCTAssertEqual(idleStep.delaySeconds, 5)
        XCTAssertEqual(idleStep.nextActivePolls, 0)

        final class SyncProbe: @unchecked Sendable {
            var sleeps: [TimeInterval] = []
            var fetchCount = 0
        }
        let probe = SyncProbe()
        let activeSession = ProjectSessionSummary(id: "sess-1", projectId: "proj-1", title: "동기화", status: "running")
        let idleSession = ProjectSessionSummary(id: "sess-1", projectId: "proj-1", title: "동기화", status: "idle")
        let store = ProjectSessionStore(initialState: ProjectSessionState(), reducer: ProjectSessionReducer()) { effect, dispatch in
            if case .fetchSession(_, let generation) = effect {
                probe.fetchCount += 1
                let count = probe.fetchCount
                let session = count <= 2 ? activeSession : idleSession
                let messages = count >= 4
                    ? [ProjectSessionMessage(id: "m-pc", role: .assistant, content: "PC 응답")]
                    : []
                dispatch(.loaded(ProjectSessionDetail(session: session, messages: messages), generation: generation))
            }
        }
        store.send(.open(sessionId: "sess-1", projectName: "proj-1", cachedSession: activeSession))
        XCTAssertEqual(probe.fetchCount, 1)

        let task = Task { @MainActor in
            await ProjectSessionView.runSyncLoop(
                sessionId: "sess-1",
                store: store,
                cachedSession: activeSession,
                sleep: { seconds in
                    probe.sleeps.append(seconds)
                    try await Task.sleep(for: .milliseconds(5))
                    if probe.sleeps.count >= 4 {
                        throw CancellationError()
                    }
                }
            )
        }
        await task.value

        XCTAssertEqual(probe.sleeps, [2, 2, 5, 5])
        XCTAssertEqual(store.state.messages.last?.content, "PC 응답")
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
