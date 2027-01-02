package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiRole
import com.agentflow.mobile.core.agui.AgUiRunOutcome
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.model.ApprovalDispatchOutcomeKind
import com.agentflow.mobile.core.model.ApprovalLifecycleState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.journey.AndroidCounterexampleArtifact
import com.agentflow.mobile.core.model.journey.AndroidCounterexampleShrinker
import com.agentflow.mobile.core.model.journey.AndroidCurrentRunProvenance
import com.agentflow.mobile.core.model.journey.AndroidJourneyActor
import com.agentflow.mobile.core.model.journey.AndroidJourneyApprovalAction
import com.agentflow.mobile.core.model.journey.AndroidJourneyCommand
import com.agentflow.mobile.core.model.journey.AndroidJourneyControlledMutation
import com.agentflow.mobile.core.model.journey.AndroidJourneyGenerator
import com.agentflow.mobile.core.model.journey.AndroidJourneyGuardControl
import com.agentflow.mobile.core.model.journey.AndroidJourneyProvider
import com.agentflow.mobile.core.model.journey.AndroidJourneyRedactor
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayJudge
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayMode
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayVerdict
import com.agentflow.mobile.core.model.journey.AndroidJourneySideEffects
import com.agentflow.mobile.core.model.journey.AndroidJourneySigningKey
import com.agentflow.mobile.core.model.journey.AndroidStateJourneyContract
import com.agentflow.mobile.core.model.journey.AndroidJourneyFailure
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.repository.SessionExpiry
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import okhttp3.Request
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.Timeout

class AndroidStateJourneyContractTest {

    @get:Rule
    val testTimeout: Timeout = Timeout.seconds(30)

    private val json = Json { encodeDefaults = true }

    private fun evaluateAndroidStackModel(
        commands: List<AndroidJourneyCommand>,
        guardControl: AndroidJourneyGuardControl,
    ): AndroidJourneyFailure? {
        var effects = AndroidJourneySideEffects()
        var agUiState = AgUiStreamState()
        val approvalLedger = ApprovalDispatchLedger()
        val decidedApprovals = mutableMapOf<String, AndroidJourneyApprovalAction>()
        val decisionCounts = mutableMapOf<String, Int>()
        var settingsTone = "default"
        var secretsExposed = false

        for ((idx, cmd) in commands.withIndex()) {
            when (cmd) {
                is AndroidJourneyCommand.SendDisconnectAndCancel -> {
                    if (cmd.actor == AndroidJourneyActor.MOBILE_READONLY) {
                        effects = effects.copy(rejectedMutationAttempts = effects.rejectedMutationAttempts + 1)
                        continue
                    }
                    effects = effects.incrementProvider(cmd.provider).copy(
                        offlineDisconnects = effects.offlineDisconnects + 1,
                    )
                    val msgId = "m-${cmd.turnKey}-$idx"
                    val baseTs = 1000L + idx * 10L
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunStarted(threadId = "t-1", runId = cmd.turnKey, timestamp = baseTs),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageStart(messageId = msgId, role = AgUiRole.ASSISTANT, timestamp = baseTs + 1),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageContent(messageId = msgId, delta = "partial", timestamp = baseTs + 2),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageEnd(messageId = msgId, timestamp = baseTs + 3),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunError(
                            threadId = "t-1",
                            runId = cmd.turnKey,
                            message = "cancelled",
                            code = "cancelled",
                            timestamp = baseTs + 4,
                        ),
                    )
                    val textBeforeDelayed = agUiState.messages.firstOrNull { it.messageId == msgId }?.content

                    if (guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C03_DELAYED_CHUNK_REVIVES_CANCELLED_TURN)) {
                        agUiState = agUiState.copy(
                            terminalRunIds = persistentSetOf(),
                            terminalMessageIds = persistentSetOf(),
                            lastError = null,
                            messages = agUiState.messages.map { msg ->
                                if (msg.messageId == msgId) msg.copy(completed = false) else msg
                            }.toImmutableList(),
                        )
                    }

                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunStarted(threadId = "t-1", runId = cmd.turnKey, timestamp = baseTs + 5),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageContent(messageId = msgId, delta = "delayed-after-cancel", timestamp = baseTs + 6),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TurnProgress(
                            sessionId = "t-1",
                            turnId = cmd.turnKey,
                            label = "zombie-progress",
                            phase = "running",
                            timestamp = baseTs + 7,
                        ),
                    )

                    val textAfterDelayed = agUiState.messages.firstOrNull { it.messageId == msgId }?.content
                    if (agUiState.isRunning || textAfterDelayed != textBeforeDelayed || agUiState.liveProgressLabel != null) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C03_DELAYED_CHUNK_REVIVES_CANCELLED_TURN.violationCode,
                            detail = "delayed chunk revived cancelled turn running=${agUiState.isRunning}",
                            sideEffects = effects,
                        )
                    }
                }

                is AndroidJourneyCommand.CompeteApprovalRace -> {
                    val approvalId = "${cmd.requestKey}-$idx"
                    val gen = approvalLedger.tryBeginFlightForGeneration(approvalId)
                    assertNotNull(gen)
                    val recId = approvalLedger.beginNetworkDispatchForGeneration(approvalId, cmd.first.wire, gen)
                    assertNotNull(recId)
                    approvalLedger.completeNetworkDispatch(
                        recordId = recId!!,
                        approvalId = approvalId,
                        outcome = ApprovalDispatchOutcomeKind.ACCEPTED,
                        httpStatus = 200,
                        errorCode = null,
                        nextState = ApprovalLifecycleState.ACCEPTED_AWAITING_SNAPSHOT,
                        expectedGeneration = gen,
                    )
                    decidedApprovals[approvalId] = cmd.first
                    decisionCounts[approvalId] = 1
                    effects = effects.copy(approvalDecisions = effects.approvalDecisions + 1)

                    val enforceSingleDecision =
                        guardControl != AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C17_APPROVAL_RACE_ACCEPTS_SECOND_DECISION)
                    val alreadyTerminal = approvalLedger.stateOf(approvalId) in setOf(
                        ApprovalLifecycleState.ACCEPTED_AWAITING_SNAPSHOT,
                        ApprovalLifecycleState.TERMINAL_CONFLICT,
                        ApprovalLifecycleState.REFUSED,
                    )
                    if (enforceSingleDecision && alreadyTerminal) {
                        approvalLedger.recordBlockedBeforeDispatch(
                            approvalId = approvalId,
                            action = cmd.second.wire,
                            nextState = ApprovalLifecycleState.TERMINAL_CONFLICT,
                            httpStatus = 409,
                            errorCode = "approval_already_resolved",
                        )
                        effects = effects.copy(rejectedMutationAttempts = effects.rejectedMutationAttempts + 1)
                    } else {
                        decidedApprovals[approvalId] = cmd.second
                        decisionCounts[approvalId] = (decisionCounts[approvalId] ?: 0) + 1
                        effects = effects.copy(approvalDecisions = effects.approvalDecisions + 1)
                    }

                    if (decidedApprovals[approvalId] != cmd.first || decisionCounts[approvalId] != 1) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C17_APPROVAL_RACE_ACCEPTS_SECOND_DECISION.violationCode,
                            detail = "second competing decision ${cmd.second.wire} mutated terminal decision ${cmd.first.wire}",
                            sideEffects = effects,
                        )
                    }
                }

                is AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile -> {
                    effects = effects.incrementProvider(cmd.provider).copy(
                        offlineDisconnects = effects.offlineDisconnects + 1,
                        retryAttempts = effects.retryAttempts + 1,
                    )
                    val msgId = "m-${cmd.sequenceKey}-$idx"
                    val baseTs = 2000L + idx * 10L
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunStarted(threadId = "t-1", runId = cmd.sequenceKey, timestamp = baseTs),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageStart(messageId = msgId, role = AgUiRole.ASSISTANT, timestamp = baseTs + 1),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageContent(messageId = msgId, delta = "done", timestamp = baseTs + 2),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageEnd(messageId = msgId, timestamp = baseTs + 3),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunFinished(
                            threadId = "t-1",
                            runId = cmd.sequenceKey,
                            outcome = AgUiRunOutcome.SUCCESS,
                            interrupt = null,
                            result = null,
                            timestamp = baseTs + 4,
                        ),
                    )
                    val finalText = agUiState.messages.firstOrNull { it.messageId == msgId }?.content

                    if (guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C45_RECONNECT_REGRESSES_COMPLETED_STATE)) {
                        agUiState = agUiState.copy(
                            terminalRunIds = persistentSetOf(),
                            terminalMessageIds = persistentSetOf(),
                            messages = agUiState.messages.map { msg ->
                                if (msg.messageId == msgId) msg.copy(completed = false) else msg
                            }.toImmutableList(),
                        )
                    }

                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunFinished(
                            threadId = "t-1",
                            runId = cmd.sequenceKey,
                            outcome = AgUiRunOutcome.SUCCESS,
                            interrupt = null,
                            result = null,
                            timestamp = baseTs + 4,
                        ),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunStarted(threadId = "t-1", runId = cmd.sequenceKey, timestamp = baseTs),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.StepStarted(threadId = "t-1", runId = cmd.sequenceKey, stepName = "stale-step", timestamp = baseTs + 1),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageContent(messageId = msgId, delta = "duplicate-ooo", timestamp = baseTs + 2),
                    )

                    val currentMsg = agUiState.messages.firstOrNull { it.messageId == msgId }
                    if (agUiState.isRunning || agUiState.activeSteps.isNotEmpty() || currentMsg?.content != finalText || currentMsg?.completed != true) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C45_RECONNECT_REGRESSES_COMPLETED_STATE.violationCode,
                            detail = "out-of-order replay regressed completed run",
                            sideEffects = effects,
                        )
                    }
                }

                is AndroidJourneyCommand.RevokeAndAttemptStaleCredential -> {
                    val enforceRevocation =
                        guardControl != AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C49_REVOKED_CREDENTIAL_ACCEPTED)
                    MockWebServer().use { server ->
                        server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))
                        server.enqueue(MockResponse().setResponseCode(200).setBody("""{"ok":true}"""))
                        val baseUrl = server.url("/").toString().trimEnd('/')
                        val registry = ActiveHostRegistry()
                        val expiry = SessionExpiry()
                        val host = HostProfile(
                            id = "h-$idx",
                            displayName = "local",
                            baseUrl = baseUrl,
                            transportKind = TailscaleTransportKind.LAN_FALLBACK,
                            scope = cmd.scope,
                            pairedAtEpochMs = 100L + idx,
                            isActive = true,
                        )
                        registry.addUnauthorizedListener { endpoint ->
                            if (endpoint.hostId == host.id) {
                                expiry.expire(host)
                            }
                        }
                        registry.update(baseUrl, "cds_stale_$idx", hostId = host.id, pairedAtEpochMs = host.pairedAtEpochMs)
                        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
                        try {
                            client.newCall(
                                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
                            ).execute().use { first ->
                                assertEquals(401, first.code)
                            }
                            if (!enforceRevocation) {
                                registry.update(baseUrl, "cds_stale_$idx", hostId = null, pairedAtEpochMs = 0L)
                            }
                            val followUpCode = client.newCall(
                                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/rooms").build(),
                            ).execute().use { it.code }
                            val revokedStateOk = registry.snapshot()?.isRevoked == true && expiry.isExpired(host)
                            if (followUpCode != 401 || server.requestCount != 1 || !revokedStateOk) {
                                effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                                return AndroidJourneyFailure(
                                    stepIndex = idx,
                                    failureCode = AndroidJourneyControlledMutation.C49_REVOKED_CREDENTIAL_ACCEPTED.violationCode,
                                    detail = "revoked credential status=$followUpCode requests=${server.requestCount} revoked=$revokedStateOk",
                                    sideEffects = effects,
                                )
                            }
                            effects = effects.copy(staleCredentialRejections = effects.staleCredentialRejections + 1)
                        } finally {
                            client.dispatcher.executorService.shutdownNow()
                            client.connectionPool.evictAll()
                        }
                    }
                }

                is AndroidJourneyCommand.AttemptReadonlyMutation -> {
                    val beforeBots = effects.persistedBotCount
                    val beforeTone = settingsTone
                    val enforceReadonly =
                        guardControl != AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C50_READONLY_MUTATION_ACCEPTED)
                    val status = if (enforceReadonly) {
                        effects = effects.copy(rejectedMutationAttempts = effects.rejectedMutationAttempts + 1)
                        403
                    } else {
                        when (cmd.target) {
                            "patch_settings" -> settingsTone = "mutated"
                            "read_secrets" -> secretsExposed = true
                            else -> effects = effects.copy(persistedBotCount = effects.persistedBotCount + 1)
                        }
                        200
                    }
                    val mutated = effects.persistedBotCount != beforeBots || settingsTone != beforeTone || secretsExposed
                    if (status < 400 || mutated) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C50_READONLY_MUTATION_ACCEPTED.violationCode,
                            detail = "mobile:readonly target=${AndroidJourneyRedactor.redactTarget(cmd.target)} status=$status mutated=$mutated",
                            sideEffects = effects,
                        )
                    }
                }

                is AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink -> {
                    effects = effects.copy(lifecycleTransitions = effects.lifecycleTransitions + 1)
                }

                AndroidJourneyCommand.RestartAndVerifyConvergence -> {
                    effects = effects.copy(lifecycleTransitions = effects.lifecycleTransitions + 1)
                }
            }
        }
        return null
    }

    @Test
    fun deterministicGenerationSeparatesAllThreeProvidersAndPassesAndroidModel() {
        val testProviders = listOf(
            AndroidJourneyProvider("claude"),
            AndroidJourneyProvider("codex"),
            AndroidJourneyProvider("agy"),
        )
        for ((offset, provider) in testProviders.withIndex()) {
            val seed = 0x893A_1042UL + offset.toULong()
            val seqA = AndroidJourneyGenerator.generate(seed = seed, provider = provider, length = 12)
            val seqB = AndroidJourneyGenerator.generate(seed = seed, provider = provider, length = 12)
            assertEquals(seqA, seqB)
            assertEquals(12, seqA.size)
            assertEquals(AndroidJourneyCommand.RestartAndVerifyConvergence, seqA.last())
            assertNull(evaluateAndroidStackModel(seqA, AndroidJourneyGuardControl.Enforced))
        }
    }

    @Test
    fun redactionPreventsHexSuffixAndFreeformScopeTargetBypass() {
        val validHex = "redacted-turn-0123456789ab"
        assertEquals(validHex, AndroidJourneyRedactor.redactValue("turn", validHex))

        val nonHexBypass = "redacted-turn-zzzzzzzzzzzz"
        val rehashed = AndroidJourneyRedactor.redactValue("turn", nonHexBypass)
        assertNotEquals(nonHexBypass, rehashed)
        assertTrue(rehashed.startsWith("redacted-turn-"))
        assertEquals("redacted-turn-".length + 12, rehashed.length)

        val nonAsciiBypass = "redacted-turn-0123456789a!"
        assertNotEquals(nonAsciiBypass, AndroidJourneyRedactor.redactValue("turn", nonAsciiBypass))

        val secretScope = AndroidJourneyCommand.RevokeAndAttemptStaleCredential(
            scope = "cds_secret_token_987654",
            attemptWrite = true,
        )
        val scopeJson = json.encodeToString<AndroidJourneyCommand>(AndroidJourneyRedactor.redactCommand(secretScope))
        assertFalse(scopeJson.contains("cds_secret_token_987654"))
        assertTrue(scopeJson.contains("redacted-scope-"))

        val secretTarget = AndroidJourneyCommand.AttemptReadonlyMutation(
            target = "Bearer_secret_api_key_xyz",
            provider = AndroidJourneyProvider("claude"),
        )
        val targetJson = json.encodeToString<AndroidJourneyCommand>(AndroidJourneyRedactor.redactCommand(secretTarget))
        assertFalse(targetJson.contains("Bearer_secret_api_key_xyz"))
        assertTrue(targetJson.contains("redacted-target-"))
        assertFalse(secretTarget.kindTag.contains("Bearer_secret_api_key_xyz"))

        val allowedScope = AndroidJourneyRedactor.redactCommand(
            AndroidJourneyCommand.RevokeAndAttemptStaleCredential(scope = "mobile:readonly", attemptWrite = false),
        )
        assertEquals(
            AndroidJourneyCommand.RevokeAndAttemptStaleCredential(scope = "mobile:readonly", attemptWrite = false),
            allowedScope,
        )

        val allowedTarget = AndroidJourneyRedactor.redactCommand(
            AndroidJourneyCommand.AttemptReadonlyMutation(target = "patch_settings", provider = AndroidJourneyProvider("codex")),
        )
        assertEquals(
            AndroidJourneyCommand.AttemptReadonlyMutation(target = "patch_settings", provider = AndroidJourneyProvider("codex")),
            allowedTarget,
        )
    }

    @Test
    fun controlledMutationsFailAndShrinkToMinimalCounterexampleWhileEnforcedPasses() = runBlocking(Dispatchers.Default) {
        val baseSequence = listOf(
            AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink(route = "tab:home"),
            AndroidJourneyCommand.SendDisconnectAndCancel(
                provider = AndroidJourneyProvider("claude"),
                turnKey = "secret-prompt-token-xyz",
                actor = AndroidJourneyActor.MOBILE_READONLY,
            ),
            AndroidJourneyCommand.SendDisconnectAndCancel(
                provider = AndroidJourneyProvider("claude"),
                turnKey = "secret-prompt-token-std",
                actor = AndroidJourneyActor.MOBILE_STANDARD,
            ),
            AndroidJourneyCommand.CompeteApprovalRace(
                requestKey = "apr-race-1",
                first = AndroidJourneyApprovalAction.DENY,
                second = AndroidJourneyApprovalAction.APPROVE,
            ),
            AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile(
                provider = AndroidJourneyProvider("codex"),
                sequenceKey = "seq-ooo-1",
            ),
            AndroidJourneyCommand.RevokeAndAttemptStaleCredential(
                scope = "mobile:standard",
                attemptWrite = true,
            ),
            AndroidJourneyCommand.AttemptReadonlyMutation(
                target = "create_bot",
                provider = AndroidJourneyProvider("agy"),
            ),
            AndroidJourneyCommand.AttemptReadonlyMutation(
                target = "patch_settings",
                provider = AndroidJourneyProvider("claude"),
            ),
            AndroidJourneyCommand.AttemptReadonlyMutation(
                target = "read_secrets",
                provider = AndroidJourneyProvider("codex"),
            ),
            AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink(route = "afdesk-pair://v1?code=secret"),
            AndroidJourneyCommand.RestartAndVerifyConvergence,
        )

        assertNull(evaluateAndroidStackModel(baseSequence, AndroidJourneyGuardControl.Enforced))

        val signingKey = AndroidJourneySigningKey("ci-key-1", "test-hmac-secret-bytes".toByteArray())
        assertFalse(signingKey.toString().contains("test-hmac-secret-bytes"))

        for (mutation in AndroidJourneyControlledMutation.entries) {
            val shrunk = AndroidCounterexampleShrinker.shrink(
                commands = baseSequence,
                expectedFailureCode = mutation.violationCode,
            ) { candidate ->
                evaluateAndroidStackModel(candidate, AndroidJourneyGuardControl.ObserveFault(mutation))
            }
            val failure = requireNotNull(shrunk.failure)
            assertEquals(mutation.violationCode, failure.failureCode)
            assertTrue(failure.sideEffects.deniedSideEffects >= 1)
            assertEquals(1, shrunk.minimal.size)

            val replayFailure = evaluateAndroidStackModel(shrunk.minimal, AndroidJourneyGuardControl.ObserveFault(mutation))
            assertEquals(mutation.violationCode, replayFailure?.failureCode)

            val artifact = AndroidCounterexampleArtifact.create(
                seed = 893L,
                provider = AndroidJourneyProvider("claude"),
                buildId = "android-893-unit",
                commitSha = "unit-fixture-head",
                serverBinSha256 = "a".repeat(64),
                controlledMutation = mutation,
                failureCode = failure.failureCode,
                originalCommands = baseSequence,
                minimalCommands = shrunk.minimal,
                sideEffects = failure.sideEffects,
            ).signedWith(signingKey)

            assertEquals(AndroidStateJourneyContract.CONTRACT_VERSION, artifact.contractVersion)
            assertEquals("android", artifact.surface)
            assertEquals("native_android_driver", artifact.clientExecutionKind)
            assertEquals("#893", artifact.platformIssue)
            assertEquals(1, artifact.minimalCommandCount)
            assertNull(artifact.verifyProvenance(signingKey))

            val encoded = json.encodeToString(artifact)
            assertFalse(encoded.contains("secret-prompt-token-xyz"))
            assertFalse(encoded.contains("secret-prompt-token-std"))
            assertFalse(encoded.contains("code=secret"))
        }
    }

    @Test
    fun replayJudgeEnforcesSection45ProvenanceSameBuildOnlyAndExitCodes() {
        val signingKey = AndroidJourneySigningKey("k1", "hmac-secret-material-1".toByteArray())
        val wrongKey = AndroidJourneySigningKey("k1", "hmac-secret-material-2".toByteArray())
        val runnerSha = "9".repeat(64)
        val sameRun = AndroidCurrentRunProvenance.createSigned(
            commitSha = "abc1234",
            buildId = "b1",
            serverBinSha256 = "1".repeat(64),
            runnerBinSha256 = runnerSha,
            signingKey = signingKey,
        )
        val crossBuildRun = AndroidCurrentRunProvenance.createSigned(
            commitSha = "def5678",
            buildId = "b2",
            serverBinSha256 = "2".repeat(64),
            runnerBinSha256 = runnerSha,
            signingKey = signingKey,
        )
        val recorded = AndroidCounterexampleArtifact.create(
            seed = 893L,
            provider = AndroidJourneyProvider("claude"),
            buildId = "b1",
            commitSha = "abc1234",
            serverBinSha256 = "1".repeat(64),
            controlledMutation = AndroidJourneyControlledMutation.C49_REVOKED_CREDENTIAL_ACCEPTED,
            failureCode = AndroidJourneyControlledMutation.C49_REVOKED_CREDENTIAL_ACCEPTED.violationCode,
            originalCommands = listOf(AndroidJourneyCommand.RevokeAndAttemptStaleCredential("mobile:standard", true)),
            minimalCommands = listOf(AndroidJourneyCommand.RevokeAndAttemptStaleCredential("mobile:standard", true)),
            sideEffects = AndroidJourneySideEffects(deniedSideEffects = 1),
        ).signedWith(signingKey)

        assertEquals(
            AndroidJourneyReplayVerdict.UNTRUSTED_LOCAL,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = sameRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = null,
            ),
        )
        assertEquals(6, AndroidJourneyReplayVerdict.UNTRUSTED_LOCAL.exitCode)

        assertEquals(
            AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = sameRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = wrongKey,
            ),
        )
        assertEquals(5, AndroidJourneyReplayVerdict.SIGNATURE_REJECTED.exitCode)

        val tampered = recorded.copy(buildId = "tampered-build")
        assertEquals(
            AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
            AndroidJourneyReplayJudge.judge(
                recorded = tampered,
                currentRun = sameRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = signingKey,
            ),
        )

        assertEquals(
            AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = sameRun.copy(buildId = "tampered-current-run"),
                replayFailure = null,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = signingKey,
            ),
        )

        assertEquals(
            AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = sameRun.copy(runMac = null),
                replayFailure = null,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = signingKey,
            ),
        )

        assertEquals(
            AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = AndroidCurrentRunProvenance.createSigned(
                    commitSha = "abc1234",
                    buildId = "b1",
                    serverBinSha256 = "1".repeat(64),
                    runnerBinSha256 = runnerSha,
                    signingKey = wrongKey,
                ),
                replayFailure = null,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = signingKey,
            ),
        )

        assertEquals(
            AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = AndroidCurrentRunProvenance.createSigned(
                    commitSha = "abc1234",
                    buildId = "b1",
                    serverBinSha256 = "1".repeat(64),
                    runnerBinSha256 = runnerSha,
                    signingKey = signingKey,
                    authority = "exploration_mcp",
                ),
                replayFailure = null,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = signingKey,
            ),
        )

        val legacyV1 = recorded.copy(contractVersion = 1)
        assertEquals(
            AndroidJourneyReplayVerdict.HARNESS_ERROR,
            AndroidJourneyReplayJudge.judge(
                recorded = legacyV1,
                currentRun = crossBuildRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION,
                signingKey = signingKey,
                repeatedPassConsistent = true,
            ),
        )
        assertEquals(2, AndroidJourneyReplayVerdict.HARNESS_ERROR.exitCode)

        val futureV3 = recorded.copy(contractVersion = 3).signedWith(signingKey)
        assertEquals(
            AndroidJourneyReplayVerdict.HARNESS_ERROR,
            AndroidJourneyReplayJudge.judge(
                recorded = futureV3,
                currentRun = crossBuildRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION,
                signingKey = signingKey,
                repeatedPassConsistent = true,
            ),
        )

        val wrongDriver = recorded.copy(clientExecutionKind = "mock_driver").signedWith(signingKey)
        assertEquals(
            AndroidJourneyReplayVerdict.HARNESS_ERROR,
            AndroidJourneyReplayJudge.judge(
                recorded = wrongDriver,
                currentRun = crossBuildRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION,
                signingKey = signingKey,
                repeatedPassConsistent = true,
            ),
        )

        val emptyMinimal = recorded.copy(minimalCommands = emptyList(), minimalCommandCount = 0).signedWith(signingKey)
        assertEquals(
            AndroidJourneyReplayVerdict.HARNESS_ERROR,
            AndroidJourneyReplayJudge.judge(
                recorded = emptyMinimal,
                currentRun = crossBuildRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION,
                signingKey = signingKey,
                repeatedPassConsistent = true,
            ),
        )

        val mismatchedCount = recorded.copy(minimalCommandCount = 99).signedWith(signingKey)
        assertEquals(
            AndroidJourneyReplayVerdict.HARNESS_ERROR,
            AndroidJourneyReplayJudge.judge(
                recorded = mismatchedCount,
                currentRun = crossBuildRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION,
                signingKey = signingKey,
                repeatedPassConsistent = true,
            ),
        )

        assertEquals(
            AndroidJourneyReplayVerdict.HARNESS_ERROR,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = crossBuildRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = signingKey,
            ),
        )

        val hexArtifact = recorded.copy(serverBinSha256 = "a".repeat(64)).signedWith(signingKey)
        val upperHexRun = AndroidCurrentRunProvenance.createSigned(
            commitSha = "changed-commit",
            buildId = "changed-build",
            serverBinSha256 = "A".repeat(64),
            runnerBinSha256 = "8".repeat(64),
            signingKey = signingKey,
        )
        assertEquals(
            AndroidJourneyReplayVerdict.FLAKY_PASS,
            AndroidJourneyReplayJudge.judge(
                recorded = hexArtifact,
                currentRun = upperHexRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION,
                signingKey = signingKey,
                repeatedPassConsistent = true,
            ),
        )

        val sameFailure = AndroidJourneyFailure(
            stepIndex = 0,
            failureCode = recorded.failureCode,
            detail = "reproduced",
            sideEffects = AndroidJourneySideEffects(deniedSideEffects = 1),
        )
        assertEquals(
            AndroidJourneyReplayVerdict.REPRODUCED,
            AndroidJourneyReplayJudge.judge(
                recorded = hexArtifact,
                currentRun = upperHexRun,
                replayFailure = sameFailure,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = signingKey,
            ),
        )
        assertEquals(1, AndroidJourneyReplayVerdict.REPRODUCED.exitCode)

        val diffFailure = sameFailure.copy(failureCode = "OTHER_FAILURE")
        assertEquals(
            AndroidJourneyReplayVerdict.DIFFERENT_FAILURE,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = sameRun,
                replayFailure = diffFailure,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = signingKey,
            ),
        )
        assertEquals(3, AndroidJourneyReplayVerdict.DIFFERENT_FAILURE.exitCode)

        assertEquals(
            AndroidJourneyReplayVerdict.FLAKY_PASS,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = sameRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION,
                signingKey = signingKey,
                repeatedPassConsistent = true,
            ),
        )
        assertEquals(4, AndroidJourneyReplayVerdict.FLAKY_PASS.exitCode)

        assertEquals(
            AndroidJourneyReplayVerdict.FLAKY_PASS,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = crossBuildRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION,
                signingKey = signingKey,
            ),
        )

        assertEquals(
            AndroidJourneyReplayVerdict.FIXED_PASS,
            AndroidJourneyReplayJudge.judge(
                recorded = recorded,
                currentRun = crossBuildRun,
                replayFailure = null,
                mode = AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION,
                signingKey = signingKey,
                repeatedPassConsistent = true,
            ),
        )
        assertEquals(0, AndroidJourneyReplayVerdict.FIXED_PASS.exitCode)

        val orderA = recorded.copy(
            sideEffects = AndroidJourneySideEffects(
                providerInvocations = linkedMapOf("codex" to 2, "agy" to 1, "claude" to 3),
                deniedSideEffects = 1,
            ),
        ).signedWith(signingKey)
        val orderB = recorded.copy(
            sideEffects = AndroidJourneySideEffects(
                providerInvocations = linkedMapOf("claude" to 3, "agy" to 1, "codex" to 2),
                deniedSideEffects = 1,
            ),
        ).signedWith(signingKey)
        assertEquals(orderA.provenanceMac, orderB.provenanceMac)

        val sameSecretDifferentKeyId = AndroidJourneySigningKey("k2", "hmac-secret-material-1".toByteArray())
        val spoofedKeyId = orderA.copy(keyId = "k2")
        assertEquals(
            AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
            spoofedKeyId.verifyProvenance(sameSecretDifferentKeyId),
        )
    }
}
