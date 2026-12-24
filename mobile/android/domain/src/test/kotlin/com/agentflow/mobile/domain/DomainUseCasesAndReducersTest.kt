package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BotChatComposerReducer
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.ConnectionReducer
import com.agentflow.mobile.domain.mvi.ConnectionUiEffect
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.GlobalHaltReducer
import com.agentflow.mobile.domain.mvi.GlobalHaltUiIntent
import com.agentflow.mobile.domain.mvi.GlobalHaltUiState
import com.agentflow.mobile.domain.mvi.InboxReducer
import com.agentflow.mobile.domain.mvi.InboxUiEffect
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.repository.BiometricChallenge
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.EstopRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import com.agentflow.mobile.domain.usecase.OrderApprovalsNarrowFirstUseCase
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import com.agentflow.mobile.domain.usecase.ToggleGlobalHaltUseCase
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DomainUseCasesAndReducersTest {

    private fun sampleApproval(
        id: String,
        actionClass: ActionClass,
        reversible: Boolean = true,
        expiresAt: Long = 1_000L,
    ): BotApprovalItem = BotApprovalItem(
        approvalId = id,
        botId = "bot-1",
        botDisplayName = "Finance Recon",
        runId = "run-1",
        actionId = "act-$id",
        descriptor = ActionDescriptor(
            toolName = "pay.invoice",
            actionClass = actionClass,
            target = "Vendor A",
            payloadSha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            policyEpoch = 7,
            reversible = reversible,
            tainted = false,
        ),
        botProseNote = "청구서 결제 요청입니다.",
        createdAtEpochMs = 100L,
        expiresAtEpochMs = expiresAt,
        cardId = "card-$id",
    )

    @Test
    fun ordersApprovalsNarrowFirstPuttingHighRiskAndIrreversibleFirst() {
        val orderer = OrderApprovalsNarrowFirstUseCase()
        val low = sampleApproval("a-send", ActionClass.SEND, reversible = true, expiresAt = 2_000L)
        val high = sampleApproval("a-fin", ActionClass.FINANCIAL, reversible = false, expiresAt = 5_000L)
        val irrev = sampleApproval("a-write", ActionClass.WRITE_EXTERNAL, reversible = false, expiresAt = 3_000L)

        val ordered = orderer(listOf(low, irrev, high))
        assertEquals(listOf("a-fin", "a-write", "a-send"), ordered.map { it.approvalId })
    }

    @Test
    fun resolveApprovalRefusesAlwaysPromotionAndMissingBiometricForFinancialActions() = runTest {
        var capturedDecision: ApprovalDecision? = null
        val fakeRepo = object : ApprovalRepository {
            override suspend fun resolveApproval(decision: ApprovalDecision): Result<ApprovalOutcome> {
                capturedDecision = decision
                return Result.success(
                    ApprovalOutcome(
                        approvalId = decision.approvalId,
                        accepted = true,
                        exitCode = AfExitCode.OK,
                        awaitingSnapshot = true,
                        detail = "접수됨 / 다음 스냅샷 대기",
                    ),
                )
            }
        }
        val useCase = ResolveApprovalUseCase(fakeRepo)
        val financialItem = sampleApproval("a-1", ActionClass.FINANCIAL, reversible = false)

        val promoted = useCase(
            financialItem,
            ApprovalDecision("a-1", ApprovalScopeChoice.ALWAYS),
        ).getOrThrow()
        assertFalse(promoted.accepted)
        assertEquals(AfExitCode.REFUSED, promoted.exitCode)
        assertNull(capturedDecision)

        val ok = useCase(
            financialItem,
            ApprovalDecision("a-1", ApprovalScopeChoice.ONCE),
        ).getOrThrow()
        assertTrue(ok.accepted)
        assertTrue(ok.awaitingSnapshot)
        assertEquals(true, capturedDecision?.needsBiometricChallenge)
        assertEquals("pay.invoice → Vendor A 승인", capturedDecision?.biometricPrompt)

        val send = sampleApproval("a-send", ActionClass.SEND, reversible = true)
        useCase(send, ApprovalDecision("a-send", ApprovalScopeChoice.ONCE)).getOrThrow()
        assertEquals(false, capturedDecision?.needsBiometricChallenge)

        useCase(financialItem, ApprovalDecision("a-1", ApprovalScopeChoice.REJECT, rejectionReason = "금액 다름")).getOrThrow()
        assertEquals(false, capturedDecision?.needsBiometricChallenge)
        assertEquals("금액 다름", capturedDecision?.rejectionReason)
        assertEquals("card-a-1", capturedDecision?.cardId)
        assertEquals(financialItem.descriptor.payloadSha256, capturedDecision?.payloadSha256)
        assertEquals(7, capturedDecision?.policyEpoch)
    }

    @Test
    fun inboxDecisionRequiresOneCurrentUnchangedItem() {
        val item = sampleApproval("same-id", ActionClass.SEND)
        val other = item.copy(approvalId = "other")
        val changed = item.copy(descriptor = item.descriptor.copy(payloadSha256 = "b".repeat(64)))
        val current = InboxUiState(approvals = listOf(item, other))
        for (scope in listOf(ApprovalScopeChoice.ONCE, ApprovalScopeChoice.REJECT)) {
            val request = InboxUiIntent.RequestDecision(item, scope)
            for (stale in listOf(
                current.copy(approvals = listOf(other)),
                current.copy(approvals = listOf(changed, other)),
                current.copy(approvals = listOf(item, changed)),
                current.copy(approvals = listOf(item.copy(cardId = "replacement"))),
                current.copy(approvals = listOf(item.copy(descriptor = item.descriptor.copy(policyEpoch = 8)))),
                current.copy(isLoading = true),
                current.copy(readState = com.agentflow.mobile.core.model.ApprovalScreenReadState.AuthExpired),
            )) {
                val blocked = InboxReducer.reduce(stale, request)
                assertEquals(stale, blocked.state)
                assertTrue(blocked.effects.single() is InboxUiEffect.ShowMessage)
            }
            val refreshed = current.copy(approvals = listOf(other, item.copy()))
            val allowed = InboxReducer.reduce(refreshed, request)
            assertTrue(allowed.effects.single() is InboxUiEffect.ExecuteDecision)
        }
    }

    @Test
    fun inboxReducerExecutesDecisionsWithPendingLockAndNeverOptimisticallyDeletes() {
        val destructive = sampleApproval("a-del", ActionClass.DESTRUCTIVE, reversible = false)
        val standardSend = sampleApproval("a-send", ActionClass.SEND, reversible = true)
        val initial = InboxUiState(approvals = listOf(destructive, standardSend))

        val step1 = InboxReducer.reduce(
            initial,
            InboxUiIntent.RequestDecision(destructive, ApprovalScopeChoice.ONCE),
        )
        assertEquals(1, step1.effects.size)
        assertTrue(step1.effects[0] is InboxUiEffect.ExecuteDecision)
        assertTrue("a-del" in step1.state.pendingApprovalIds)

        val sendStep = InboxReducer.reduce(
            initial,
            InboxUiIntent.RequestDecision(standardSend, ApprovalScopeChoice.ONCE),
        )
        assertEquals(1, sendStep.effects.size)
        assertTrue(sendStep.effects[0] is InboxUiEffect.ExecuteDecision)

        val rejectStep = InboxReducer.reduce(
            initial,
            InboxUiIntent.RequestDecision(standardSend, ApprovalScopeChoice.REJECT),
        )
        assertEquals(1, rejectStep.effects.size)
        assertTrue(rejectStep.effects[0] is InboxUiEffect.ExecuteDecision)

        val completed = InboxReducer.reduce(
            step1.state,
            InboxUiIntent.DecisionCompleted(
                ApprovalOutcome(
                    approvalId = "a-del",
                    accepted = true,
                    exitCode = AfExitCode.OK,
                    awaitingSnapshot = true,
                    detail = "접수됨 · 다음 스냅샷 대기",
                ),
            ),
        )
        assertEquals(2, completed.state.approvals.size)
        assertTrue("a-del" in completed.state.awaitingSnapshotIds)

        val duplicateWhileInFlight = InboxReducer.reduce(
            step1.state,
            InboxUiIntent.RequestDecision(destructive, ApprovalScopeChoice.REJECT),
        )
        assertTrue(duplicateWhileInFlight.effects.isEmpty())

        val replayWhileAwaiting = InboxReducer.reduce(
            completed.state,
            InboxUiIntent.RequestDecision(destructive, ApprovalScopeChoice.ONCE),
        )
        assertTrue(replayWhileAwaiting.effects.isEmpty())

        val terminalConflict = InboxReducer.reduce(
            step1.state,
            InboxUiIntent.DecisionCompleted(
                ApprovalOutcome(
                    approvalId = "a-del",
                    accepted = false,
                    exitCode = AfExitCode.REFUSED,
                    awaitingSnapshot = false,
                    detail = "거부 (승인 티켓 전달 HTTP 409 · approval_not_pending)",
                ),
            ),
        )
        assertTrue("a-del" in terminalConflict.state.terminalApprovalIds)
        val replayAfterTerminal = InboxReducer.reduce(
            terminalConflict.state,
            InboxUiIntent.RequestDecision(destructive, ApprovalScopeChoice.ONCE),
        )
        assertTrue(replayAfterTerminal.effects.isEmpty())

        val readErrorState = InboxReducer.reduce(
            initial,
            InboxUiIntent.FeedReadStateChanged(
                com.agentflow.mobile.core.model.ApprovalScreenReadState.Error(
                    kind = com.agentflow.mobile.core.model.ApprovalReadFailureKind.FORBIDDEN,
                    message = "승인 요청을 볼 권한이 없습니다.",
                    httpStatus = 403,
                ),
            ),
        ).state
        val afterEmptyLoaded = InboxReducer.reduce(readErrorState, InboxUiIntent.Loaded(emptyList())).state
        assertTrue(afterEmptyLoaded.readState is com.agentflow.mobile.core.model.ApprovalScreenReadState.Error)
        assertEquals("승인 요청을 볼 권한이 없습니다.", afterEmptyLoaded.errorMessage)
    }

    @Test
    fun deepLinkProducesPendingConfirmationWithoutAutoConnectingOrOverwriting() {
        val activeProfile = HostProfile(
            id = "pair-desk-tail9f-ts-net",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            environmentId = "env-desk-1",
            isActive = true,
        )
        val initial = ConnectionUiState(
            profiles = listOf(activeProfile),
            activeProfile = activeProfile,
        )

        val attackerUri = "agentflow://pair?host=https%3A%2F%2Fother.tail9f.ts.net&code=afp_test123&env=env-other"
        val staged = ConnectionReducer.reduce(
            initial,
            ConnectionUiIntent.IncomingPairingDeepLink(attackerUri),
        )
        assertTrue(staged.effects.none { it is ConnectionUiEffect.ExecutePairing })
        assertFalse(staged.state.isBusy)
        assertEquals(activeProfile, staged.state.activeProfile)
        val pending = staged.state.pendingPairingConfirmation
        assertNotNull(pending)
        assertEquals("https://other.tail9f.ts.net", pending?.payload?.primaryBaseUrl)
        assertEquals(TailscaleTransportKind.TAILSCALE_MAGIC_DNS, pending?.payload?.transportKind)
        assertTrue(pending?.willSwitchActiveHost == true)
        assertFalse(pending?.willOverwriteExistingProfile == true)

        val dismissed = ConnectionReducer.reduce(
            staged.state,
            ConnectionUiIntent.DismissPendingPairing,
        )
        assertNull(dismissed.state.pendingPairingConfirmation)
        assertTrue(dismissed.effects.isEmpty())

        val overwriteUri = "afdesk-pair://v1?url=https%3A%2F%2Fdesk.tail9f.ts.net&code=afp_replace&env=env-desk-1"
        val overwriteStaged = ConnectionReducer.reduce(
            initial,
            ConnectionUiIntent.IncomingPairingDeepLink(overwriteUri),
        )
        assertTrue(overwriteStaged.effects.none { it is ConnectionUiEffect.ExecutePairing })
        assertTrue(overwriteStaged.state.pendingPairingConfirmation?.willOverwriteExistingProfile == true)

        val confirmed = ConnectionReducer.reduce(
            overwriteStaged.state,
            ConnectionUiIntent.ConfirmPendingPairing,
        )
        assertNull(confirmed.state.pendingPairingConfirmation)
        assertTrue(confirmed.state.isBusy)
        assertEquals(1, confirmed.effects.size)
        val exec = confirmed.effects[0] as ConnectionUiEffect.ExecutePairing
        assertEquals("https://desk.tail9f.ts.net", exec.payload.primaryBaseUrl)
        assertEquals("afp_replace", exec.payload.pairingCodeOrToken)
    }

    @Test
    fun globalHaltReleaseNeedsStepOneThenChallengeThenSignature() = runTest {
        var releasedWith: Triple<String, String, String>? = null
        var signedPayload: String? = null
        var signerResult: Result<String> = Result.success("c2ln")
        val fakeEstop = object : EstopRepository {
            override suspend fun engage(reason: String): Result<EstopState> = Result.success(EstopState(active = true))
            override suspend fun requestReleaseChallenge(): Result<BiometricChallenge> =
                Result.success(BiometricChallenge("tbc_abc12345", "agentflow-bio-v1\ntbc_abc12345\nestop-release:4\n-"))
            override suspend fun release(challengeId: String, signature: String, reason: String): Result<EstopState> {
                releasedWith = Triple(challengeId, signature, reason)
                return Result.success(EstopState(active = false))
            }
        }
        val signer = object : BiometricSigner {
            override suspend fun sign(request: BiometricSignRequest): Result<String> {
                signedPayload = request.payload
                return signerResult
            }
        }
        val toggle = ToggleGlobalHaltUseCase(fakeEstop, signer)

        assertTrue(toggle.engage("emergency").getOrThrow().active)

        assertTrue(toggle.release(releaseStepOneConfirmed = false, prompt = "p", reason = "r").isFailure)
        assertNull(signedPayload)

        signerResult = Result.failure(IllegalStateException("지문 인증을 마치지 못했습니다"))
        val cancelled = toggle.release(releaseStepOneConfirmed = true, prompt = "p", reason = "r")
        assertTrue(cancelled.isFailure)
        assertTrue(cancelled.exceptionOrNull()!!.message!!.contains("전체 봇 멈춤을 유지"))
        assertNull(releasedWith)

        signerResult = Result.success("c2ln")
        val released = toggle.release(releaseStepOneConfirmed = true, prompt = "p", reason = "")
        assertFalse(released.getOrThrow().active)
        assertEquals("agentflow-bio-v1\ntbc_abc12345\nestop-release:4\n-", signedPayload)
        assertEquals(Triple("tbc_abc12345", "c2ln", "mobile_estop_release"), releasedWith)

        val s0 = GlobalHaltUiState(estop = EstopState(active = true))
        val s1 = GlobalHaltReducer.reduce(s0, GlobalHaltUiIntent.ConfirmReleaseStepOne).state
        assertTrue(s1.releaseStepOneConfirmed)
        val s2 = GlobalHaltReducer.reduce(s1, GlobalHaltUiIntent.SyncState(EstopState(active = false))).state
        assertFalse(s2.estop.active)
        assertFalse(s2.releaseStepOneConfirmed)
    }

    @Test
    fun connectionReducerTracksReachabilityPerHostAndFlagsErrorNotifications() {
        val invalid = ConnectionReducer.reduce(
            ConnectionUiState(),
            ConnectionUiIntent.IncomingPairingDeepLink("not-a-uri"),
        )
        val notify = invalid.effects.single() as ConnectionUiEffect.Notify
        assertTrue(notify.isError)

        val failedOp = ConnectionReducer.reduce(
            ConnectionUiState(),
            ConnectionUiIntent.OperationFailed("잘못된 URL 형식입니다"),
        )
        assertTrue((failedOp.effects.single() as ConnectionUiEffect.Notify).isError)

        val okOp = ConnectionReducer.reduce(
            ConnectionUiState(),
            ConnectionUiIntent.OperationSucceeded("연결 저장됨"),
        )
        assertFalse((okOp.effects.single() as ConnectionUiEffect.Notify).isError)

        val probed = ConnectionReducer.reduce(
            ConnectionUiState(),
            ConnectionUiIntent.ProbeCompleted(
                result = HostProbeResult(reachable = true, serverVersion = "0.7.10", latencyMs = 12L),
                hostUrl = "http://127.0.0.1:4317",
            ),
        ).state
        assertTrue(probed.isHostReachable("http://127.0.0.1:4317"))
        assertFalse(probed.isHostReachable("https://other.tail9f.ts.net"))
        assertEquals("0.7.10", probed.probedServerVersion("http://127.0.0.1:4317"))
        assertNull(probed.probedServerVersion("https://other.tail9f.ts.net"))
    }

    @Test
    fun botLiveReducerManagesMultiTurnChatHistoryAndComposerStateIndependently() {
        val m1 = BotChatMessage("m1", "conv_1", seq = 1, role = BotChatRole.USER, content = "안녕")
        val m2 = BotChatMessage("m2", "conv_1", seq = 2, role = BotChatRole.ASSISTANT, content = "안녕하세요")
        val m3 = BotChatMessage("m3", "conv_1", seq = 3, role = BotChatRole.USER, content = "상태 알려줘")

        val loaded = BotLiveReducer.reduce(
            BotLiveUiState(isLoadingHistory = true),
            BotLiveUiIntent.HistoryLoaded("conv_1", listOf(m2, m1)),
        ).state
        assertFalse(loaded.isLoadingHistory)
        assertEquals(listOf("m1", "m2"), loaded.chatMessages.map { it.messageId })

        val edited = BotChatComposerReducer.edit(BotChatComposerState(), "상태 알려줘")
        assertEquals("상태 알려줘", edited.input)

        val sending = BotChatComposerReducer.sending(edited)
        assertTrue(sending.isSending)

        val failed = BotChatComposerReducer.failed(sending, "네트워크 오류")
        assertFalse(failed.isSending)
        assertEquals("상태 알려줘", failed.input)
        assertEquals("네트워크 오류", failed.errorMessage)

        val appended = BotLiveReducer.reduce(
            loaded,
            BotLiveUiIntent.ChatMessagesAppended("conv_1", listOf(m3)),
        ).state
        val clearedComposer = BotChatComposerReducer.sent(sending)
        assertFalse(clearedComposer.isSending)
        assertEquals("", clearedComposer.input)
        assertNull(clearedComposer.errorMessage)
        assertEquals(listOf("m1", "m2", "m3"), appended.chatMessages.map { it.messageId })
    }

    @Test
    fun connectManualIncludesPortInProfileIdSoDifferentPortsDoNotCollide() = runTest {
        val saved = LinkedHashMap<String, HostProfile>()
        val fakeRepo = object : HostConnectionRepository {
            override val profiles = MutableStateFlow<List<HostProfile>>(emptyList())
            override val activeProfile = MutableStateFlow<HostProfile?>(null)
            override val vpnState = MutableStateFlow(com.agentflow.mobile.core.model.VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
                saved[profile.id] = profile
                profiles.value = saved.values.toList()
                activeProfile.value = profile
            }
            override suspend fun switchActiveHost(profileId: String): HostProfile? = saved[profileId]
            override suspend fun removeProfile(profileId: String) { saved.remove(profileId) }
            override suspend fun pairFromPayload(payload: com.agentflow.mobile.core.model.PairingPayload, deviceLabel: String) =
                Result.failure<HostProfile>(UnsupportedOperationException())
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
            override suspend fun activeBearerToken(): String? = null
            override suspend fun signOutActiveDevice() = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String) = com.agentflow.mobile.core.model.HostPreview()
        }

        val useCase = ConnectRemoteHostUseCase(fakeRepo)
        val first = useCase.connectManual("Desk A", "127.0.0.1:4317", "tok_1").getOrThrow()
        val second = useCase.connectManual("Desk B", "127.0.0.1:4318", "tok_2").getOrThrow()
        val ipv6 = useCase.connectManual("Desk IPv6", "[::1]:4317", "tok_3").getOrThrow()

        assertEquals("host-127-0-0-1-4317", first.id)
        assertEquals("host-127-0-0-1-4318", second.id)
        assertEquals("host---1-4317", ipv6.id)
        assertEquals(3, saved.size)
    }

    @Test
    fun botLiveReducerPreservesHigherContentRevisionAndReplacesByRevisionOrderWithoutLengthHeuristic() {
        val rev5 = BotChatMessage(
            messageId = "m1",
            conversationId = "conv_1",
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "최신 확정 응답입니다.",
            contentRevision = 5L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        val staleRev3 = rev5.copy(
            content = "지연된 구버전 응답입니다. 길이가 더 길어도 무시되어야 합니다.",
            contentRevision = 3L,
            phase = BotMessagePhase.PASS2,
            isFinal = false,
        )
        val unversionedStale = rev5.copy(
            content = "리비전 없는 구 GET 응답",
            contentRevision = null,
            phase = BotMessagePhase.UNKNOWN,
            isFinal = null,
        )
        val newerRev6 = rev5.copy(
            content = "짧음",
            contentRevision = 6L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        val finalizedTie = BotChatMessage(
            messageId = "m2",
            conversationId = "conv_1",
            seq = 3,
            role = BotChatRole.ASSISTANT,
            content = "종결된 동일 리비전 응답입니다.",
            contentRevision = 0L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        val nonFinalTie = finalizedTie.copy(
            content = "생각 중…",
            contentRevision = 0L,
            phase = BotMessagePhase.PENDING,
            isFinal = false,
        )

        var state = BotLiveReducer.reduce(
            BotLiveUiState(),
            BotLiveUiIntent.HistoryLoaded("conv_1", listOf(rev5, finalizedTie)),
        ).state
        state = BotLiveReducer.reduce(
            state,
            BotLiveUiIntent.HistoryLoaded("conv_1", listOf(staleRev3, nonFinalTie)),
        ).state
        assertEquals(5L, state.chatMessages.first { it.messageId == "m1" }.contentRevision)
        assertEquals("최신 확정 응답입니다.", state.chatMessages.first { it.messageId == "m1" }.content)
        assertEquals("종결된 동일 리비전 응답입니다.", state.chatMessages.first { it.messageId == "m2" }.content)

        state = BotLiveReducer.reduce(
            state,
            BotLiveUiIntent.HistoryLoaded("conv_1", listOf(unversionedStale)),
        ).state
        assertEquals(5L, state.chatMessages.first { it.messageId == "m1" }.contentRevision)

        state = BotLiveReducer.reduce(
            state,
            BotLiveUiIntent.HistoryLoaded("conv_1", listOf(newerRev6)),
        ).state
        assertEquals(6L, state.chatMessages.first { it.messageId == "m1" }.contentRevision)
        assertEquals("짧음", state.chatMessages.first { it.messageId == "m1" }.content)
    }

    @Test
    fun roomThreadReducerPreservesHigherContentRevisionOnRealtimeAndReload() {
        val rev5 = com.agentflow.mobile.core.model.RoomMessage(
            messageId = "rm-1",
            roomId = "room-1",
            senderRole = "assistant",
            senderBotId = "bot-a",
            content = "최신 룸 답변",
            turnSeq = 2,
            contentRevision = 5L,
        )
        val initialRoom = com.agentflow.mobile.core.model.RoomSummary(
            roomId = "room-1",
            name = "점검방",
            mode = "coordinator",
            state = "ACTIVE",
            chainStatus = "running",
            memberCount = 2,
            turnSeq = 2,
            maxHops = 4,
            messages = listOf(rev5),
        )
        var state = RoomThreadReducer.loaded(RoomThreadReducer.opening("room-1"), initialRoom)
        val staleRev3 = rev5.copy(content = "지연 도착한 구 리비전 룸 답변", contentRevision = 3L)
        state = RoomThreadReducer.applyRealtime(
            state,
            com.agentflow.mobile.core.model.DeskRealtimeEvent.RoomMessageReceived(
                roomId = "room-1",
                chainId = null,
                state = "ACTIVE",
                turnSeq = 2,
                message = staleRev3,
                timestampEpochMs = 1_000L,
            ),
        )
        assertEquals(5L, state.room?.messages?.single()?.contentRevision)
        assertEquals("최신 룸 답변", state.room?.messages?.single()?.content)

        val staleSnapshot = initialRoom.copy(messages = listOf(rev5.copy(content = "짧음", contentRevision = 0L)))
        state = RoomThreadReducer.loaded(state, staleSnapshot)
        assertEquals(5L, state.room?.messages?.single()?.contentRevision)
        assertEquals("최신 룸 답변", state.room?.messages?.single()?.content)
    }

    @Test
    fun botLiveReducerRejectsMismatchedConversationAndNeverReinfersFromRows() {
        val conv1Msg = BotChatMessage(
            messageId = "m1",
            conversationId = "conv_1",
            seq = 1,
            role = BotChatRole.ASSISTANT,
            content = "이전 대화 응답",
            contentRevision = 5L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        val conv2Msg = BotChatMessage(
            messageId = "m2",
            conversationId = "conv_2",
            seq = 1,
            role = BotChatRole.ASSISTANT,
            content = "새 대화 응답",
            contentRevision = 1L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        var state = BotLiveReducer.reduce(
            BotLiveUiState(),
            BotLiveUiIntent.HistoryLoaded("conv_1", listOf(conv1Msg)),
        ).state
        assertEquals("conv_1", state.conversationId)
        assertEquals(listOf("m1"), state.chatMessages.map { it.messageId })

        val lateOtherConv = BotLiveReducer.reduce(
            state,
            BotLiveUiIntent.HistoryLoaded("conv_2", listOf(conv2Msg)),
        ).state
        assertEquals("conv_1", lateOtherConv.conversationId)
        assertEquals(listOf("m1"), lateOtherConv.chatMessages.map { it.messageId })

        state = BotLiveReducer.reduce(
            state,
            BotLiveUiIntent.HistoryLoaded("conv_2", listOf(conv2Msg), replaceConversation = true),
        ).state
        assertEquals("conv_2", state.conversationId)
        assertEquals(listOf("m2"), state.chatMessages.map { it.messageId })

        state = BotLiveReducer.reduce(
            state,
            BotLiveUiIntent.HistoryLoaded(null, emptyList(), replaceConversation = true),
        ).state
        assertNull(state.conversationId)
        assertTrue(state.chatMessages.isEmpty())

        val oldConvMsg = BotChatMessage(
            messageId = "m-old",
            conversationId = "conv_old",
            seq = 10,
            role = BotChatRole.ASSISTANT,
            content = "이전 대화의 높은 시퀀스 메시지",
            createdAtEpochMs = 2_000L,
            contentRevision = 2L,
            phase = BotMessagePhase.DONE,
        )
        val newConvMsg = BotChatMessage(
            messageId = "m-new",
            conversationId = "conv_new",
            seq = 1,
            role = BotChatRole.ASSISTANT,
            content = "새 대화의 최신 메시지",
            createdAtEpochMs = 5_000L,
            contentRevision = 1L,
            phase = BotMessagePhase.DONE,
        )
        val multiConvPreserved = BotLiveReducer.reduce(
            BotLiveUiState(
                conversationId = "conv_old",
                chatMessages = kotlinx.collections.immutable.persistentListOf(oldConvMsg),
            ),
            BotLiveUiIntent.HistoryLoaded(null, listOf(oldConvMsg, newConvMsg)),
        ).state
        assertEquals("conv_old", multiConvPreserved.conversationId)
        assertEquals(listOf("m-old"), multiConvPreserved.chatMessages.map { it.messageId })

        val noConvReinference = BotLiveReducer.reduce(
            BotLiveUiState(isLoadingHistory = true),
            BotLiveUiIntent.HistoryLoaded(null, listOf(newConvMsg)),
        ).state
        assertNull(noConvReinference.conversationId)
        assertTrue(noConvReinference.chatMessages.isEmpty())
        assertFalse(noConvReinference.isLoadingHistory)
    }
}
