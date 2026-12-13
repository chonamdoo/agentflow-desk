package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalDispatchOutcomeKind
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalLifecycleState
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.toSessionKey
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketRequestDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketResponseDto
import com.agentflow.mobile.core.network.dto.SignedActionTicketDto
import com.agentflow.mobile.core.network.dto.SignedTicketDispatchRequestDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.dto.TicketDispatchResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import java.net.SocketTimeoutException
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.ResponseBody.Companion.toResponseBody
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class ApprovalDispatchCounterexampleTest {

    private val validSha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

    private class MutableHostRepo(initialScope: String = MobileScope.MOBILE_STANDARD.wire) : HostConnectionRepository {
        private val profileFlow = MutableStateFlow<HostProfile?>(
            HostProfile(
                id = "pair-desk",
                displayName = "desk.tail9f.ts.net",
                baseUrl = "https://desk.tail9f.ts.net",
                scope = initialScope,
                transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                isActive = true,
            ),
        )
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOfNotNull(profileFlow.value))
        override val activeProfile: StateFlow<HostProfile?> = profileFlow
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        fun setScope(scope: String) {
            profileFlow.value = profileFlow.value?.copy(scope = scope)
        }
        fun setProfile(profile: HostProfile?) {
            profileFlow.value = profile
        }
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
            profileFlow.value = profile
        }
        override suspend fun switchActiveHost(profileId: String): HostProfile? = profileFlow.value
        override suspend fun removeProfile(profileId: String) {
            profileFlow.value = null
        }
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
            Result.success(requireNotNull(profileFlow.value))
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "cds_token"
        override suspend fun previewHost(baseUrl: String) = HostPreview()
        override suspend fun signOutActiveDevice() = Result.success(Unit)
    }

    private fun buildRealRetrofitApi(server: MockWebServer): AgentFlowApiService {
        val registry = ActiveHostRegistry().apply {
            update(server.url("/").toString().trimEnd('/'), "cds_token")
        }
        val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
        return NetworkModule.provideApiService(retrofit)
    }

    @Test
    fun counterexample_preRequestZero_normalApproveOne_readonly403_replay_andConcurrentRaceStayAtOne() = runTest {
        val externalOutboundSends = AtomicInteger(0)
        val serverApprovalStatus = mutableMapOf(
            "apr-1" to "pending",
            "apr-2" to "pending",
            "apr-3" to "pending",
        )
        val consumedTickets = mutableSetOf<String>()
        val ticketSeq = AtomicInteger(0)
        val forceReadonlyServer403 = AtomicReference(false)
        val json = NetworkModule.provideJson()

        val server = MockWebServer()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path.orEmpty()
                return when {
                    path.startsWith("/api/snapshot") ->
                        MockResponse().setResponseCode(200).setBody("""{"serverVersion":"0.8.0","generatedAt":"2026-12-12T12:10:00Z"}""")
                    path.startsWith("/api/bots/approvals") -> {
                        val pendingItems = serverApprovalStatus.entries
                            .filter { it.value == "pending" }
                            .joinToString(",") { (id, _) ->
                                """{"approvalId":"$id","cardId":"apr:$id","botId":"bot-1","botName":"Slack Bot","runId":"run-$id","actionId":"slack.send","actionClass":"send","descriptor":{"tool":"slack.send","actionClass":"send","target":"C_TEST"},"payloadSha256":"$validSha","policyEpoch":1,"status":"pending","createdAt":1797077379232,"expiresAt":"2026-12-12T12:24:39.232Z"}"""
                            }
                        MockResponse().setResponseCode(200).setBody("""{"approvals":[$pendingItems],"cards":[]}""")
                    }
                    path.startsWith("/api/bots/tickets/issue") -> {
                        if (forceReadonlyServer403.get()) {
                            return MockResponse().setResponseCode(403).setBody(
                                """{"error":{"code":"forbidden","message":"Read-only mobile session cannot decide approvals"}}""",
                            )
                        }
                        val body = json.parseToJsonElement(request.body.readUtf8()).jsonObject
                        val id = body["approvalId"]!!.jsonPrimitive.content
                        val action = body["action"]!!.jsonPrimitive.content
                        synchronized(serverApprovalStatus) {
                            if (serverApprovalStatus[id] != "pending") {
                                return MockResponse().setResponseCode(409).setBody(
                                    """{"error":{"code":"approval_not_pending","message":"Approval is no longer pending"}}""",
                                )
                            }
                        }
                        val tid = "tkt_${ticketSeq.incrementAndGet()}"
                        MockResponse().setResponseCode(201).setBody(
                            """{"ticket":{"ticketId":"$tid","cardId":"apr:$id","approvalId":"$id","action":"$action","payloadSha256":"$validSha","botId":"bot-1","policyEpoch":1,"channel":"mobile","deviceBinding":"dev-1","exp":1800000000000,"nonce":"0123456789abcdef0123456789abcdef","mac":"$validSha"}}""",
                        )
                    }
                    path.startsWith("/api/bots/tickets/dispatch") -> {
                        val body = json.parseToJsonElement(request.body.readUtf8()).jsonObject
                        val ticket = body["ticket"]!!.jsonObject
                        val tid = ticket["ticketId"]!!.jsonPrimitive.content
                        val id = ticket["approvalId"]!!.jsonPrimitive.content
                        val action = ticket["action"]!!.jsonPrimitive.content
                        synchronized(serverApprovalStatus) {
                            if (!consumedTickets.add(tid)) {
                                return MockResponse().setResponseCode(409).setBody(
                                    """{"error":{"code":"ticket_already_consumed","message":"Ticket already consumed"}}""",
                                )
                            }
                            if (serverApprovalStatus[id] != "pending") {
                                return MockResponse().setResponseCode(409).setBody(
                                    """{"error":{"code":"approval_not_pending","message":"Approval is no longer pending"}}""",
                                )
                            }
                            if (action == "approve") {
                                serverApprovalStatus[id] = "approved"
                                externalOutboundSends.incrementAndGet()
                                MockResponse().setResponseCode(200).setBody("""{"dispatched":true,"ok":true,"status":"approved"}""")
                            } else {
                                serverApprovalStatus[id] = "denied"
                                MockResponse().setResponseCode(200).setBody("""{"dispatched":true,"ok":true,"status":"denied"}""")
                            }
                        }
                    }
                    else -> MockResponse().setResponseCode(200).setBody("""{}""")
                }
            }
        }
        server.start()
        try {
            val api = buildRealRetrofitApi(server)
            val hostRepo = MutableHostRepo()
            val feedStore = ApprovalFeedStateStore()
            val ledger = ApprovalDispatchLedger()
            val snapshotRepo = DeskSnapshotRepositoryImpl(hostRepo, api, feedStore, ledger)
            val approvalRepo = ApprovalRepositoryImpl(hostRepo, api, FakeSigner(), ledger)

            assertEquals(0, ledger.snapshot().metrics.totalDispatchAttempts)
            assertEquals(0, ledger.snapshot().metrics.acceptedDispatches)
            assertEquals(0, externalOutboundSends.get())
            assertEquals(ApprovalLifecycleState.PENDING, ledger.stateOf("apr-1"))

            val initialSnapshot = snapshotRepo.fetchSnapshot().getOrThrow()
            assertTrue(initialSnapshot.approvalFeedState is ApprovalFeedState.Loaded)
            assertEquals(3, initialSnapshot.approvals.size)
            assertEquals(1797077379232L, initialSnapshot.approvals.first().createdAtEpochMs)
            assertEquals(1797078279232L, initialSnapshot.approvals.first().expiresAtEpochMs)
            assertEquals("slack.send → C_TEST", initialSnapshot.boardCards.first().title)

            val normalApprove = approvalRepo.resolveApproval(
                ApprovalDecision("apr-1", ApprovalScopeChoice.ONCE, cardId = "apr:apr-1", payloadSha256 = validSha, policyEpoch = 1),
            ).getOrThrow()
            assertTrue(normalApprove.accepted)
            assertEquals(1, externalOutboundSends.get())
            assertEquals(1, ledger.snapshot().metrics.totalDispatchAttempts)
            assertEquals(1, ledger.snapshot().metrics.acceptedDispatches)
            assertEquals(ApprovalLifecycleState.ACCEPTED_AWAITING_SNAPSHOT, ledger.stateOf("apr-1"))

            hostRepo.setScope(MobileScope.MOBILE_READONLY.wire)
            val clientReadonly = approvalRepo.resolveApproval(
                ApprovalDecision("apr-2", ApprovalScopeChoice.ONCE, cardId = "apr:apr-2", payloadSha256 = validSha, policyEpoch = 1),
            ).getOrThrow()
            assertFalse(clientReadonly.accepted)
            assertEquals(AfExitCode.REFUSED, clientReadonly.exitCode)
            assertEquals(1, externalOutboundSends.get())
            assertEquals(1, ledger.snapshot().metrics.totalDispatchAttempts)
            assertEquals(1, ledger.snapshot().metrics.acceptedDispatches)

            hostRepo.setScope(MobileScope.MOBILE_STANDARD.wire)
            forceReadonlyServer403.set(true)
            val serverReadonly403 = approvalRepo.resolveApproval(
                ApprovalDecision("apr-2", ApprovalScopeChoice.ONCE, cardId = "apr:apr-2", payloadSha256 = validSha, policyEpoch = 1),
            ).getOrThrow()
            assertFalse(serverReadonly403.accepted)
            assertEquals(AfExitCode.REFUSED, serverReadonly403.exitCode)
            assertTrue(serverReadonly403.detail.contains("forbidden"))
            assertEquals(1, externalOutboundSends.get())
            assertEquals(1, ledger.snapshot().metrics.totalDispatchAttempts)
            assertEquals(1, ledger.snapshot().metrics.acceptedDispatches)
            forceReadonlyServer403.set(false)

            val replayApr1 = approvalRepo.resolveApproval(
                ApprovalDecision("apr-1", ApprovalScopeChoice.ONCE, cardId = "apr:apr-1", payloadSha256 = validSha, policyEpoch = 1),
            ).getOrThrow()
            assertFalse(replayApr1.accepted)
            assertTrue(replayApr1.detail.contains("approval_not_pending"))
            assertEquals(ApprovalLifecycleState.TERMINAL_CONFLICT, ledger.stateOf("apr-1"))
            assertEquals(1, externalOutboundSends.get())
            assertEquals(1, ledger.snapshot().metrics.totalDispatchAttempts)

            val denyApr2 = approvalRepo.resolveApproval(
                ApprovalDecision("apr-2", ApprovalScopeChoice.REJECT, cardId = "apr:apr-2", payloadSha256 = validSha, policyEpoch = 1),
            ).getOrThrow()
            assertTrue(denyApr2.accepted)
            assertEquals(1, externalOutboundSends.get())
            val staleApproveApr2 = approvalRepo.resolveApproval(
                ApprovalDecision("apr-2", ApprovalScopeChoice.ONCE, cardId = "apr:apr-2", payloadSha256 = validSha, policyEpoch = 1),
            ).getOrThrow()
            assertFalse(staleApproveApr2.accepted)
            assertEquals(1, externalOutboundSends.get())
            assertEquals(2, ledger.snapshot().metrics.totalDispatchAttempts)

            val gateEntered = CompletableDeferred<Unit>()
            val releaseGate = CompletableDeferred<Unit>()
            val raceDispatches = AtomicInteger(0)
            val raceApi = object : StubApiService() {
                override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> {
                    gateEntered.complete(Unit)
                    releaseGate.await()
                    return Response.success(
                        201,
                        IssueBotTicketResponseDto(
                            ticket = SignedActionTicketDto(
                                ticketId = "tkt_race_${request.action}",
                                cardId = "apr:${request.approvalId}",
                                approvalId = request.approvalId,
                                action = request.action,
                                payloadSha256 = validSha,
                                botId = "bot-1",
                                policyEpoch = 1,
                                channel = "mobile",
                                deviceBinding = "dev-1",
                                exp = 1_800_000_000_000L,
                                nonce = "0123456789abcdef0123456789abcdef",
                                mac = validSha,
                            ),
                        ),
                    )
                }

                override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                    raceDispatches.incrementAndGet()
                    if (request.ticket.action == "approve") {
                        externalOutboundSends.incrementAndGet()
                    }
                    return Response.success(TicketDispatchResponseDto(dispatched = true, ok = true))
                }
            }
            val raceRepo = ApprovalRepositoryImpl(hostRepo, raceApi, FakeSigner(), ledger)
            val denyJob = async {
                raceRepo.resolveApproval(
                    ApprovalDecision("apr-3", ApprovalScopeChoice.REJECT, cardId = "apr:apr-3", payloadSha256 = validSha, policyEpoch = 1),
                ).getOrThrow()
            }
            gateEntered.await()
            val approveContender = async {
                raceRepo.resolveApproval(
                    ApprovalDecision("apr-3", ApprovalScopeChoice.ONCE, cardId = "apr:apr-3", payloadSha256 = validSha, policyEpoch = 1),
                ).getOrThrow()
            }
            val loser = approveContender.await()
            assertFalse(loser.accepted)
            assertEquals(AfExitCode.BUSY, loser.exitCode)
            releaseGate.complete(Unit)
            val winner = denyJob.await()
            assertTrue(winner.accepted)
            assertEquals(1, raceDispatches.get())
            assertEquals(1, externalOutboundSends.get())
            assertEquals(1, ledger.snapshot().metrics.byApprovalId["apr-3"])
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun errorStatesAreStrictlySeparatedFromAuthoritativeEmptyListOverRealRetrofit() = runTest {
        val nextApprovalResponse = AtomicReference<MockResponse>(
            MockResponse().setResponseCode(200).setBody("""{"approvals":[]}"""),
        )
        val server = MockWebServer()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path.orEmpty()
                return when {
                    path.startsWith("/api/snapshot") ->
                        MockResponse().setResponseCode(200).setBody("""{"serverVersion":"0.8.0","generatedAt":"2026-12-12T12:10:00Z"}""")
                    path.startsWith("/api/bots/approvals") -> nextApprovalResponse.get()
                    else -> MockResponse().setResponseCode(200).setBody("""{}""")
                }
            }
        }
        server.start()
        try {
            val api = buildRealRetrofitApi(server)
            val hostRepo = MutableHostRepo()
            val feedStore = ApprovalFeedStateStore()
            val ledger = ApprovalDispatchLedger()
            val repo = DeskSnapshotRepositoryImpl(hostRepo, api, feedStore, ledger)

            val empty = repo.fetchSnapshot().getOrThrow()
            assertTrue(empty.isApprovalFeedAuthoritative)
            assertEquals(ApprovalFeedState.Loaded(emptyList()), empty.approvalFeedState)
            assertEquals(ApprovalFeedState.Loaded(emptyList()), feedStore.state.value?.feedState)

            nextApprovalResponse.set(MockResponse().setResponseCode(403).setBody("""{"error":{"code":"forbidden"}}"""))
            val forbidden = repo.fetchSnapshot().getOrThrow()
            assertFalse(forbidden.isApprovalFeedAuthoritative)
            val forbiddenErr = forbidden.approvalFeedState as ApprovalFeedState.Error
            assertEquals(ApprovalReadFailureKind.FORBIDDEN, forbiddenErr.kind)
            assertEquals(403, forbiddenErr.httpStatus)

            nextApprovalResponse.set(MockResponse().setResponseCode(500).setBody("""{"error":{"code":"internal"}}"""))
            val server500 = repo.fetchSnapshot().getOrThrow()
            assertFalse(server500.isApprovalFeedAuthoritative)
            val server500Err = server500.approvalFeedState as ApprovalFeedState.Error
            assertEquals(ApprovalReadFailureKind.SERVER_ERROR, server500Err.kind)
            assertEquals(500, server500Err.httpStatus)

            nextApprovalResponse.set(MockResponse().setResponseCode(503).setBody(""))
            val server503 = repo.fetchSnapshot().getOrThrow()
            val server503Err = server503.approvalFeedState as ApprovalFeedState.Error
            assertEquals(ApprovalReadFailureKind.SERVER_ERROR, server503Err.kind)
            assertEquals(503, server503Err.httpStatus)

            for (malformed in listOf(
                "{}",
                """{"approvals":null}""",
                """{"approvals":true}""",
                """{"approvals":[{}]}""",
                """{"approvals":[{"approvalId":"a"}]}""",
                """{"approvals":[{"approvalId":"a","status":""}]}""",
                """{"approvals":[{"approvalId":"a","status":"approved"}]}""",
                """{"approvals":[{"approvalId":"a","status":"unknown"}]}""",
                """{"approvals":[{"approvalId":"","status":"pending"}]}""",
            )) {
                nextApprovalResponse.set(MockResponse().setResponseCode(200).setBody(malformed))
                val snap = repo.fetchSnapshot().getOrThrow()
                assertFalse("Expected error for payload: $malformed", snap.isApprovalFeedAuthoritative)
                val err = snap.approvalFeedState as ApprovalFeedState.Error
                assertEquals("Expected MALFORMED_RESPONSE for $malformed", ApprovalReadFailureKind.MALFORMED_RESPONSE, err.kind)
            }

            nextApprovalResponse.set(MockResponse().setResponseCode(401).setBody(""))
            assertTrue(repo.fetchSnapshot().exceptionOrNull() is UnauthorizedSessionException)

            val offlineApi = object : StubApiService() {
                override suspend fun getBotApprovals(): Response<com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto> {
                    throw IOException("network unreachable")
                }
            }
            val offlineRepo = DeskSnapshotRepositoryImpl(hostRepo, offlineApi, feedStore, ledger)
            val offline = offlineRepo.fetchSnapshot().getOrThrow()
            assertFalse(offline.isApprovalFeedAuthoritative)
            val offlineErr = offline.approvalFeedState as ApprovalFeedState.Error
            assertEquals(ApprovalReadFailureKind.OFFLINE, offlineErr.kind)
            assertEquals(offlineErr, feedStore.state.value?.feedState)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun preDispatchAttemptIsRecordedOnNetworkTimeoutAndCancellationRethrowsWithoutLockLeak() = runTest {
        val hostRepo = MutableHostRepo()
        val ledger = ApprovalDispatchLedger()
        val ticket = SignedActionTicketDto(
            ticketId = "tkt_timeout",
            cardId = "apr:apr-timeout",
            approvalId = "apr-timeout",
            action = "approve",
            payloadSha256 = validSha,
            botId = "bot-1",
            policyEpoch = 1,
            channel = "mobile",
            deviceBinding = "dev-1",
            exp = 1_800_000_000_000L,
            nonce = "0123456789abcdef0123456789abcdef",
            mac = validSha,
        )
        val timeoutApi = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.success(201, IssueBotTicketResponseDto(ticket = ticket))

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                throw SocketTimeoutException("read timed out after server received request")
            }
        }
        val repo = ApprovalRepositoryImpl(hostRepo, timeoutApi, FakeSigner(), ledger)
        val timeoutRes = repo.resolveApproval(
            ApprovalDecision("apr-timeout", ApprovalScopeChoice.ONCE, cardId = "apr:apr-timeout", payloadSha256 = validSha, policyEpoch = 1),
        )
        assertTrue(timeoutRes.isFailure)
        assertFalse(ledger.isInFlight("apr-timeout"))
        assertEquals(1, ledger.snapshot().metrics.totalDispatchAttempts)
        assertEquals(1, ledger.snapshot().metrics.byApprovalId["apr-timeout"])
        assertEquals(1, ledger.snapshot().metrics.ambiguousDispatches)
        assertEquals(0, ledger.snapshot().metrics.acceptedDispatches)
        assertEquals(ApprovalDispatchOutcomeKind.AMBIGUOUS_NETWORK_ERROR, ledger.snapshot().records.last().outcome)
        assertTrue(ledger.snapshot().records.last().dispatchedToNetwork)

        val enteredDispatch = CompletableDeferred<Unit>()
        val neverComplete = CompletableDeferred<Unit>()
        var cancelledAsExpected = false
        val cancelApi = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.success(201, IssueBotTicketResponseDto(ticket = ticket.copy(approvalId = request.approvalId)))

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                enteredDispatch.complete(Unit)
                neverComplete.await()
                return Response.success(TicketDispatchResponseDto(dispatched = true, ok = true))
            }
        }
        val cancelRepo = ApprovalRepositoryImpl(hostRepo, cancelApi, FakeSigner(), ledger)
        val job = launch {
            try {
                cancelRepo.resolveApproval(
                    ApprovalDecision("apr-cancel", ApprovalScopeChoice.ONCE, cardId = "apr:apr-cancel", payloadSha256 = validSha, policyEpoch = 1),
                )
            } catch (ce: CancellationException) {
                cancelledAsExpected = true
                throw ce
            }
        }
        enteredDispatch.await()
        assertEquals(2, ledger.snapshot().metrics.totalDispatchAttempts)
        assertEquals(ApprovalDispatchOutcomeKind.PENDING_RESPONSE, ledger.snapshot().records.last().outcome)
        job.cancel()
        job.join()
        assertTrue(cancelledAsExpected)
        assertFalse(ledger.isInFlight("apr-cancel"))
        assertEquals(2, ledger.snapshot().metrics.ambiguousDispatches)
        assertEquals("cancelled_after_dispatch", ledger.snapshot().records.last().errorCode)

        val okApi = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.success(201, IssueBotTicketResponseDto(ticket = ticket.copy(approvalId = request.approvalId)))

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> =
                Response.success(TicketDispatchResponseDto(dispatched = true, ok = true))
        }
        val retryAfterCancel = ApprovalRepositoryImpl(hostRepo, okApi, FakeSigner(), ledger)
            .resolveApproval(
                ApprovalDecision("apr-cancel", ApprovalScopeChoice.ONCE, cardId = "apr:apr-cancel", payloadSha256 = validSha, policyEpoch = 1),
            )
            .getOrThrow()
        assertTrue(retryAfterCancel.accepted)
        assertEquals(3, ledger.snapshot().metrics.totalDispatchAttempts)
        assertEquals(1, ledger.snapshot().metrics.acceptedDispatches)

        val expiredApi = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.error(409, """{"error":{"code":"approval_expired","message":"expired"}}""".toResponseBody())
        }
        val expiredOutcome = ApprovalRepositoryImpl(hostRepo, expiredApi, FakeSigner(), ledger)
            .resolveApproval(
                ApprovalDecision("apr-exp", ApprovalScopeChoice.ONCE, cardId = "apr:apr-exp", payloadSha256 = validSha, policyEpoch = 1),
            )
            .getOrThrow()
        assertFalse(expiredOutcome.accepted)
        assertEquals(ApprovalLifecycleState.TERMINAL_CONFLICT, ledger.stateOf("apr-exp"))

        val notFoundApi = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.error(404, """{"error":{"code":"approval_not_found","message":"missing"}}""".toResponseBody())
        }
        val notFoundOutcome = ApprovalRepositoryImpl(hostRepo, notFoundApi, FakeSigner(), ledger)
            .resolveApproval(
                ApprovalDecision("apr-404", ApprovalScopeChoice.ONCE, cardId = "apr:apr-404", payloadSha256 = validSha, policyEpoch = 1),
            )
            .getOrThrow()
        assertFalse(notFoundOutcome.accepted)
        assertEquals(ApprovalLifecycleState.TERMINAL_CONFLICT, ledger.stateOf("apr-404"))
    }

    @Test
    fun hostSwitchAndStaleGenerationsAndMalformedSnapshotCannotCorruptFeedStore() = runTest {
        val hostA = HostProfile(
            id = "host-a",
            displayName = "a.tail.ts.net",
            baseUrl = "https://a.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
            pairedAtEpochMs = 1_000L,
        )
        val hostB = HostProfile(
            id = "host-b",
            displayName = "b.tail.ts.net",
            baseUrl = "https://b.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
            pairedAtEpochMs = 2_000L,
        )
        val hostRepo = MutableHostRepo()
        hostRepo.setProfile(hostA)
        val feedStore = ApprovalFeedStateStore()
        val ledger = ApprovalDispatchLedger()

        val slowAStarted = CompletableDeferred<Unit>()
        val releaseSlowA = CompletableDeferred<Unit>()
        val callCount = AtomicInteger(0)
        val raceApi = object : StubApiService() {
            override suspend fun getBotApprovals(): Response<BotApprovalsResponseDto> {
                val n = callCount.incrementAndGet()
                return if (n == 1) {
                    slowAStarted.complete(Unit)
                    releaseSlowA.await()
                    Response.error(500, "".toResponseBody())
                } else {
                    Response.success(BotApprovalsResponseDto(approvals = emptyList()))
                }
            }
        }
        val repo = DeskSnapshotRepositoryImpl(hostRepo, raceApi, feedStore, ledger)
        val slowA = async { repo.fetchSnapshot() }
        slowAStarted.await()

        hostRepo.setProfile(hostB)
        val hostBResult = repo.fetchSnapshot().getOrThrow()
        assertTrue(hostBResult.isApprovalFeedAuthoritative)
        assertEquals(hostB.toSessionKey(), feedStore.state.value?.sessionKey)
        assertTrue(feedStore.state.value?.feedState is ApprovalFeedState.Loaded)

        releaseSlowA.complete(Unit)
        slowA.await()
        assertEquals(hostB.toSessionKey(), feedStore.state.value?.sessionKey)
        assertTrue(feedStore.state.value?.feedState is ApprovalFeedState.Loaded)

        val gen1 = feedStore.nextGeneration()
        val gen2 = feedStore.nextGeneration()
        feedStore.record(hostB.toSessionKey(), gen2, ApprovalFeedState.Loaded(emptyList()))
        feedStore.record(
            hostB.toSessionKey(),
            gen1,
            ApprovalFeedState.Error(ApprovalReadFailureKind.SERVER_ERROR, "stale", 500),
        )
        assertTrue(feedStore.state.value?.feedState is ApprovalFeedState.Loaded)

        val malformedSnapApi = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                throw SerializationException("bad snapshot json")
            }
        }
        val malformedRepo = DeskSnapshotRepositoryImpl(hostRepo, malformedSnapApi, feedStore, ledger)
        assertTrue(malformedRepo.fetchSnapshot().isFailure)
        val malformedState = feedStore.state.value?.feedState as ApprovalFeedState.Error
        assertEquals(ApprovalReadFailureKind.MALFORMED_RESPONSE, malformedState.kind)

        val emptySnapBodyApi = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> = Response.success(null)
        }
        val emptyBodyRepo = DeskSnapshotRepositoryImpl(hostRepo, emptySnapBodyApi, feedStore, ledger)
        assertTrue(emptyBodyRepo.fetchSnapshot().isFailure)
        val emptyBodyState = feedStore.state.value?.feedState as ApprovalFeedState.Error
        assertEquals(ApprovalReadFailureKind.MALFORMED_RESPONSE, emptyBodyState.kind)
    }

    @Test
    fun hostSwitchResetIsolatesLedgerFromInFlightCompletionAndExceptionOfPreviousHost() = runTest {
        val hostA = HostProfile(
            id = "host-a",
            displayName = "a.tail.ts.net",
            baseUrl = "https://a.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
            pairedAtEpochMs = 1_000L,
        )
        val hostB = HostProfile(
            id = "host-b",
            displayName = "b.tail.ts.net",
            baseUrl = "https://b.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
            pairedAtEpochMs = 2_000L,
        )
        val hostRepo = MutableHostRepo()
        hostRepo.setProfile(hostA)
        val ledger = ApprovalDispatchLedger()

        val dispatchEntered = CompletableDeferred<Unit>()
        val releaseDispatch = CompletableDeferred<Unit>()
        val ticketA = SignedActionTicketDto(
            ticketId = "tkt_host_a",
            cardId = "apr:apr-host-a",
            approvalId = "apr-host-a",
            action = "approve",
            payloadSha256 = validSha,
            botId = "bot-a",
            policyEpoch = 1,
            channel = "mobile",
            deviceBinding = "dev-a",
            exp = 1_800_000_000_000L,
            nonce = "0123456789abcdef0123456789abcdef",
            mac = validSha,
        )
        val api = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.success(201, IssueBotTicketResponseDto(ticket = ticketA.copy(approvalId = request.approvalId)))

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                if (request.ticket.approvalId.startsWith("apr-host-a")) {
                    dispatchEntered.complete(Unit)
                    releaseDispatch.await()
                }
                return Response.success(TicketDispatchResponseDto(dispatched = true, ok = true))
            }
        }
        val repo = ApprovalRepositoryImpl(hostRepo, api, FakeSigner(), ledger)

        val hostAFlight = async {
            repo.resolveApproval(
                ApprovalDecision("apr-host-a", ApprovalScopeChoice.ONCE, cardId = "apr:apr-host-a", payloadSha256 = validSha, policyEpoch = 1),
            )
        }
        dispatchEntered.await()
        assertEquals(1, ledger.snapshot().metrics.totalDispatchAttempts)

        hostRepo.setProfile(hostB)
        ledger.reset()
        assertEquals(0, ledger.snapshot().metrics.totalDispatchAttempts)
        assertEquals(0, ledger.snapshot().metrics.acceptedDispatches)

        releaseDispatch.complete(Unit)
        hostAFlight.await()

        val afterHostAComplete = ledger.snapshot()
        assertEquals(0, afterHostAComplete.metrics.totalDispatchAttempts)
        assertEquals(0, afterHostAComplete.metrics.acceptedDispatches)
        assertEquals(0, afterHostAComplete.metrics.failedDispatches)
        assertEquals(0, afterHostAComplete.metrics.ambiguousDispatches)
        assertTrue(afterHostAComplete.states.isEmpty())
        assertTrue(afterHostAComplete.records.isEmpty())

        val hostBApprove = repo.resolveApproval(
            ApprovalDecision("apr-host-b", ApprovalScopeChoice.ONCE, cardId = "apr:apr-host-b", payloadSha256 = validSha, policyEpoch = 1),
        ).getOrThrow()
        assertTrue(hostBApprove.accepted)
        assertEquals(1, ledger.snapshot().metrics.totalDispatchAttempts)
        assertEquals(1, ledger.snapshot().metrics.acceptedDispatches)
        assertEquals(ApprovalLifecycleState.ACCEPTED_AWAITING_SNAPSHOT, ledger.stateOf("apr-host-b"))

        val errEntered = CompletableDeferred<Unit>()
        val releaseErr = CompletableDeferred<Unit>()
        val errApi = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.success(201, IssueBotTicketResponseDto(ticket = ticketA.copy(approvalId = request.approvalId)))

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                errEntered.complete(Unit)
                releaseErr.await()
                throw SocketTimeoutException("host B timed out after switching back to A")
            }
        }
        val errRepo = ApprovalRepositoryImpl(hostRepo, errApi, FakeSigner(), ledger)
        val errFlight = async {
            errRepo.resolveApproval(
                ApprovalDecision("apr-host-b-err", ApprovalScopeChoice.ONCE, cardId = "apr:apr-host-b-err", payloadSha256 = validSha, policyEpoch = 1),
            )
        }
        errEntered.await()
        hostRepo.setProfile(hostA)
        ledger.reset()
        releaseErr.complete(Unit)
        assertTrue(errFlight.await().isFailure)

        val afterErrOnOldGen = ledger.snapshot()
        assertEquals(0, afterErrOnOldGen.metrics.totalDispatchAttempts)
        assertEquals(0, afterErrOnOldGen.metrics.ambiguousDispatches)
        assertEquals(0, afterErrOnOldGen.metrics.acceptedDispatches)
        assertTrue(afterErrOnOldGen.states.isEmpty())
        assertTrue(afterErrOnOldGen.records.isEmpty())

        val issueEntered = CompletableDeferred<Unit>()
        val releaseIssue = CompletableDeferred<Unit>()
        var dispatchCallsAfterSwitch = 0
        val preDispatchSwitchApi = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> {
                issueEntered.complete(Unit)
                releaseIssue.await()
                return Response.success(201, IssueBotTicketResponseDto(ticket = ticketA.copy(approvalId = request.approvalId)))
            }

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                dispatchCallsAfterSwitch++
                return Response.success(TicketDispatchResponseDto(dispatched = true, ok = true))
            }
        }
        val switchRepo = ApprovalRepositoryImpl(hostRepo, preDispatchSwitchApi, FakeSigner(), ledger)
        val preSwitchFlight = async {
            switchRepo.resolveApproval(
                ApprovalDecision("apr-pre-switch", ApprovalScopeChoice.ONCE, cardId = "apr:apr-pre-switch", payloadSha256 = validSha, policyEpoch = 1),
            ).getOrThrow()
        }
        issueEntered.await()
        hostRepo.setProfile(hostB)
        ledger.reset()
        releaseIssue.complete(Unit)
        val switchedOutcome = preSwitchFlight.await()
        assertFalse(switchedOutcome.accepted)
        assertEquals(0, dispatchCallsAfterSwitch)
        assertEquals(0, ledger.snapshot().metrics.totalDispatchAttempts)
        assertTrue(ledger.snapshot().states.isEmpty())

        val returnHostBDeny = repo.resolveApproval(
            ApprovalDecision("apr-host-b-deny", ApprovalScopeChoice.REJECT, cardId = "apr:apr-host-b-deny", payloadSha256 = validSha, policyEpoch = 1),
        ).getOrThrow()
        assertTrue(returnHostBDeny.accepted)
        assertEquals(1, ledger.snapshot().metrics.totalDispatchAttempts)
        assertEquals(1, ledger.snapshot().metrics.acceptedDispatches)
        assertEquals(ApprovalLifecycleState.ACCEPTED_AWAITING_SNAPSHOT, ledger.stateOf("apr-host-b-deny"))

        val cancelEntered = CompletableDeferred<Unit>()
        val cancelHold = CompletableDeferred<Unit>()
        val cancelApi = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.success(201, IssueBotTicketResponseDto(ticket = ticketA.copy(approvalId = request.approvalId)))

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                cancelEntered.complete(Unit)
                cancelHold.await()
                return Response.success(TicketDispatchResponseDto(dispatched = true, ok = true))
            }
        }
        val cancelRepo = ApprovalRepositoryImpl(hostRepo, cancelApi, FakeSigner(), ledger)
        val cancelJob = launch {
            cancelRepo.resolveApproval(
                ApprovalDecision("apr-same-id", ApprovalScopeChoice.ONCE, cardId = "apr:apr-same-id", payloadSha256 = validSha, policyEpoch = 1),
            )
        }
        cancelEntered.await()
        hostRepo.setProfile(hostA)
        ledger.reset()
        val newGen = ledger.tryBeginFlightForGeneration("apr-same-id")
        assertNotNull(newGen)
        cancelJob.cancel()
        cancelJob.join()

        assertTrue(ledger.isInFlight("apr-same-id"))
        assertEquals(0, ledger.snapshot().metrics.totalDispatchAttempts)
        assertEquals(0, ledger.snapshot().metrics.ambiguousDispatches)
        assertEquals(ApprovalLifecycleState.DISPATCHING, ledger.stateOf("apr-same-id"))
        ledger.releaseFlightOnException("apr-same-id", newGen)
    }
}
