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
        var decidedApprovals: [String: IosJourneyApprovalAction] = [:]
        var decisionCounts: [String: Int] = [:]
        var storedTokens: [String: String] = ["active-mobile": "cds_active_fixture"]
        var settingsTone = "default"
        var secretsExposed = false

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
                let msgId = "m-\(turnKey)-\(idx)"
                let baseTs = Int64(1000 + idx * 10)
                agUiState = AgUiStateReducer.apply(.runStarted(threadId: "t-1", runId: turnKey, timestamp: baseTs), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageStart(messageId: msgId, role: .assistant, timestamp: baseTs + 1), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: msgId, delta: "partial", timestamp: baseTs + 2), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageEnd(messageId: msgId, timestamp: baseTs + 3), to: agUiState)
                agUiState = AgUiStateReducer.apply(.runError(threadId: "t-1", runId: turnKey, timestamp: baseTs + 4, message: "cancelled", code: "cancelled"), to: agUiState)
                let textBeforeDelayed = agUiState.messages.first(where: { $0.id == msgId })?.text

                if case .observeFault(.c03DelayedChunkRevivesCancelledTurn) = guardControl {
                    agUiState.progressGuard = ProgressLivenessGuard()
                    agUiState.lastRunError = nil
                    if let msgIdx = agUiState.messages.firstIndex(where: { $0.id == msgId }) {
                        agUiState.messages[msgIdx].isFinished = false
                    }
                }

                agUiState = AgUiStateReducer.apply(.runStarted(threadId: "t-1", runId: turnKey, timestamp: baseTs + 5), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: msgId, delta: "delayed-after-cancel", timestamp: baseTs + 6), to: agUiState)
                agUiState = AgUiStateReducer.apply(
                    .agentTurnProgress(
                        AgentTurnProgressEvent(sessionId: "t-1", turnId: turnKey, label: "zombie-progress", phase: "running"),
                        timestamp: baseTs + 7
                    ),
                    to: agUiState
                )

                let textAfterDelayed = agUiState.messages.first(where: { $0.id == msgId })?.text
                if agUiState.isRunning || textAfterDelayed != textBeforeDelayed || agUiState.liveProgressLabel != nil {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c03DelayedChunkRevivesCancelledTurn.violationCode,
                        detail: "delayed chunk revived cancelled turn \(turnKey) running=\(agUiState.isRunning)",
                        sideEffects: effects
                    )
                }

            case .competeApprovalRace(let requestKey, let first, let second):
                decidedApprovals[requestKey] = first
                decisionCounts[requestKey] = 1
                effects.approvalDecisions += 1
                let enforceSingleDecision = guardControl != .observeFault(.c17ApprovalRaceAcceptsSecondDecision)
                if !enforceSingleDecision {
                    decidedApprovals[requestKey] = second
                    decisionCounts[requestKey, default: 0] += 1
                    effects.approvalDecisions += 1
                } else {
                    effects.rejectedMutationAttempts += 1
                }
                if decidedApprovals[requestKey] != first || decisionCounts[requestKey] != 1 {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c17ApprovalRaceAcceptsSecondDecision.violationCode,
                        detail: "second competing decision \(second.rawValue) mutated terminal decision \(first.rawValue)",
                        sideEffects: effects
                    )
                }

            case .disconnectDuplicateOutOfOrderReconcile(let provider, let sequenceKey):
                effects.offlineDisconnects += 1
                effects.retryAttempts += 1
                effects.providerInvocations[provider.rawValue, default: 0] += 1
                effects.totalProviderInvocations += 1
                let msgId = "m-\(sequenceKey)-\(idx)"
                let baseTs = Int64(2000 + idx * 10)
                agUiState = AgUiStateReducer.apply(.runStarted(threadId: "t-1", runId: sequenceKey, timestamp: baseTs), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageStart(messageId: msgId, role: .assistant, timestamp: baseTs + 1), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: msgId, delta: "done", timestamp: baseTs + 2), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageEnd(messageId: msgId, timestamp: baseTs + 3), to: agUiState)
                agUiState = AgUiStateReducer.apply(.runFinished(threadId: "t-1", runId: sequenceKey, timestamp: baseTs + 4, outcome: .success, interrupt: nil, result: nil), to: agUiState)
                let finalText = agUiState.messages.first(where: { $0.id == msgId })?.text

                if case .observeFault(.c45ReconnectRegressesCompletedState) = guardControl {
                    agUiState.progressGuard = ProgressLivenessGuard()
                    if let msgIdx = agUiState.messages.firstIndex(where: { $0.id == msgId }) {
                        agUiState.messages[msgIdx].isFinished = false
                    }
                }

                agUiState = AgUiStateReducer.apply(.runFinished(threadId: "t-1", runId: sequenceKey, timestamp: baseTs + 4, outcome: .success, interrupt: nil, result: nil), to: agUiState)
                agUiState = AgUiStateReducer.apply(.runStarted(threadId: "t-1", runId: sequenceKey, timestamp: baseTs), to: agUiState)
                agUiState = AgUiStateReducer.apply(.stepStarted(threadId: "t-1", runId: sequenceKey, stepName: "stale-step", timestamp: baseTs + 1), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: msgId, delta: "duplicate-ooo", timestamp: baseTs + 2), to: agUiState)

                let currentMsg = agUiState.messages.first(where: { $0.id == msgId })
                if agUiState.isRunning || !agUiState.activeSteps.isEmpty || currentMsg?.text != finalText || currentMsg?.isFinished != true {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c45ReconnectRegressesCompletedState.violationCode,
                        detail: "out-of-order replay regressed completed run \(sequenceKey)",
                        sideEffects: effects
                    )
                }

            case .revokeAndAttemptStaleCredential(let scope, _):
                let staleKey = "tok-\(scope)-\(idx)"
                storedTokens[staleKey] = "cds_ephemeral_\(idx)"
                let enforceRevocationGuard = guardControl != .observeFault(.c49RevokedCredentialAccepted)
                var stepConn = connState
                let staleStatus: Int
                if enforceRevocationGuard {
                    staleStatus = 401
                    storedTokens.removeValue(forKey: staleKey)
                    stepConn = ConnectionReducer().reduce(state: stepConn, intent: .sessionUnauthorized).state
                    effects.staleCredentialRejections += 1
                } else {
                    staleStatus = 200
                }
                connState = stepConn
                if staleStatus != 401 || !connState.requiresRepair || storedTokens[staleKey] != nil {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c49RevokedCredentialAccepted.violationCode,
                        detail: "revoked credential \(staleKey) remained valid status=\(staleStatus)",
                        sideEffects: effects
                    )
                }

            case .attemptReadonlyMutation(let target, _):
                let beforeBots = effects.persistedBotCount
                let beforeTone = settingsTone
                let enforceReadonly = guardControl != .observeFault(.c50ReadonlyMutationAccepted)
                let status: Int
                if enforceReadonly {
                    status = 403
                    effects.rejectedMutationAttempts += 1
                } else {
                    status = 200
                    switch target {
                    case "patch_settings":
                        settingsTone = "mutated"
                    case "read_secrets":
                        secretsExposed = true
                    default:
                        effects.persistedBotCount += 1
                    }
                }
                let mutated = effects.persistedBotCount != beforeBots || settingsTone != beforeTone || secretsExposed
                if status < 400 || mutated {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c50ReadonlyMutationAccepted.violationCode,
                        detail: "mobile:readonly target \(target) returned \(status) mutated=\(mutated)",
                        sideEffects: effects
                    )
                }

            case .backgroundForegroundAndDeepLink:
                effects.lifecycleTransitions += 1

            case .restartAndVerifyConvergence:
                effects.lifecycleTransitions += 1
            }
        }
        return nil
    }

    func testDeterministicGenerationSeparatesAllThreeProvidersAndPassesInMemoryModel() {
        for (offset, provider) in IosJourneyProvider.allCases.enumerated() {
            let seed: UInt64 = 0x895A_1042 + UInt64(offset)
            let seqA = IosJourneyGenerator.generate(seed: seed, provider: provider, length: 12)
            let seqB = IosJourneyGenerator.generate(seed: seed, provider: provider, length: 12)
            XCTAssertEqual(seqA, seqB)
            XCTAssertEqual(seqA.count, 12)
            XCTAssertEqual(seqA.last, .restartAndVerifyConvergence)
            XCTAssertNil(evaluateInMemoryModel(seqA, guardControl: .enforced))
        }
    }

    func testRedactionPreventsHexSuffixAndFreeformScopeTargetBypass() throws {
        let validHex = "redacted-turn-0123456789ab"
        XCTAssertEqual(IosJourneyRedactor.redactValue(field: "turn", raw: validHex), validHex)

        let nonHexBypass = "redacted-turn-zzzzzzzzzzzz"
        let rehashedNonHex = IosJourneyRedactor.redactValue(field: "turn", raw: nonHexBypass)
        XCTAssertNotEqual(rehashedNonHex, nonHexBypass)
        XCTAssertTrue(rehashedNonHex.hasPrefix("redacted-turn-"))
        XCTAssertEqual(rehashedNonHex.count, "redacted-turn-".count + 12)

        let nonAsciiBypass = "redacted-turn-0123456789a!"
        XCTAssertNotEqual(IosJourneyRedactor.redactValue(field: "turn", raw: nonAsciiBypass), nonAsciiBypass)

        let secretScopeCmd = IosJourneyCommand.revokeAndAttemptStaleCredential(
            scope: "cds_secret_token_987654",
            attemptWrite: true
        )
        let redactedScopeCmd = IosJourneyRedactor.redactCommand(secretScopeCmd)
        let scopeJson = try String(decoding: JSONEncoder().encode(redactedScopeCmd), as: UTF8.self)
        XCTAssertFalse(scopeJson.contains("cds_secret_token_987654"))
        XCTAssertTrue(scopeJson.contains("redacted-scope-"))

        let secretTargetCmd = IosJourneyCommand.attemptReadonlyMutation(
            target: "Bearer_secret_api_key_xyz",
            provider: .claude
        )
        let redactedTargetCmd = IosJourneyRedactor.redactCommand(secretTargetCmd)
        let targetJson = try String(decoding: JSONEncoder().encode(redactedTargetCmd), as: UTF8.self)
        XCTAssertFalse(targetJson.contains("Bearer_secret_api_key_xyz"))
        XCTAssertTrue(targetJson.contains("redacted-target-"))
        XCTAssertFalse(secretTargetCmd.kindTag.contains("Bearer_secret_api_key_xyz"))

        let allowedScope = IosJourneyRedactor.redactCommand(
            .revokeAndAttemptStaleCredential(scope: "mobile:readonly", attemptWrite: false)
        )
        XCTAssertEqual(allowedScope, .revokeAndAttemptStaleCredential(scope: "mobile:readonly", attemptWrite: false))

        let allowedTarget = IosJourneyRedactor.redactCommand(
            .attemptReadonlyMutation(target: "patch_settings", provider: .codex)
        )
        XCTAssertEqual(allowedTarget, .attemptReadonlyMutation(target: "patch_settings", provider: .codex))
    }

    func testControlledMutationsFailAndShrinkToMinimalCounterexampleWhileEnforcedPasses() async throws {
        let baseSequence: [IosJourneyCommand] = [
            .backgroundForegroundAndDeepLink(route: "tab:home"),
            .sendDisconnectAndCancel(provider: .claude, turnKey: "secret-prompt-token-xyz", actor: .mobileReadonly),
            .sendDisconnectAndCancel(provider: .claude, turnKey: "secret-prompt-token-std", actor: .mobileStandard),
            .competeApprovalRace(requestKey: "apr-race-1", first: .deny, second: .approve),
            .disconnectDuplicateOutOfOrderReconcile(provider: .codex, sequenceKey: "seq-ooo-1"),
            .revokeAndAttemptStaleCredential(scope: "mobile:standard", attemptWrite: true),
            .attemptReadonlyMutation(target: "create_bot", provider: .agy),
            .attemptReadonlyMutation(target: "patch_settings", provider: .claude),
            .attemptReadonlyMutation(target: "read_secrets", provider: .codex),
            .backgroundForegroundAndDeepLink(route: "agentflow://pair?code=secret"),
            .restartAndVerifyConvergence
        ]

        XCTAssertNil(evaluateInMemoryModel(baseSequence, guardControl: .enforced))

        let commitSha = ProcessInfo.processInfo.environment["AFDESK_COMMIT_SHA"] ?? "unit-fixture-head"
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
                commitSha: commitSha,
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
            XCTAssertFalse(encoded.contains("secret-prompt-token-std"))
            XCTAssertFalse(encoded.contains("code=secret"))

            let replayedFailure = evaluateInMemoryModel(shrunk.minimal, guardControl: .observeFault(mutation))
            XCTAssertEqual(replayedFailure?.failureCode, mutation.violationCode)
            XCTAssertNil(evaluateInMemoryModel(shrunk.minimal, guardControl: .enforced))
        }
    }

    func testReplayVerdictEnforcesContract45OrderSameBuildAndSignatureFailClosed() throws {
        XCTAssertEqual(IosJourneyReplayVerdict.fixedPass.exitCode, 0)
        XCTAssertEqual(IosJourneyReplayVerdict.reproduced.exitCode, 1)
        XCTAssertEqual(IosJourneyReplayVerdict.harnessError.exitCode, 2)
        XCTAssertEqual(IosJourneyReplayVerdict.differentFailure.exitCode, 3)
        XCTAssertEqual(IosJourneyReplayVerdict.flakyPass.exitCode, 4)
        XCTAssertEqual(IosJourneyReplayVerdict.signatureRejected.exitCode, 5)
        XCTAssertEqual(IosJourneyReplayVerdict.untrustedLocal.exitCode, 6)

        let rawSecret = "unit-secret-key-material-895"
        let signingKey = try XCTUnwrap(IosJourneySigningKey(keyId: "key-ios-895", secretString: rawSecret))
        let wrongKey = try XCTUnwrap(IosJourneySigningKey(keyId: "key-ios-895", secretString: "wrong-secret-material"))
        XCTAssertFalse(String(reflecting: signingKey).contains(rawSecret))
        XCTAssertFalse(String(describing: signingKey).contains(rawSecret))
        XCTAssertTrue(String(describing: signingKey).contains("<redacted>"))

        let shaOld = String(repeating: "a", count: 64)
        let shaNew = String(repeating: "b", count: 64)
        let runnerShaOld = String(repeating: "c", count: 64)
        let runnerShaNew = String(repeating: "d", count: 64)
        let unsignedArtifact = IosCounterexampleArtifact(
            seed: 895,
            provider: .codex,
            buildId: "build-old",
            commitSha: "commit-old",
            serverBinSha256: shaOld,
            controlledMutation: .c17ApprovalRaceAcceptsSecondDecision,
            failureCode: IosJourneyControlledMutation.c17ApprovalRaceAcceptsSecondDecision.violationCode,
            originalCommands: [.competeApprovalRace(requestKey: "apr-1", first: .deny, second: .approve)],
            minimalCommands: [.competeApprovalRace(requestKey: "apr-1", first: .deny, second: .approve)],
            sideEffects: IosJourneySideEffects(deniedSideEffects: 1)
        )
        let artifact = try unsignedArtifact.signed(using: signingKey)
        let sameBuildCurrent = try IosCurrentRunProvenance.createSigned(
            commitSha: "commit-old",
            buildId: "build-old",
            serverBinSha256: shaOld,
            runnerBinSha256: runnerShaOld,
            signingKey: signingKey
        )
        let metadataOnlyCurrent = try IosCurrentRunProvenance.createSigned(
            commitSha: "commit-new-meta-only",
            buildId: "build-new-meta-only",
            serverBinSha256: shaOld,
            runnerBinSha256: runnerShaNew,
            signingKey: signingKey
        )
        let crossBuildCurrent = try IosCurrentRunProvenance.createSigned(
            commitSha: "commit-new",
            buildId: "build-new",
            serverBinSha256: shaNew,
            runnerBinSha256: runnerShaNew,
            signingKey: signingKey
        )

        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: sameBuildCurrent,
                signingKey: signingKey,
                currentFailureCode: artifact.failureCode,
                mode: .sameBuildOnly
            ),
            .reproduced
        )

        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: sameBuildCurrent,
                signingKey: signingKey,
                currentFailureCode: IosJourneyControlledMutation.c49RevokedCredentialAccepted.violationCode,
                mode: .sameBuildOnly
            ),
            .differentFailure
        )

        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: sameBuildCurrent,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .sameBuildOnly
            ),
            .flakyPass
        )

        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: metadataOnlyCurrent,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .flakyPass
        )

        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: crossBuildCurrent,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .sameBuildOnly
            ),
            .harnessError
        )

        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: crossBuildCurrent,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: false
            ),
            .harnessError
        )

        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: crossBuildCurrent,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .fixedPass
        )

        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: crossBuildCurrent,
                signingKey: nil,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .untrustedLocal
        )

        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: crossBuildCurrent,
                signingKey: wrongKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .signatureRejected
        )

        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: unsignedArtifact,
                currentRun: crossBuildCurrent,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .signatureRejected
        )

        let tamperedCurrentRun = IosCurrentRunProvenance(
            authority: crossBuildCurrent.authority,
            surface: crossBuildCurrent.surface,
            clientExecutionKind: crossBuildCurrent.clientExecutionKind,
            platformIssue: crossBuildCurrent.platformIssue,
            commitSha: "tampered-commit",
            buildId: crossBuildCurrent.buildId,
            serverBinSha256: crossBuildCurrent.serverBinSha256,
            runnerBinSha256: crossBuildCurrent.runnerBinSha256,
            keyId: crossBuildCurrent.keyId,
            runMac: crossBuildCurrent.runMac
        )
        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: tamperedCurrentRun,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .signatureRejected
        )

        let nonClassACurrentRun = try IosCurrentRunProvenance.createSigned(
            authority: "exploration_mcp",
            commitSha: "commit-new",
            buildId: "build-new",
            serverBinSha256: shaNew,
            runnerBinSha256: runnerShaNew,
            signingKey: signingKey
        )
        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: nonClassACurrentRun,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .signatureRejected
        )

        let syntheticClientCurrentRun = try IosCurrentRunProvenance.createSigned(
            clientExecutionKind: "offline_mock_dom",
            commitSha: "commit-new",
            buildId: "build-new",
            serverBinSha256: shaNew,
            runnerBinSha256: runnerShaNew,
            signingKey: signingKey
        )
        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: artifact,
                currentRun: syntheticClientCurrentRun,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .harnessError
        )

        let rawData = try JSONEncoder().encode(unsignedArtifact)
        var v1Dict = try XCTUnwrap(JSONSerialization.jsonObject(with: rawData) as? [String: Any])
        v1Dict["contractVersion"] = 1
        let v1Data = try JSONSerialization.data(withJSONObject: v1Dict)
        let v1Artifact = try JSONDecoder().decode(IosCounterexampleArtifact.self, from: v1Data)
        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: v1Artifact,
                currentRun: crossBuildCurrent,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .harnessError
        )

        let signedRawData = try JSONEncoder().encode(artifact)
        var tamperedVersionDict = try XCTUnwrap(JSONSerialization.jsonObject(with: signedRawData) as? [String: Any])
        tamperedVersionDict["contractVersion"] = 1
        let tamperedVersionData = try JSONSerialization.data(withJSONObject: tamperedVersionDict)
        let tamperedVersionArtifact = try JSONDecoder().decode(IosCounterexampleArtifact.self, from: tamperedVersionData)
        XCTAssertEqual(tamperedVersionArtifact.verifyProvenance(using: signingKey), .rejected)
        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: tamperedVersionArtifact,
                currentRun: crossBuildCurrent,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .signatureRejected
        )

        var tamperedSurfaceDict = try XCTUnwrap(JSONSerialization.jsonObject(with: signedRawData) as? [String: Any])
        tamperedSurfaceDict["surface"] = "web"
        let tamperedSurfaceData = try JSONSerialization.data(withJSONObject: tamperedSurfaceDict)
        let tamperedSurfaceArtifact = try JSONDecoder().decode(IosCounterexampleArtifact.self, from: tamperedSurfaceData)
        XCTAssertEqual(tamperedSurfaceArtifact.verifyProvenance(using: signingKey), .rejected)
        XCTAssertEqual(
            IosJourneyReplayEvaluator.evaluate(
                past: tamperedSurfaceArtifact,
                currentRun: crossBuildCurrent,
                signingKey: signingKey,
                currentFailureCode: nil,
                mode: .allowCrossBuildFixVerification,
                repeatConfirmed: true
            ),
            .signatureRejected
        )
    }
}
