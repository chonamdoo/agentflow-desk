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
        XCTAssertEqual(step2.state.releaseStep, .step2ConfirmPhrase)

        let typed = reducer.reduce(state: step2.state, intent: .updateConfirmationInput("RELEASE"))
        let confirm = reducer.reduce(state: typed.state, intent: .confirmRelease)
        XCTAssertTrue(confirm.state.isSubmitting)
        XCTAssertEqual(confirm.effects, [.releaseEstop(confirmationToken: "RELEASE")])

        let cleared = reducer.reduce(state: confirm.state, intent: .updated(.inactive))
        XCTAssertFalse(cleared.state.estop.active)
        XCTAssertEqual(cleared.state.releaseStep, .idle)
        XCTAssertEqual(cleared.state.confirmationInput, "")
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
        XCTAssertTrue(validSubmit.state.isPairing)
        XCTAssertEqual(
            validSubmit.effects,
            [.pairURI("agentflow://pair?host=https://desk.tail.ts.net&token=cds_abc")]
        )

        let existingProfile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk Primary",
            baseURL: URL(string: "https://desk.tail.ts.net")!
        )
        let seededState = ConnectionState(profiles: [existingProfile], activeProfileId: existingProfile.id)
        let deepLinkURI = "agentflow://pair?host=https://desk.tail.ts.net&token=cds_new_token"

        let deepLinkStep = connReducer.reduce(state: seededState, intent: .receiveDeepLinkURI(deepLinkURI))
        XCTAssertFalse(deepLinkStep.state.isPairing)
        XCTAssertTrue(deepLinkStep.effects.isEmpty)
        XCTAssertEqual(deepLinkStep.state.pendingConfirmation?.targetHost, "https://desk.tail.ts.net")
        XCTAssertEqual(deepLinkStep.state.pendingConfirmation?.transport, .tailscaleMagicDNS)
        XCTAssertEqual(deepLinkStep.state.pendingConfirmation?.willOverwriteExistingProfile, true)
        XCTAssertEqual(deepLinkStep.state.pendingConfirmation?.existingProfile, existingProfile)

        let cancelStep = connReducer.reduce(state: deepLinkStep.state, intent: .cancelPendingPairing)
        XCTAssertNil(cancelStep.state.pendingConfirmation)
        XCTAssertFalse(cancelStep.state.isPairing)
        XCTAssertTrue(cancelStep.effects.isEmpty)

        let confirmStep = connReducer.reduce(state: deepLinkStep.state, intent: .confirmPendingPairing)
        XCTAssertNil(confirmStep.state.pendingConfirmation)
        XCTAssertTrue(confirmStep.state.isPairing)
        XCTAssertEqual(confirmStep.effects, [.pairURI(deepLinkURI)])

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
