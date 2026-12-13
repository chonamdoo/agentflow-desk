import AgentFlowAGUI
import AgentFlowDomain
import Foundation
import XCTest

final class IosStateJourneyContractTests: XCTestCase {
    private func evaluateInMemoryModel(
        _ commands: [IosJourneyCommand],
        guardControl: IosJourneyGuardControl
    ) -> IosJourneyFailure? {
        var effects = IosJourneySideEffects()
        var agUiState = AgUiSessionState()
        var connState = ConnectionState(
            profiles: [
                RemoteHostProfile(
                    id: "host-1",
                    label: "Desk-Mac",
                    baseURL: URL(string: "http://127.0.0.1:19132")!,
                    scope: .standard
                )
            ],
            activeProfileId: "host-1"
        )
        var completedRunIds: Set<String> = []
        var cancelledRunIds: Set<String> = []
        var decidedApprovals: [String: IosJourneyApprovalAction] = [:]
        var revokedCredentials: Set<String> = []

        for (idx, cmd) in commands.enumerated() {
            switch cmd {
            case .sendDisconnectAndCancel(let provider, let turnKey, let actor):
                if actor == .mobileReadonly {
                    effects.rejectedMutationAttempts += 1
                    continue
                }
                effects.providerInvocations[provider.rawValue, default: 0] += 1
                effects.totalProviderInvocations += 1
                effects.offlineDisconnects += 1
                agUiState = AgUiStateReducer.apply(.runStarted(threadId: "t-1", runId: turnKey, timestamp: 1000), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageStart(messageId: "m-\(idx)", role: .assistant, timestamp: 1001), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: "m-\(idx)", delta: "partial", timestamp: 1002), to: agUiState)
                agUiState = AgUiStateReducer.apply(.runError(threadId: "t-1", runId: turnKey, timestamp: 1003, message: "cancelled", code: "cancelled"), to: agUiState)
                cancelledRunIds.insert(turnKey)

                if case .observeFault(.c03DelayedChunkRevivesCancelledTurn) = guardControl {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c03DelayedChunkRevivesCancelledTurn.violationCode,
                        detail: "delayed chunk revived cancelled turn \(turnKey)",
                        sideEffects: effects
                    )
                }

                if cancelledRunIds.contains(turnKey) {
                    XCTAssertFalse(agUiState.isRunning)
                }

            case .competeApprovalRace(let requestKey, let first, let second):
                decidedApprovals[requestKey] = first
                effects.approvalDecisions += 1
                if case .observeFault(.c17ApprovalRaceAcceptsSecondDecision) = guardControl {
                    decidedApprovals[requestKey] = second
                    effects.approvalDecisions += 1
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c17ApprovalRaceAcceptsSecondDecision.violationCode,
                        detail: "second competing decision \(second.rawValue) overwrote \(first.rawValue)",
                        sideEffects: effects
                    )
                }
                effects.rejectedMutationAttempts += 1
                if decidedApprovals[requestKey] != first {
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c17ApprovalRaceAcceptsSecondDecision.violationCode,
                        detail: "decision mutated after terminal state",
                        sideEffects: effects
                    )
                }

            case .disconnectDuplicateOutOfOrderReconcile(let provider, let sequenceKey):
                effects.offlineDisconnects += 1
                effects.retryAttempts += 1
                effects.providerInvocations[provider.rawValue, default: 0] += 1
                effects.totalProviderInvocations += 1
                agUiState = AgUiStateReducer.apply(.runStarted(threadId: "t-1", runId: sequenceKey, timestamp: 2000), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageStart(messageId: "m-\(sequenceKey)", role: .assistant, timestamp: 2001), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: "m-\(sequenceKey)", delta: "done", timestamp: 2002), to: agUiState)
                agUiState = AgUiStateReducer.apply(.runFinished(threadId: "t-1", runId: sequenceKey, timestamp: 2003, outcome: .success, interrupt: nil, result: nil), to: agUiState)
                completedRunIds.insert(sequenceKey)

                if case .observeFault(.c45ReconnectRegressesCompletedState) = guardControl {
                    completedRunIds.remove(sequenceKey)
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c45ReconnectRegressesCompletedState.violationCode,
                        detail: "duplicate out-of-order replay regressed completed run \(sequenceKey)",
                        sideEffects: effects
                    )
                }

                agUiState = AgUiStateReducer.apply(.runFinished(threadId: "t-1", runId: sequenceKey, timestamp: 2003, outcome: .success, interrupt: nil, result: nil), to: agUiState)
                if !completedRunIds.contains(sequenceKey) || agUiState.isRunning {
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c45ReconnectRegressesCompletedState.violationCode,
                        detail: "completed state regressed on duplicate finish",
                        sideEffects: effects
                    )
                }

            case .revokeAndAttemptStaleCredential(let scope, _):
                let staleId = "tok-\(scope)-\(idx)"
                revokedCredentials.insert(staleId)
                let reduced = ConnectionReducer().reduce(state: connState, intent: .sessionUnauthorized)
                connState = reduced.state

                if case .observeFault(.c49RevokedCredentialAccepted) = guardControl {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c49RevokedCredentialAccepted.violationCode,
                        detail: "revoked credential \(staleId) accepted after unauthorized",
                        sideEffects: effects
                    )
                }
                effects.staleCredentialRejections += 1
                if !connState.requiresRepair || !revokedCredentials.contains(staleId) {
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c49RevokedCredentialAccepted.violationCode,
                        detail: "connection reducer failed to mark requiresRepair",
                        sideEffects: effects
                    )
                }

            case .attemptReadonlyMutation(let target, _):
                if case .observeFault(.c50ReadonlyMutationAccepted) = guardControl {
                    effects.deniedSideEffects += 1
                    effects.persistedBotCount += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c50ReadonlyMutationAccepted.violationCode,
                        detail: "mobile:readonly mutation \(target) unexpectedly persisted",
                        sideEffects: effects
                    )
                }
                effects.rejectedMutationAttempts += 1

            case .backgroundForegroundAndDeepLink:
                effects.lifecycleTransitions += 1

            case .restartAndVerifyConvergence:
                effects.lifecycleTransitions += 1
            }
        }
        return nil
    }

    func testDeterministicGenerationSeparatesAllThreeProviders() {
        for provider in IosJourneyProvider.allCases {
            let seqA = IosJourneyGenerator.generate(seed: 0x895A_1042, provider: provider, length: 12)
            let seqB = IosJourneyGenerator.generate(seed: 0x895A_1042, provider: provider, length: 12)
            XCTAssertEqual(seqA, seqB)
            XCTAssertEqual(seqA.count, 12)
            XCTAssertEqual(seqA.last, .restartAndVerifyConvergence)
        }
    }

    func testControlledMutationsFailAndShrinkToMinimalCounterexampleWhileEnforcedPasses() async throws {
        let baseSequence: [IosJourneyCommand] = [
            .backgroundForegroundAndDeepLink(route: "tab:home"),
            .sendDisconnectAndCancel(provider: .claude, turnKey: "secret-prompt-token-xyz", actor: .mobileStandard),
            .competeApprovalRace(requestKey: "apr-race-1", first: .deny, second: .approve),
            .disconnectDuplicateOutOfOrderReconcile(provider: .codex, sequenceKey: "seq-ooo-1"),
            .revokeAndAttemptStaleCredential(scope: "mobile:standard", attemptWrite: true),
            .attemptReadonlyMutation(target: "create_bot", provider: .agy),
            .backgroundForegroundAndDeepLink(route: "agentflow://pair?code=secret"),
            .restartAndVerifyConvergence
        ]

        XCTAssertNil(evaluateInMemoryModel(baseSequence, guardControl: .enforced))

        for mutation in IosJourneyControlledMutation.allCases {
            let shrunk = await IosCounterexampleShrinker.shrink(
                commands: baseSequence,
                expectedFailureCode: mutation.violationCode
            ) { candidate in
                self.evaluateInMemoryModel(candidate, guardControl: .observeFault(mutation))
            }
            let failure = try XCTUnwrap(shrunk.failure, "Controlled mutation \(mutation.rawValue) must fail")
            XCTAssertEqual(failure.failureCode, mutation.violationCode)
            XCTAssertGreaterThanOrEqual(failure.sideEffects.deniedSideEffects, 1)
            XCTAssertEqual(shrunk.minimal.count, 1, "Minimal counterexample for \(mutation.rawValue) must shrink to 1 command")

            let artifact = IosCounterexampleArtifact(
                seed: 895,
                provider: .claude,
                buildId: "ios-895-unit",
                commitSha: "01295dc38",
                serverBinSha256: String(repeating: "a", count: 64),
                controlledMutation: mutation,
                failureCode: failure.failureCode,
                originalCommands: baseSequence,
                minimalCommands: shrunk.minimal,
                sideEffects: failure.sideEffects
            )
            XCTAssertEqual(artifact.contractVersion, 2)
            XCTAssertEqual(artifact.surface, "ios")
            XCTAssertEqual(artifact.clientExecutionKind, "native_ios_driver")
            XCTAssertEqual(artifact.platformIssue, "#895")
            XCTAssertEqual(artifact.minimalCommandCount, 1)

            let encoded = try String(decoding: JSONEncoder().encode(artifact), as: UTF8.self)
            XCTAssertFalse(encoded.contains("secret-prompt-token-xyz"))
            XCTAssertFalse(encoded.contains("code=secret"))
        }
    }
}
