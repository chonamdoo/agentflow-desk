import AgentFlowDomain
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
        XCTAssertEqual(loadStep.effects, [.fetchApprovals])

        let loadedStep = reducer.reduce(state: loadStep.state, intent: .loaded([lowRisk, highRisk]))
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
        XCTAssertEqual(acceptedStep.effects, [.fetchApprovals])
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
        XCTAssertEqual(finish.effects, [.pairURI(deepLinkURI)])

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
            [.fetchDeliverables(botId: "bot-1"), .fetchRunDiff(runId: "run-99")]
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
}
