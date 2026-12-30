package com.agentflow.mobile

import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConfirmHomeProjectRequestInput
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HomeProjectCandidate
import com.agentflow.mobile.core.model.HomeProjectRequestInput
import com.agentflow.mobile.core.model.HomeProjectRequestResult
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.ParsedHomeProjectDirective
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.parseHomeProjectDirective
import com.agentflow.mobile.domain.mvi.HomeChatRole
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HomeInstructionReceipt
import com.agentflow.mobile.domain.repository.QuickInstructionRepository
import com.agentflow.mobile.ui.actionScope
import com.agentflow.mobile.ui.components.ChatFollowState
import com.agentflow.mobile.viewmodel.BriefingViewModel
import kotlinx.collections.immutable.toImmutableList
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.toSessionKey
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.HomeReducer
import com.agentflow.mobile.domain.mvi.HomeUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import com.agentflow.mobile.domain.usecase.LoadHomeDashboardUseCase
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.domain.usecase.OrderApprovalsNarrowFirstUseCase
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import com.agentflow.mobile.ui.screens.QrScanDebouncer
import com.agentflow.mobile.ui.screens.approvalReadState
import com.agentflow.mobile.ui.screens.resolveApprovalDetailReadState
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.HomeViewModel
import com.agentflow.mobile.viewmodel.InboxViewModel
import java.io.IOException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class AppViewModelsTest {

    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun sampleHost(pairedAtEpochMs: Long = 1_000L) = HostProfile(
        id = "pair-desk-tail9f-ts-net",
        displayName = "desk.tail9f.ts.net",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = pairedAtEpochMs,
    )

    private fun emptySnapshot() = DeskSnapshot(
        serverVersion = "0.7.10",
        generatedAt = "2026-11-27T00:00:00Z",
        estop = EstopState(active = false),
        bots = emptyList(),
        approvals = emptyList(),
        rooms = emptyList(),
        boardCards = emptyList(),
        notifications = emptyList(),
        evidence = emptyList(),
        orchestratorSessionId = null,
    )

    private class FakeHostConnectionRepo(initial: HostProfile? = null) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOfNotNull(initial))
        override val activeProfile = MutableStateFlow(initial)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
            activeProfile.value = profile
            profiles.value = listOf(profile)
        }
        override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
        override suspend fun removeProfile(profileId: String) {
            activeProfile.value = null
            profiles.value = emptyList()
        }
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
            Result.failure<HostProfile>(UnsupportedOperationException())
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String? = "tok"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    @Test
    fun onlyAuthoritativeApprovalFeedReportsAuthoritativeReadState() {
        val loading = HomeUiState(activeHost = sampleHost())
        assertEquals(ApprovalScreenReadState.Loading, loading.approvalReadState())
        val loaded = loading.copy(snapshot = emptySnapshot())
        assertEquals(ApprovalScreenReadState.Authoritative, loaded.approvalReadState())
        assertEquals(ApprovalScreenReadState.AuthExpired, loaded.copy(authExpired = true).approvalReadState())
        assertEquals(ApprovalScreenReadState.Disconnected, loaded.copy(activeHost = null).approvalReadState())
        val forbidden = loaded.copy(
            snapshot = emptySnapshot().copy(
                approvalFeedState = ApprovalFeedState.Error(
                    kind = ApprovalReadFailureKind.FORBIDDEN,
                    message = "권한 없음",
                    httpStatus = 403,
                ),
            ),
        ).approvalReadState() as ApprovalScreenReadState.Error
        assertEquals(ApprovalReadFailureKind.FORBIDDEN, forbidden.kind)
        assertEquals(403, forbidden.httpStatus)
        val offline = loaded.copy(errorMessage = "연결 실패").approvalReadState() as ApprovalScreenReadState.Error
        assertEquals(ApprovalReadFailureKind.OFFLINE, offline.kind)
        assertEquals("연결 실패", offline.message)
    }

    @Test
    fun connectionLostIsNeverAuthoritativeEvenWithoutErrorOrLoading() {
        val loaded = HomeUiState(activeHost = sampleHost(), snapshot = emptySnapshot())
        val syntheticWithSnapshot = loaded.copy(
            errorMessage = null,
            isLoading = false,
            connectionLost = true,
        )
        val syntheticWithoutSnapshot = HomeUiState(
            activeHost = sampleHost(),
            snapshot = null,
            errorMessage = null,
            isLoading = false,
            connectionLost = true,
        )
        val syntheticWithFeedError = loaded.copy(
            snapshot = emptySnapshot().copy(
                approvalFeedState = ApprovalFeedState.Error(
                    kind = ApprovalReadFailureKind.SERVER_ERROR,
                    message = "서버 오류",
                    httpStatus = 500,
                ),
            ),
            errorMessage = null,
            isLoading = false,
            connectionLost = true,
        )
        val forbidden = ApprovalScreenReadState.Error(
            kind = ApprovalReadFailureKind.FORBIDDEN,
            message = "권한 없음",
            httpStatus = 403,
        )

        for (state in listOf(syntheticWithSnapshot, syntheticWithoutSnapshot, syntheticWithFeedError)) {
            val boardReadState = state.approvalReadState() as ApprovalScreenReadState.Error
            assertEquals(ApprovalReadFailureKind.OFFLINE, boardReadState.kind)
            assertNotEquals(ApprovalScreenReadState.Authoritative, boardReadState)

            val fromAuthoritative = resolveApprovalDetailReadState(
                ApprovalScreenReadState.Authoritative,
                state,
            ) as ApprovalScreenReadState.Error
            assertEquals(ApprovalReadFailureKind.OFFLINE, fromAuthoritative.kind)
            assertNotEquals(ApprovalScreenReadState.Authoritative, fromAuthoritative)

            val fromLoading = resolveApprovalDetailReadState(
                ApprovalScreenReadState.Loading,
                state,
            ) as ApprovalScreenReadState.Error
            assertEquals(ApprovalReadFailureKind.OFFLINE, fromLoading.kind)
            assertEquals(forbidden, resolveApprovalDetailReadState(forbidden, state))
        }

        val retryingSynthetic = syntheticWithSnapshot.copy(isLoading = true)
        assertEquals(ApprovalScreenReadState.Loading, retryingSynthetic.approvalReadState())
        assertEquals(
            ApprovalScreenReadState.Loading,
            resolveApprovalDetailReadState(ApprovalScreenReadState.Authoritative, retryingSynthetic),
        )
        assertEquals(
            ApprovalScreenReadState.Loading,
            resolveApprovalDetailReadState(forbidden, retryingSynthetic),
        )
    }

    @Test
    fun homeReducerRetryTransitionsBoardAndApprovalDetailToLoadingUntilResponse() {
        val loaded = HomeUiState(activeHost = sampleHost(), snapshot = emptySnapshot())
        val offlineInbox = ApprovalScreenReadState.Error(
            kind = ApprovalReadFailureKind.OFFLINE,
            message = "서버에 연결할 수 없어 승인 요청을 확인하지 못했습니다.",
        )

        val failed = HomeReducer.reduce(loaded, HomeUiIntent.LoadFailed("Failed to connect")).state
        assertTrue(failed.connectionLost)
        assertTrue(failed.approvalReadState() is ApprovalScreenReadState.Error)
        assertEquals(offlineInbox, resolveApprovalDetailReadState(offlineInbox, failed))

        val retryingOffline = HomeReducer.reduce(failed, HomeUiIntent.Refresh).state
        assertTrue(retryingOffline.isLoading)
        assertTrue(retryingOffline.connectionLost)
        assertEquals(ApprovalScreenReadState.Loading, retryingOffline.approvalReadState())
        assertEquals(ApprovalScreenReadState.Loading, resolveApprovalDetailReadState(offlineInbox, retryingOffline))

        val recoveredOffline = HomeReducer.reduce(retryingOffline, HomeUiIntent.SnapshotLoaded(emptySnapshot())).state
        assertFalse(recoveredOffline.connectionLost)
        assertEquals(ApprovalScreenReadState.Authoritative, recoveredOffline.approvalReadState())
        assertEquals(
            ApprovalScreenReadState.Authoritative,
            resolveApprovalDetailReadState(ApprovalScreenReadState.Authoritative, recoveredOffline),
        )

        val feedErrors = listOf(
            ApprovalFeedState.Error(ApprovalReadFailureKind.SERVER_ERROR, "HTTP 500", httpStatus = 500),
            ApprovalFeedState.Error(ApprovalReadFailureKind.FORBIDDEN, "HTTP 403", httpStatus = 403),
        )
        for (feedError in feedErrors) {
            val inboxError = ApprovalScreenReadState.Error(
                kind = feedError.kind,
                message = feedError.message,
                httpStatus = feedError.httpStatus,
            )
            val errored = HomeReducer.reduce(
                loaded,
                HomeUiIntent.SnapshotLoaded(emptySnapshot().copy(approvalFeedState = feedError)),
            ).state
            assertFalse(errored.connectionLost)
            assertEquals(inboxError, errored.approvalReadState())
            assertEquals(inboxError, resolveApprovalDetailReadState(inboxError, errored))

            val retryingFeed = HomeReducer.reduce(errored, HomeUiIntent.Refresh).state
            assertTrue(retryingFeed.isLoading)
            assertFalse(retryingFeed.connectionLost)
            assertEquals(ApprovalScreenReadState.Loading, retryingFeed.approvalReadState())
            assertEquals(ApprovalScreenReadState.Loading, resolveApprovalDetailReadState(inboxError, retryingFeed))
            assertEquals(
                ApprovalScreenReadState.Loading,
                resolveApprovalDetailReadState(ApprovalScreenReadState.Authoritative, retryingFeed),
            )

            val recoveredFeed = HomeReducer.reduce(retryingFeed, HomeUiIntent.SnapshotLoaded(emptySnapshot())).state
            assertEquals(ApprovalScreenReadState.Authoritative, recoveredFeed.approvalReadState())
            assertEquals(
                ApprovalScreenReadState.Authoritative,
                resolveApprovalDetailReadState(ApprovalScreenReadState.Authoritative, recoveredFeed),
            )
        }

        val healthyPolling = HomeReducer.reduce(loaded, HomeUiIntent.Refresh).state
        assertTrue(healthyPolling.isLoading)
        assertFalse(healthyPolling.connectionLost)
        assertEquals(ApprovalScreenReadState.Authoritative, healthyPolling.approvalReadState())
        assertEquals(
            ApprovalScreenReadState.Authoritative,
            resolveApprovalDetailReadState(ApprovalScreenReadState.Authoritative, healthyPolling),
        )
    }

    private fun sampleInboxApproval() = BotApprovalItem(
        approvalId = "apr-vm-1",
        botId = "bot-1",
        botDisplayName = "Slack Bot",
        runId = "run-1",
        actionId = "slack.send",
        descriptor = ActionDescriptor(
            toolName = "slack.send",
            actionClass = ActionClass.SEND,
            target = "C_TEST",
            payloadSha256 = "a".repeat(64),
            policyEpoch = 1,
            reversible = false,
            tainted = false,
        ),
        botProseNote = "",
        createdAtEpochMs = 1797077379232L,
        expiresAtEpochMs = 1797078279232L,
        cardId = "apr:apr-vm-1",
    )

    @Test
    fun inboxDecisionRechecksTheFeedAndHostBeforeResolve() = runTest(mainDispatcher) {
        val host = sampleHost()
        val hosts = FakeHostConnectionRepo(host)
        val feed = ApprovalFeedStateStore()
        val expiry = SessionExpiry()
        val item = sampleInboxApproval()
        val calls = mutableListOf<ApprovalDecision>()
        val repository = object : ApprovalRepository {
            override suspend fun resolveApproval(decision: ApprovalDecision): Result<ApprovalOutcome> {
                calls.add(decision)
                return Result.failure(IllegalStateException("unexpected submission"))
            }
        }
        val vm = InboxViewModel(
            ResolveApprovalUseCase(repository), feed, ApprovalDispatchLedger(), hosts, expiry, sendsNothing(repository),
        ) { item.createdAtEpochMs }
        fun publish(items: List<BotApprovalItem>) {
            feed.record(host.toSessionKey(), feed.nextGeneration(), ApprovalFeedState.Loaded(items))
        }
        suspend fun verifyBlocked(change: () -> Unit) {
            publish(listOf(item))
            vm.setApprovals(listOf(item))
            runCurrent()
            vm.dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.ONCE))
            assertTrue(item.approvalId in vm.state.value.pendingApprovalIds)
            change()
            runCurrent()
            assertTrue(calls.isEmpty())
            assertTrue(vm.state.value.pendingApprovalIds.isEmpty())
        }
        verifyBlocked { vm.setApprovals(emptyList()) }
        verifyBlocked { publish(emptyList()) }
        verifyBlocked { publish(listOf(item.copy(cardId = "other"))) }
        verifyBlocked { publish(listOf(item, item.copy(runId = "other"))) }
        verifyBlocked { hosts.activeProfile.value = host.copy(scope = "mobile:readonly") }
        hosts.activeProfile.value = host
        verifyBlocked { expiry.expire(host) }
    }

    @Test
    fun inboxDecisionChecksExpiryWhenDispatchRunsForBothChoices() = runTest(mainDispatcher) {
        val host = sampleHost()
        val feed = ApprovalFeedStateStore()
        val calls = mutableListOf<ApprovalDecision>()
        val repository = object : ApprovalRepository {
            override suspend fun resolveApproval(decision: ApprovalDecision): Result<ApprovalOutcome> {
                calls.add(decision)
                return Result.failure(IllegalStateException("retry"))
            }
        }
        val approval = sampleInboxApproval()
        var now = approval.createdAtEpochMs
        val vm = InboxViewModel(
            ResolveApprovalUseCase(repository), feed, ApprovalDispatchLedger(), FakeHostConnectionRepo(host), SessionExpiry(),
            sendsNothing(repository),
        ) { now }
        for (scope in listOf(ApprovalScopeChoice.ONCE, ApprovalScopeChoice.REJECT)) {
            suspend fun decide(item: BotApprovalItem, delayMs: Long, expectedCalls: Int) {
                now = approval.expiresAtEpochMs - 1L
                calls.clear()
                val items = listOf(item)
                feed.record(host.toSessionKey(), feed.nextGeneration(), ApprovalFeedState.Loaded(items))
                vm.setApprovals(items)
                runCurrent()
                vm.dispatch(InboxUiIntent.RequestDecision(item, scope))
                assertTrue(item.approvalId in vm.state.value.pendingApprovalIds)
                now += delayMs
                runCurrent()
                assertEquals(expectedCalls, calls.size)
                if (expectedCalls == 1) assertEquals(scope, calls.single().scope)
                assertTrue(vm.state.value.pendingApprovalIds.isEmpty())
            }
            decide(approval, 1L, 0)
            decide(approval, 2L, 0)
            decide(approval, 0L, 1)
            decide(approval.copy(expiresAtEpochMs = 0L), 2L, 1)
        }
    }

    @Test
    fun inboxViewModelTracksReadStateAndBlocksConcurrentAndReplayDispatches() = runTest(mainDispatcher) {
        val host = sampleHost()
        val hostRepo = FakeHostConnectionRepo(host)
        val sessionExpiry = SessionExpiry()
        val feedStore = ApprovalFeedStateStore()
        val ledger = ApprovalDispatchLedger()
        var resolveCalls = 0
        val gate = CompletableDeferred<Unit>()
        val fakeRepo = object : ApprovalRepository {
            override suspend fun resolveApproval(decision: ApprovalDecision): Result<ApprovalOutcome> {
                resolveCalls++
                gate.await()
                return Result.success(
                    ApprovalOutcome(
                        approvalId = decision.approvalId,
                        accepted = true,
                        exitCode = AfExitCode.OK,
                        awaitingSnapshot = true,
                        detail = "접수됨",
                    ),
                )
            }
        }
        val approvalItem = sampleInboxApproval()
        val vm = InboxViewModel(
            resolveApproval = ResolveApprovalUseCase(fakeRepo),
            approvalFeedStore = feedStore,
            dispatchLedger = ledger,
            hostRepository = hostRepo,
            sessionExpiry = sessionExpiry,
            approveOutboundSend = sendsNothing(fakeRepo),
            clockMs = { approvalItem.createdAtEpochMs },
        )
        runCurrent()
        assertEquals(ApprovalScreenReadState.Loading, vm.state.value.readState)
        assertEquals(0, vm.state.value.dispatchMetrics.totalDispatchAttempts)

        feedStore.record(
            host.toSessionKey(),
            feedStore.nextGeneration(),
            ApprovalFeedState.Error(
                kind = ApprovalReadFailureKind.SERVER_ERROR,
                message = "서버 오류 (HTTP 500)",
                httpStatus = 500,
            ),
        )
        runCurrent()
        vm.setApprovals(emptyList())
        assertTrue(vm.state.value.readState is ApprovalScreenReadState.Error)

        vm.setApprovals(listOf(approvalItem))
        feedStore.record(host.toSessionKey(), feedStore.nextGeneration(), ApprovalFeedState.Loaded(listOf(approvalItem)))
        runCurrent()
        assertEquals(ApprovalScreenReadState.Authoritative, vm.state.value.readState)

        vm.dispatch(InboxUiIntent.UpdateRejectDraft(approvalItem.approvalId, "임시 사유"))
        vm.dispatch(InboxUiIntent.RequestDecision(approvalItem, ApprovalScopeChoice.ONCE))
        vm.dispatch(InboxUiIntent.RequestDecision(approvalItem, ApprovalScopeChoice.REJECT))
        runCurrent()
        assertEquals(1, resolveCalls)
        gate.complete(Unit)
        runCurrent()
        vm.dispatch(InboxUiIntent.RequestDecision(approvalItem, ApprovalScopeChoice.ONCE))
        runCurrent()
        assertEquals(1, resolveCalls)
        assertTrue(approvalItem.approvalId in vm.state.value.awaitingSnapshotIds)
        assertTrue(vm.state.value.lastOutcome != null)

        val hostB = sampleHost(pairedAtEpochMs = 9_999L).copy(
            id = "pair-host-b",
            baseUrl = "https://host-b.tail9f.ts.net",
        )
        hostRepo.activeProfile.value = hostB
        runCurrent()
        assertEquals(ApprovalScreenReadState.Loading, vm.state.value.readState)
        assertTrue(vm.state.value.awaitingSnapshotIds.isEmpty())
        assertTrue(vm.state.value.pendingApprovalIds.isEmpty())
        assertTrue(vm.state.value.rejectDraftById.isEmpty())
        assertEquals(null, vm.state.value.lastOutcome)

        feedStore.record(hostB.toSessionKey(), feedStore.nextGeneration(), ApprovalFeedState.Loaded(emptyList()))
        runCurrent()
        assertEquals(ApprovalScreenReadState.Authoritative, vm.state.value.readState)

        sessionExpiry.expire(hostB)
        runCurrent()
        assertEquals(ApprovalScreenReadState.AuthExpired, vm.state.value.readState)
    }

    @Test
    fun chatFollowsNewContentOnlyAfterUserReturnsToBottomAndStops() {
        val follow = ChatFollowState()
        assertTrue(follow.shouldScroll(false))
        follow.onUserScroll()
        assertFalse(follow.shouldScroll(true))
        assertFalse(follow.shouldScroll(false))
        follow.onScrollTowardEnd(atEnd = false)
        assertFalse(follow.shouldScroll(false))
        follow.onScrollTowardEnd(atEnd = true)
        assertFalse(follow.shouldScroll(true))
        assertTrue(follow.shouldScroll(false))
    }

    @Test
    fun botLiveViewModelReattachesWhenActiveRunIdChangesOrStreamFails() = runTest(mainDispatcher) {
        val subscriptions = mutableListOf<Pair<String, String?>>()
        val activeStreams = mutableListOf<MutableSharedFlow<AgUiStreamSignal>>()
        var completeStreamImmediately = false

        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> {
                subscriptions += botId to runId
                if (completeStreamImmediately) {
                    return flow {
                        emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.CONNECTING))
                        emit(AgUiStreamSignal.StreamError("HTTP 500", willRetry = false))
                        emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
                    }
                }
                val channel = MutableSharedFlow<AgUiStreamSignal>(replay = 4)
                activeStreams += channel
                channel.tryEmit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
                return channel
            }
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> =
                Result.success(
                    BotChatThread(
                        conversationId = "conv-1",
                        messages = listOf(BotChatMessage("m1", "conv-1", 1, BotChatRole.USER, "안녕")),
                    ),
                )

            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?): Result<BotChatSendResult> =
                Result.failure(UnsupportedOperationException())
        }
        val genUiRepo = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> =
                Result.failure(UnsupportedOperationException())
        }

        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
            botChat = chatRepo,
            botBrowser = UnusedBotBrowserRepository,
            botOperations = UnusedBotOperationsRepository,
            deskRealtime = UnusedDeskRealtimeRepository,
        )

        val botRun1 = BotSummary(
            botId = "bot-1",
            slug = "bot-1",
            displayName = "Ops",
            role = "ops",
            cardState = CardState.WORKING,
            characterState = BotCharacterState.WORKING,
            hueSlot = AgentHueSlot.entries.first(),
            policyEpoch = 1,
            activeRunId = "run-1",
        )
        vm.attach(botRun1)
        runCurrent()
        assertEquals(listOf("bot-1" to "run-1"), subscriptions)
        assertEquals(AgUiConnectionStatus.LIVE, vm.state.value.streamState.connectionStatus)
        assertEquals(1, vm.state.value.chatMessages.size)

        vm.editChatInput("작성 중")
        vm.attach(botRun1.copy(displayName = "Ops Updated"))
        runCurrent()
        assertEquals(1, subscriptions.size)

        val botRun2 = botRun1.copy(activeRunId = "run-2")
        vm.attach(botRun2)
        runCurrent()
        assertEquals(listOf("bot-1" to "run-1", "bot-1" to "run-2"), subscriptions)
        assertEquals("작성 중", vm.composerState.value.input)
        assertEquals(1, vm.state.value.chatMessages.size)

        completeStreamImmediately = true
        val botRun3 = botRun1.copy(activeRunId = "run-3")
        vm.attach(botRun3)
        runCurrent()
        assertEquals(AgUiConnectionStatus.FAILED, vm.state.value.streamState.connectionStatus)
        assertEquals(null, vm.state.value.streamState.lastError)

        completeStreamImmediately = false
        vm.attach(botRun3)
        runCurrent()
        assertEquals(
            listOf("bot-1" to "run-1", "bot-1" to "run-2", "bot-1" to "run-3", "bot-1" to "run-3"),
            subscriptions,
        )
        assertEquals(AgUiConnectionStatus.LIVE, vm.state.value.streamState.connectionStatus)

        activeStreams.last().tryEmit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.IDLE))
        runCurrent()
        vm.reconnectIfDisconnected()
        runCurrent()
        assertEquals(5, subscriptions.size)
        assertEquals(AgUiConnectionStatus.LIVE, vm.state.value.streamState.connectionStatus)
    }

    @Test
    fun homeViewModelPausesPollingInBackgroundAndRefreshesImmediatelyOnForegroundResume() = runTest(mainDispatcher) {
        var fetchCount = 0
        val hostRepo = FakeHostConnectionRepo(sampleHost())
        val snapshotRepo = object : DeskSnapshotRepository {
            override suspend fun fetchSnapshot(): Result<DeskSnapshot> {
                fetchCount += 1
                return Result.success(emptySnapshot())
            }
        }
        val vm = HomeViewModel(
            loadHomeDashboard = LoadHomeDashboardUseCase(snapshotRepo, OrderApprovalsNarrowFirstUseCase()),
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            onSnapshotAlerts = {},
            onClearAlerts = {},
            onSyncPush = {},
            pollIntervalMs = 15_000L,
        )

        runCurrent()
        assertEquals(1, fetchCount)

        vm.setForeground(false)
        runCurrent()
        advanceTimeBy(60_000L)
        runCurrent()
        assertEquals(1, fetchCount)

        vm.setForeground(true)
        runCurrent()
        assertEquals(2, fetchCount)

        advanceTimeBy(15_000L)
        runCurrent()
        assertEquals(3, fetchCount)

        vm.setForeground(false)
        runCurrent()
    }

    @Test
    fun homeViewModelHaltsPollingOn401UnauthorizedAndResumesAfterRepair() = runTest(mainDispatcher) {
        var fetchCount = 0
        var return401 = true
        var alertsCleared = 0
        var pushSynced = 0
        val hostRepo = FakeHostConnectionRepo(sampleHost(pairedAtEpochMs = 1_000L))
        val snapshotRepo = object : DeskSnapshotRepository {
            override suspend fun fetchSnapshot(): Result<DeskSnapshot> {
                fetchCount += 1
                return if (return401) {
                    Result.failure(UnauthorizedSessionException())
                } else {
                    Result.success(emptySnapshot())
                }
            }
        }
        val vm = HomeViewModel(
            loadHomeDashboard = LoadHomeDashboardUseCase(snapshotRepo, OrderApprovalsNarrowFirstUseCase()),
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            onSnapshotAlerts = {},
            onClearAlerts = { alertsCleared += 1 },
            onSyncPush = { pushSynced += 1 },
            pollIntervalMs = 15_000L,
        )

        runCurrent()
        assertEquals(1, fetchCount)
        assertTrue(vm.state.value.authExpired)
        assertTrue(HomeContentState.from(vm.state.value) is HomeContentState.AuthExpired)
        assertEquals(1, alertsCleared)
        assertEquals(1, pushSynced)

        advanceTimeBy(60_000L)
        runCurrent()
        assertEquals(1, fetchCount)

        return401 = false
        hostRepo.saveAndActivateProfile(sampleHost(pairedAtEpochMs = 2_000L), "tok_rotated")
        runCurrent()
        assertFalse(vm.state.value.authExpired)
        assertEquals(2, fetchCount)
        assertEquals(2, pushSynced)
        assertTrue(HomeContentState.from(vm.state.value) is HomeContentState.Loaded)

        vm.setForeground(false)
        runCurrent()
    }

    @Test
    fun transcript401BlocksWritesAndLateHomeResultsUntilSameHostIsPairedAgain() = runTest(mainDispatcher) {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(403))
            server.enqueue(MockResponse().setResponseCode(401))
            server.enqueue(MockResponse().setBody("""{"projectId":"p","vision":"edited"}"""))
            val host = sampleHost().copy(baseUrl = server.url("/").toString().trimEnd('/'))
            val hosts = FakeHostConnectionRepo(host)
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, null) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val expiry = SessionExpiry()
            val workspace = WorkspaceRepository(hosts, registry, api, expiry) { error("메모 조회 없음") }
            val pending = CompletableDeferred<DeskSnapshot>()
            var fetches = 0
            val snapshots = object : DeskSnapshotRepository {
                override suspend fun fetchSnapshot(): Result<DeskSnapshot> {
                    fetches++
                    return Result.success(if (fetches == 2) pending.await() else emptySnapshot())
                }
            }
            val home = HomeViewModel(
                loadHomeDashboard = LoadHomeDashboardUseCase(snapshots, OrderApprovalsNarrowFirstUseCase()),
                hostRepository = hosts,
                sessionExpiry = expiry,
                onSnapshotAlerts = {},
                onClearAlerts = {},
                onSyncPush = {},
            )
            home.setForeground(false)
            runCurrent()
            home.refresh()
            runCurrent()
            assertTrue(HomeContentState.from(home.state.value) is HomeContentState.Loaded)
            val owner = MobileScope.MOBILE_STANDARD.wire
            val readOnly = MobileScope.MOBILE_READONLY.wire
            assertEquals(owner, home.state.value.actionScope(owner))
            assertEquals(readOnly, home.state.value.actionScope(readOnly))
            assertEquals(readOnly, home.state.value.copy(activeHost = host.copy(scope = readOnly)).actionScope(owner))
            val denied = workspace.search(host, "term", "p", null)
            assertTrue(denied.isFailure && denied.exceptionOrNull() !is UnauthorizedSessionException)
            assertFalse(home.state.value.authExpired)
            home.refresh()
            runCurrent()
            assertEquals(2, fetches)
            val result = workspace.search(host, "term", "p", "next")
            assertTrue(result.exceptionOrNull() is UnauthorizedSessionException)
            val edit = WorkspaceEdit.Vision("p", "edited")
            assertTrue(workspace.edit(host, edit).exceptionOrNull() is UnauthorizedSessionException)
            assertEquals(2, server.requestCount)
            assertEquals("/api/search/transcripts?q=term&projectId=p", server.takeRequest().path)
            assertEquals("/api/search/transcripts?q=term&projectId=p&cursor=next", server.takeRequest().path)
            runCurrent()
            assertTrue(HomeContentState.from(home.state.value) is HomeContentState.AuthExpired)
            assertEquals(readOnly, home.state.value.actionScope(owner))
            pending.complete(emptySnapshot())
            home.setForeground(true)
            home.refresh()
            advanceTimeBy(60_000)
            runCurrent()
            assertEquals(2, fetches)
            assertTrue(home.state.value.authExpired)
            assertEquals(readOnly, home.state.value.actionScope(owner))

            val repaired = host.copy(pairedAtEpochMs = host.pairedAtEpochMs + 1)
            registry.update(repaired.baseUrl, null)
            hosts.saveAndActivateProfile(repaired, null)
            runCurrent()
            assertEquals(3, fetches)
            assertTrue(HomeContentState.from(home.state.value) is HomeContentState.Loaded)
            home.setForeground(false)
            runCurrent()
            assertEquals(owner, home.state.value.actionScope(owner))
            assertEquals("p", workspace.edit(repaired, edit).getOrThrow())
            assertEquals("/api/projects/p/vision", server.takeRequest().path)
            assertEquals(3, server.requestCount)
        }
    }

    @Test
    fun lateTranscript401DoesNotExpireReplacementBinding() = runTest(mainDispatcher) {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(401))
            server.enqueue(MockResponse().setBody("""{"projectId":"p","vision":"new"}"""))
            val host = sampleHost().copy(baseUrl = server.url("/").toString().trimEnd('/'))
            val hosts = FakeHostConnectionRepo(host)
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, null) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)).newBuilder()
                .addInterceptor { chain ->
                    chain.proceed(chain.request()).also { response ->
                        if (response.code == 401) registry.update(host.baseUrl, null)
                    }
                }
                .build()
            val api = NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val workspace = WorkspaceRepository(hosts, registry, api, SessionExpiry()) { error("메모 조회 없음") }
            assertTrue(workspace.search(host, "term", null, null).isFailure)
            assertEquals("p", workspace.edit(host, WorkspaceEdit.Vision("p", "new")).getOrThrow())
            assertEquals(2, server.requestCount)
        }
    }

    @Test
    fun qrScanDebouncerPreventsRepeatedInvalidSpamWhileAcceptingNewQrImmediately() {
        var nowMs = 1_000L
        val debouncer = QrScanDebouncer(samePayloadCooldownMs = 2_500L, clockMs = { nowMs })

        assertFalse(debouncer.shouldAccept(null))
        assertFalse(debouncer.shouldAccept("   "))
        assertTrue(debouncer.shouldAccept("https://invalid.example/not-pairing"))

        nowMs += 500L
        assertFalse(debouncer.shouldAccept("https://invalid.example/not-pairing"))

        nowMs += 100L
        assertTrue(debouncer.shouldAccept("afdesk-pair://v1?url=https%3A%2F%2Fdesk.tail9f.ts.net&code=afp_123"))

        nowMs += 100L
        assertTrue(debouncer.shouldAccept("https://invalid.example/not-pairing"))
        nowMs += 2_600L
        assertTrue(debouncer.shouldAccept("https://invalid.example/not-pairing"))
    }

    @Test
    fun briefingViewModelResolvesSessionPollsRealRepliesAndForwardsSelectedModel() = runTest(mainDispatcher) {
        var sessionStatus = "idle"
        val messages = mutableListOf<ProjectSessionMessage>()
        val sentSelections = mutableListOf<ChatModelOption?>()
        val realtimeFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 4)
        var loadCount = 0

        val repo = object : TestQuickInstructionRepository {
            override suspend fun resolveSession(): Result<ProjectSessionSummary> = Result.success(
                ProjectSessionSummary(
                    sessionId = "orch-1",
                    projectId = "",
                    title = "홈",
                    status = sessionStatus,
                    model = "claude-sonnet-4-5",
                ),
            )

            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loadCount += 1
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(
                            sessionId = sessionId,
                            projectId = "",
                            title = "홈",
                            status = sessionStatus,
                            model = "claude-sonnet-4-5",
                        ),
                        messages = messages.toImmutableList(),
                    ),
                )
            }

            override suspend fun loadModels(sessionId: String): Result<List<ChatModelOption>> =
                Result.success(listOf(ChatModelOption("acc-1", "codex", "gpt-5", "Codex · gpt-5")))

            override suspend fun send(
                sessionId: String?,
                text: String,
                selection: ChatModelOption?,
            ): Result<HomeInstructionReceipt> {
                sentSelections += selection
                sessionStatus = "running"
                messages += ProjectSessionMessage("u1", BotChatRole.USER, text)
                return Result.success(HomeInstructionReceipt(status = "running", sessionId = "orch-1"))
            }
        }
        val realtimeRepo = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
        }

        val vm = BriefingViewModel(
            quickInstruction = repo,
            realtimeRepository = realtimeRepo,
            activePollIntervalMs = 2_000L,
            idlePollIntervalMs = 5_000L,
            maxActivePolls = 10,
        )

        try {
            vm.syncSession(connected = true, snapshotSessionId = null)
            runCurrent()
            assertEquals("orch-1", vm.state.value.sessionId)
            assertEquals("claude-sonnet-4-5", vm.state.value.currentModel)
            assertEquals(1, loadCount)

            val models = vm.loadModels("orch-1").getOrThrow()
            vm.selectModel(models.single())
            vm.edit("빌드 상태 확인해 줘")
            vm.send(null)
            runCurrent()

            assertEquals(listOf(models.single()), sentSelections)
            assertEquals("", vm.state.value.input)
            assertFalse(vm.state.value.isSending)
            assertTrue(vm.state.value.isAwaitingReply)
            assertEquals(1, vm.state.value.messages.size)
            assertEquals(HomeChatRole.USER, vm.state.value.messages.single().role)
            assertFalse(vm.state.value.messages.any { it.text == "지시를 보냈습니다." })
            assertEquals(2, loadCount)

            advanceTimeBy(2_000L)
            runCurrent()
            assertEquals(3, loadCount)
            assertTrue(vm.state.value.isAwaitingReply)

            sessionStatus = "idle"
            messages += ProjectSessionMessage("a1", BotChatRole.ASSISTANT, "모든 빌드가 정상입니다.")
            realtimeFlow.tryEmit(
                DeskRealtimeEvent.AgentTurnTerminal(
                    sessionId = "orch-1",
                    turnId = "turn-1",
                    status = "completed",
                    timestampEpochMs = 1_000L,
                ),
            )
            runCurrent()

            assertFalse(vm.state.value.isAwaitingReply)
            assertEquals(2, vm.state.value.messages.size)
            assertEquals(HomeChatRole.ASSISTANT, vm.state.value.messages[1].role)
            assertEquals("모든 빌드가 정상입니다.", vm.state.value.messages[1].text)
            val countAtCompletion = loadCount

            advanceTimeBy(2_000L)
            runCurrent()
            assertEquals(countAtCompletion, loadCount)

            advanceTimeBy(3_000L)
            runCurrent()
            assertEquals(countAtCompletion + 1, loadCount)

            vm.setVisible(false)
            runCurrent()
            advanceTimeBy(15_000L)
            runCurrent()
            assertEquals(countAtCompletion + 1, loadCount)
        } finally {
            vm.setVisible(false)
            runCurrent()
        }
    }

    @Test
    fun briefingViewModelReloadsOnReconnectedAndSessionUpdatedWithoutStarvingActivePolling() = runTest(mainDispatcher) {
        var sessionStatus = "running"
        val messages = mutableListOf(ProjectSessionMessage("u1", BotChatRole.USER, "확인"))
        val realtimeFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val stalePollGate = kotlinx.coroutines.CompletableDeferred<Result<ProjectSessionDetail>>()
        var loadCall = 0

        val repo = object : TestQuickInstructionRepository {
            override suspend fun resolveSession(): Result<ProjectSessionSummary> = Result.success(
                ProjectSessionSummary("orch-1", "", "홈", sessionStatus),
            )

            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loadCall += 1
                if (loadCall == 2) return stalePollGate.await()
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(sessionId, "", "홈", sessionStatus),
                        messages = messages.toImmutableList(),
                    ),
                )
            }

            override suspend fun send(
                sessionId: String?,
                text: String,
                selection: ChatModelOption?,
            ): Result<HomeInstructionReceipt> = Result.success(HomeInstructionReceipt("running", "orch-1"))
        }
        val realtimeRepo = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
        }

        val vm = BriefingViewModel(
            quickInstruction = repo,
            realtimeRepository = realtimeRepo,
            activePollIntervalMs = 2_000L,
            idlePollIntervalMs = 5_000L,
            maxActivePolls = 10,
        )

        try {
            vm.syncSession(connected = true, snapshotSessionId = "orch-1")
            runCurrent()
            assertEquals(1, loadCall)

            advanceTimeBy(1_000L)
            runCurrent()
            realtimeFlow.tryEmit(
                DeskRealtimeEvent.AgentTurnProgress(
                    sessionId = "orch-1",
                    turnId = "t1",
                    label = "명령 실행 중…",
                    phase = "tool",
                    heartbeat = true,
                    hasOutput = false,
                    timestampEpochMs = 1_000L,
                ),
            )
            runCurrent()
            advanceTimeBy(1_000L)
            runCurrent()
            assertEquals(2, loadCall)

            sessionStatus = "idle"
            messages += ProjectSessionMessage("a1", BotChatRole.ASSISTANT, "재연결 후 답변")
            realtimeFlow.tryEmit(DeskRealtimeEvent.Reconnected(reason = "ws_reconnected", timestampEpochMs = 2_000L))
            runCurrent()
            assertEquals(2, vm.state.value.messages.size)
            assertEquals("재연결 후 답변", vm.state.value.messages.last().text)

            stalePollGate.complete(
                Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary("orch-1", "", "홈", "running"),
                        messages = listOf(ProjectSessionMessage("u1", BotChatRole.USER, "확인")).toImmutableList(),
                    ),
                ),
            )
            runCurrent()
            assertEquals(2, vm.state.value.messages.size)
            assertEquals("재연결 후 답변", vm.state.value.messages.last().text)

            messages += ProjectSessionMessage("a2", BotChatRole.ASSISTANT, "세션 갱신 답변")
            realtimeFlow.tryEmit(
                DeskRealtimeEvent.SessionUpdated(
                    sessionId = "orch-1",
                    status = "idle",
                    timestampEpochMs = 3_000L,
                ),
            )
            runCurrent()
            assertEquals(3, vm.state.value.messages.size)
            assertEquals("세션 갱신 답변", vm.state.value.messages.last().text)
        } finally {
            vm.setVisible(false)
            runCurrent()
        }
    }

    @Test
    fun briefingViewModelRoutesProjectRequestsHandlesAmbiguityConfirmAndGuardsDuplicates() = runTest(mainDispatcher) {
        val directive = parseHomeProjectDirective("/pm \"Alpha App\" Run CI checks")
        assertEquals(ParsedHomeProjectDirective("Alpha App", "Run CI checks"), directive)

        val confirmGate = CompletableDeferred<Result<HomeProjectRequestResult>>()
        val sentInputs = mutableListOf<HomeProjectRequestInput>()
        val confirmedIds = mutableListOf<String>()

        val repo = object : TestQuickInstructionRepository {
            override suspend fun resolveSession() = Result.failure<ProjectSessionSummary>(UnsupportedOperationException())
            override suspend fun loadSession(sessionId: String) = Result.failure<ProjectSessionDetail>(UnsupportedOperationException())
            override suspend fun send(sessionId: String?, text: String, selection: ChatModelOption?) =
                Result.failure<HomeInstructionReceipt>(UnsupportedOperationException())

            override suspend fun sendHomeProjectRequest(input: HomeProjectRequestInput): Result<HomeProjectRequestResult> {
                sentInputs += input
                return Result.success(
                    HomeProjectRequestResult.Ambiguous(
                        bindingId = "bind-1",
                        homeMessageId = "hm-1",
                        reason = "multiple_matches",
                        candidates = listOf(
                            HomeProjectCandidate("p-a", "Alpha A", "10"),
                            HomeProjectCandidate("p-b", "Alpha B", "20"),
                        ),
                        wakes = 0,
                    ),
                )
            }

            override suspend fun confirmHomeProjectRequest(
                bindingId: String,
                input: ConfirmHomeProjectRequestInput,
            ): Result<HomeProjectRequestResult> {
                confirmedIds += input.targetProjectId
                return confirmGate.await()
            }
        }

        var normalCalls = 0
        val repoWithNormal = object : QuickInstructionRepository by repo {
            override suspend fun send(sessionId: String?, text: String, selection: ChatModelOption?): Result<HomeInstructionReceipt> {
                normalCalls += 1
                return Result.success(HomeInstructionReceipt(sessionId = sessionId ?: "orch-1", status = "sent"))
            }
        }
        val vmNormal = BriefingViewModel(repoWithNormal)
        val vm = BriefingViewModel(repo)
        try {
            vmNormal.syncSession(connected = true, snapshotSessionId = "orch-1")
            vmNormal.edit("일반 질문입니다")
            vmNormal.send(sessionId = "orch-1", projects = listOf(RegisteredProject(projectId = "p-a", name = "Alpha A")))
            runCurrent()
            assertEquals(1, normalCalls)
            assertTrue(sentInputs.isEmpty())
            assertEquals(HomeProjectRequestUiState.Idle, vmNormal.state.value.projectRequestState)

            vm.syncSession(connected = true, snapshotSessionId = null)
            vm.selectProjectTarget("p-a")
            vm.edit("/pm Beta Fix flaky test")
            vm.send(
                sessionId = null,
                projects = listOf(RegisteredProject(projectId = "p-a", name = "Alpha A")),
            )
            runCurrent()

            assertEquals(1, sentInputs.size)
            assertEquals("p-a", sentInputs[0].targetProjectId)
            assertEquals(null, sentInputs[0].projectName)
            assertEquals("/pm Beta Fix flaky test", sentInputs[0].content)
            assertTrue(!sentInputs[0].requestId.isNullOrBlank())
            assertEquals("", vm.state.value.input)
            val card = vm.state.value.projectRequestState as HomeProjectRequestUiState.Ambiguous
            assertEquals(2, card.candidates.size)

            vm.confirmProjectCandidate(card.candidates[0])
            vm.confirmProjectCandidate(card.candidates[1])
            runCurrent()
            assertEquals(listOf("p-a"), confirmedIds)

            confirmGate.complete(
                Result.success(
                    HomeProjectRequestResult.Delivered(
                        bindingId = "bind-1",
                        homeMessageId = "hm-1",
                        projectId = "p-a",
                        sessionId = "pm-sess-a",
                    ),
                ),
            )
            runCurrent()

            val delivered = vm.state.value.projectRequestState as HomeProjectRequestUiState.Delivered
            assertEquals("Alpha A", delivered.projectName)
            assertEquals("pm-sess-a", delivered.sessionId)
            vm.dismissProjectRequestCard()
            assertEquals(HomeProjectRequestUiState.Idle, vm.state.value.projectRequestState)

            vm.selectProjectTarget("p-a")
            vm.syncAvailableProjects(listOf(RegisteredProject(projectId = "p-b", name = "Alpha B")))
            assertEquals(null, vm.state.value.selectedProjectId)

            vm.edit("/pm Alpha Run checks")
            vm.send(sessionId = null, projects = emptyList())
            runCurrent()
            assertEquals(2, sentInputs.size)
            assertEquals(null, sentInputs[1].targetProjectId)
            assertEquals("Alpha", sentInputs[1].projectName)
            assertEquals("Run checks", sentInputs[1].content)
            assertTrue(!sentInputs[1].requestId.isNullOrBlank())

            val projects = listOf("p-a", "p-b").map { RegisteredProject(projectId = it, name = "같은 이름") }
            val order = listOf("p-a", "p-b", "p-a")
            order.forEachIndexed { index, id ->
                vm.selectProjectTarget(id)
                vm.edit("첫 요청 $index")
                repeat(2) { vm.send("orch-1", projects) }
                runCurrent()
            }
            assertEquals(order, sentInputs.drop(2).map { it.targetProjectId })
            assertEquals(listOf("첫 요청 0", "첫 요청 1", "첫 요청 2"), sentInputs.drop(2).map { it.content })
            vm.selectProjectTarget("p-b")
            vm.edit("다른 프로젝트로 전달하면 안 되는 요청")
            vm.syncAvailableProjects(projects.take(1))
            vm.send("orch-1", projects.take(1))
            runCurrent()
            assertEquals(5, sentInputs.size)
            assertTrue(vm.state.value.resultIsError)
            assertEquals("다른 프로젝트로 전달하면 안 되는 요청", vm.state.value.input)
            assertEquals("p-b", vm.state.value.selectedProjectId)
        } finally {
            vmNormal.setVisible(false)
            vm.setVisible(false)
            runCurrent()
        }
    }

    @Test
    fun connectionViewModelPreviewCancelsStaleResponseAndGuardsAgainstOverwrite() = runTest(mainDispatcher) {
        val qr1Deferred = CompletableDeferred<HostPreview>()
        val qr2Deferred = CompletableDeferred<HostPreview>()
        val requestedUrls = mutableListOf<String>()
        val repo = object : HostConnectionRepository {
            override val profiles = MutableStateFlow(emptyList<HostProfile>())
            override val activeProfile = MutableStateFlow<HostProfile?>(null)
            override val vpnState = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = null
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
                Result.failure<HostProfile>(UnsupportedOperationException())
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
            override suspend fun activeBearerToken(): String? = null
            override suspend fun signOutActiveDevice() = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String): HostPreview {
                requestedUrls += baseUrl
                return when (baseUrl) {
                    "http://10.0.2.2:19121" -> qr1Deferred.await()
                    else -> qr2Deferred.await()
                }
            }
        }
        val vm = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo))
        val qr1 = "agentflow://pair?host=http%3A%2F%2F10.0.2.2%3A19121&code=afp_one_0123456789abcdef&env=env-1&version=0.1.0&scope=mobile%3Astandard"
        val qr2 = "agentflow://pair?host=http%3A%2F%2F10.0.2.2%3A19122&code=afp_two_0123456789abcdef&env=env-2&version=0.1.0&scope=mobile%3Astandard"

        vm.stagePairingPayload(qr1)
        runCurrent()
        assertEquals(listOf("http://10.0.2.2:19121"), requestedUrls)

        vm.stagePairingPayload(qr2)
        runCurrent()
        assertEquals(listOf("http://10.0.2.2:19121", "http://10.0.2.2:19122"), requestedUrls)

        qr2Deferred.complete(HostPreview(environmentId = "env-2", serverVersion = "0.7.14"))
        runCurrent()
        assertEquals("0.7.14", vm.state.value.hostPreview?.serverVersion)
        assertEquals("env-2", vm.state.value.hostPreview?.environmentId)

        qr1Deferred.complete(HostPreview(environmentId = "env-1", serverVersion = "0.7.10"))
        runCurrent()
        assertEquals("0.7.14", vm.state.value.hostPreview?.serverVersion)
        assertEquals("env-2", vm.state.value.hostPreview?.environmentId)

        vm.restartPairing()
        runCurrent()
        assertEquals(null, vm.state.value.hostPreview)
    }

    @Test
    fun briefingViewModelMarksConnectionLostWhenResolveSessionFailsWithIoError() = runTest(mainDispatcher) {
        var shouldFail = true
        val repo = object : TestQuickInstructionRepository {
            override suspend fun resolveSession(): Result<ProjectSessionSummary> =
                if (shouldFail) {
                    Result.failure(IOException("Failed to connect to /10.0.2.2:19122"))
                } else {
                    Result.success(
                        ProjectSessionSummary(
                            sessionId = "orch-1",
                            projectId = "home",
                            title = "홈 대화",
                            status = "idle",
                        ),
                    )
                }

            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(
                            sessionId = sessionId,
                            projectId = "home",
                            title = "홈 대화",
                            status = "idle",
                        ),
                        messages = emptyList<ProjectSessionMessage>().toImmutableList(),
                    ),
                )

            override suspend fun send(
                sessionId: String?,
                text: String,
                selection: ChatModelOption?,
            ): Result<HomeInstructionReceipt> = Result.success(HomeInstructionReceipt(status = "running", sessionId = sessionId))
        }
        val vm = BriefingViewModel(repo)
        try {
            vm.setVisible(true)
            vm.syncSession(connected = true, snapshotSessionId = null)
            runCurrent()

            assertTrue(vm.state.value.resultIsError)
            assertTrue(vm.state.value.connectionLost)

            shouldFail = false
            vm.refresh()
            runCurrent()

            assertFalse(vm.state.value.connectionLost)
            assertFalse(vm.state.value.resultIsError)
        } finally {
            vm.setVisible(false)
            runCurrent()
        }
    }

    @Test
    fun briefingViewModelClearsAccountIdWhenSessionChangesBeforeDetailLoadsOrFails() = runTest(mainDispatcher) {
        val gate = kotlinx.coroutines.CompletableDeferred<Result<ProjectSessionDetail>>()
        val repo = object : TestQuickInstructionRepository {
            override suspend fun resolveSession(): Result<ProjectSessionSummary> = Result.success(
                ProjectSessionSummary(
                    sessionId = "sess-a",
                    projectId = "home",
                    title = "홈 A",
                    status = "idle",
                    provider = "codex",
                    accountId = "acc-a",
                    model = "gpt-5.4",
                ),
            )

            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                if (sessionId == "sess-b") {
                    gate.await()
                } else {
                    Result.success(
                        ProjectSessionDetail(
                            session = ProjectSessionSummary(
                                sessionId = sessionId,
                                projectId = "home",
                                title = "홈 A",
                                status = "idle",
                                provider = "codex",
                                accountId = "acc-a",
                                model = "gpt-5.4",
                            ),
                            messages = emptyList<ProjectSessionMessage>().toImmutableList(),
                        ),
                    )
                }

            override suspend fun send(
                sessionId: String?,
                text: String,
                selection: ChatModelOption?,
            ): Result<HomeInstructionReceipt> = Result.success(HomeInstructionReceipt("running", sessionId))
        }
        val vm = BriefingViewModel(repo)
        try {
            vm.setVisible(true)
            vm.syncSession(connected = true, snapshotSessionId = "sess-a")
            runCurrent()
            assertEquals("acc-a", vm.state.value.currentAccountId)

            vm.syncSession(connected = true, snapshotSessionId = "sess-b")
            assertEquals("sess-b", vm.state.value.sessionId)
            assertNull(vm.state.value.currentModel)
            assertNull(vm.state.value.currentProvider)
            assertNull(vm.state.value.currentAccountId)

            gate.complete(Result.failure(IOException("timeout")))
            runCurrent()
            assertEquals("sess-b", vm.state.value.sessionId)
            assertNull(vm.state.value.currentModel)
            assertNull(vm.state.value.currentAccountId)
        } finally {
            vm.setVisible(false)
            runCurrent()
        }
    }
}
