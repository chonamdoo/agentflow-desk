package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.api.OutboundSendApi
import com.agentflow.mobile.core.network.api.createOutboundSendApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.approval.ApproveOutboundSendUseCase
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import java.net.InetAddress
import java.net.SocketTimeoutException
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
import okhttp3.RequestBody
import okhttp3.ResponseBody
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import retrofit2.Response

class OutboundSendRepositoryTest {
    private val sha = "a".repeat(64)
    private val preview = """{"connectorId":"team-chat","kind":"acme_chat","accountLabel":"회사 계정",""" +
        """"recipientsOrTarget":["C_TEAM"],"bodyPreview":"배포가 끝났어요","payloadSha256":"$sha",""" +
        """"futureFlag":true,"ratio":1.10,"bigId":900719925474099312345,"exp":1E+2,"nested":{"keep":[1,2.50,null]}}"""
    private val executeBody = """{"approvalId":"send-1","botId":"bot-1","runId":"run-1","policyEpoch":3,""" +
        """"preview":$preview,"requestAgainOnFailure":true}"""
    private val sentBody = """{"ok":true,"approvalId":"send-1","deliveredAt":"2026-12-23T03:40:12.120Z"}"""

    private val server = MockWebServer()
    private val calls = CopyOnWriteArrayList<Pair<String, String>>()
    private val sends = CopyOnWriteArrayList<MockResponse>()
    private var approvals = approvalsBody("pending")
    private var issue = json(201, """{"ticket":${ticket()}}""")
    private var dispatch = json(200, """{"dispatched":true,"ok":true}""")

    @Before
    fun start() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path.orEmpty()
                if (request.method == "POST") calls += path to request.body.readUtf8()
                return when {
                    path == "/api/bots/approvals" -> approvals
                    path == "/api/bots/tickets/issue" -> issue
                    path == "/api/bots/tickets/dispatch" -> dispatch
                    path.endsWith("/send-execute") -> sends.removeAt(0)
                    else -> json(200, "{}")
                }
            }
        }
        server.start(InetAddress.getByName("127.0.0.1"), 0)
    }

    @After
    fun stop() = server.shutdown()

    private fun json(code: Int, body: String) = MockResponse().setResponseCode(code)
        .setHeader("Content-Type", "application/json").setHeader("Connection", "close").setBody(body)

    private fun ticket() = """{"ticketId":"tkt-1","cardId":"card-1","approvalId":"send-1","action":"approve",""" +
        """"payloadSha256":"$sha","botId":"bot-1","policyEpoch":3,"channel":"mobile","deviceBinding":"d","exp":1,"nonce":"n","mac":"m"}"""

    private fun card(status: String) = """{"approvalId":"send-1","cardId":"card-1","botId":"bot-1","botName":"알림 봇","runId":"run-1",""" +
        """"actionId":"connector.send","actionClass":"send","payloadSha256":"$sha","policyEpoch":3,"status":"$status","sendPreview":$preview}"""

    private fun approvalsBody(status: String) = json(
        200,
        """{"approvals":[${if (status == "pending") card(status) else ""}],"cards":[${card(status)}]}""",
    )

    private inner class Device(scope: String = MobileScope.MOBILE_STANDARD.wire) {
        val host = HostProfile(
            id = "desk",
            displayName = "desk",
            baseUrl = "http://127.0.0.1:${server.port}",
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = scope,
            isActive = true,
        )
        val hosts = FakeHostRepository().apply { activeProfile.value = host }
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs) }
        private val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        private val retrofit = NetworkModule.provideRetrofit(http, NetworkModule.provideJson())
        private val api = NetworkModule.provideApiService(retrofit)
        val sender = OutboundSendRepositoryImpl(hosts, registry, createOutboundSendApi(retrofit, http))
        private val approve = ApproveOutboundSendUseCase(ResolveApprovalUseCase(ApprovalRepositoryImpl(hosts, api, FakeSigner())), sender)
        var approvedAt: Int? = null

        fun item(): BotApprovalItem = runBlocking {
            DeskSnapshotRepositoryImpl(hosts, api).fetchSnapshot().getOrThrow().approvals.single()
        }

        fun send(item: BotApprovalItem, needsApproval: Boolean = true): OutboundSendResult = runBlocking {
            val decision = ApprovalDecision(
                approvalId = item.approvalId,
                scope = ApprovalScopeChoice.ONCE,
                payloadSha256 = item.descriptor.payloadSha256,
                policyEpoch = item.descriptor.policyEpoch,
            )
            approve(host, item, decision.takeIf { needsApproval }) { approvedAt = calls.size }
        }
    }

    private fun paths() = calls.map { it.first }
    private fun sendBodies() = calls.filter { it.first.endsWith("/send-execute") }.map { it.second }

    private fun answer(code: Int, body: String): OutboundSendResult {
        calls.clear()
        sends += json(code, body)
        val device = Device()
        return device.send(device.item(), needsApproval = false).also { assertEquals(1, sendBodies().size) }
    }

    @Test
    fun approvingIssuesDispatchesAndSendsOnceWithTheOriginalPreview() {
        sends += json(200, sentBody)
        val device = Device()
        val item = device.item()
        assertFalse(item.awaitingSend)
        assertEquals("acme_chat", item.sendPreview?.channelLabelKo)

        assertEquals(OutboundSendResult.Sent("2026-12-23T03:40:12.120Z"), device.send(item))
        assertEquals(
            listOf("/api/bots/tickets/issue", "/api/bots/tickets/dispatch", "/api/connectors/team-chat/send-execute"),
            paths(),
        )
        assertEquals(2, device.approvedAt)
        assertEquals(listOf(executeBody), sendBodies())
    }

    @Test
    fun anAlreadyApprovedRequestGoesOnToTheSend() {
        issue = json(409, """{"error":{"code":"approval_not_pending","message":"Bot approval is already approved"}}""")
        sends += json(200, sentBody)
        val device = Device()
        val item = device.item()
        approvals = approvalsBody("approved")
        assertTrue(device.send(item) is OutboundSendResult.Sent)
        assertEquals(listOf("/api/bots/tickets/issue", "/api/connectors/team-chat/send-execute"), paths())
    }

    @Test
    fun aRequestThatWasRefusedElsewhereNeverReachesTheSend() {
        issue = json(409, """{"error":{"code":"approval_not_pending","message":"Bot approval is already denied"}}""")
        val device = Device()
        val item = device.item()
        approvals = json(200, """{"approvals":[],"cards":[]}""")
        val result = device.send(item)
        assertEquals("approval_not_pending", (result as OutboundSendResult.ApprovalRefused).outcome.errorCode)
        assertNull(device.approvedAt)
        assertTrue(sendBodies().isEmpty())
    }

    @Test
    fun aListThatCannotBeReadAgainNeverSends() {
        issue = json(409, """{"error":{"code":"approval_not_pending","message":"Bot approval is already approved"}}""")
        val device = Device()
        val item = device.item()
        approvals = json(500, "{}")
        assertTrue(device.send(item) is OutboundSendResult.Refused)
        assertNull(device.approvedAt)
        assertTrue(sendBodies().isEmpty())
    }

    @Test
    fun aRefusalAfterALostAnswerDoesNotSayItWasNotSent() {
        sends += MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST)
        sends += json(403, """{"error":{"code":"forbidden","message":"Forbidden"}}""")
        val device = Device()
        assertEquals(OutboundSendResult.Unanswered, device.send(device.item()))
        assertEquals(listOf(executeBody, executeBody), sendBodies())
    }

    @Test
    fun aCardThatIsApprovedButUnsentOnlyCallsTheSend() {
        approvals = approvalsBody("approved")
        sends += json(200, sentBody)
        val device = Device()
        val item = device.item()
        assertTrue(item.awaitingSend)
        assertTrue(device.send(item, needsApproval = false) is OutboundSendResult.Sent)
        assertEquals(listOf("/api/connectors/team-chat/send-execute"), paths())
        assertEquals(listOf(executeBody), sendBodies())
    }

    @Test
    fun aRefusedApprovalNeverReachesTheSend() {
        dispatch = json(409, """{"error":{"code":"approval_expired","message":"expired"}}""")
        val device = Device()
        val result = device.send(device.item())
        assertEquals("approval_expired", (result as OutboundSendResult.ApprovalRefused).outcome.errorCode)
        assertNull(device.approvedAt)
        assertTrue(sendBodies().isEmpty())
    }

    @Test
    fun aDroppedApprovalIsNotSentAndDoesNotClaimToBe() {
        dispatch = MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST)
        val device = Device()
        val result = device.send(device.item())
        assertTrue("$result", result is OutboundSendResult.Refused)
        assertNull(device.approvedAt)
        assertTrue(sendBodies().isEmpty())
    }

    @Test
    fun aDroppedSendIsAskedAgainWithTheSameBodyAndReportsTheFirstResult() {
        sends += MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST)
        sends += json(
            409,
            """{"error":{"code":"approval_already_consumed","message":"closed"},"delivery":{"state":"sent","deliveredAt":"2026-12-23T03:40:12.120Z"}}""",
        )
        val device = Device()
        assertEquals(OutboundSendResult.Sent("2026-12-23T03:40:12.120Z"), device.send(device.item()))
        assertEquals(listOf(executeBody, executeBody), sendBodies())
    }

    @Test
    fun aConnectionThatStaysDownIsUnansweredNotSentAndNotFailed() {
        repeat(2) { sends += MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST) }
        val device = Device()
        assertEquals(OutboundSendResult.Unanswered, device.send(device.item()))
        assertEquals(listOf(executeBody, executeBody), sendBodies())
    }

    @Test
    fun runningOutOfTimeIsUnansweredAfterOneRequest() {
        val device = Device()
        var requests = 0
        val slow = object : OutboundSendApi {
            override suspend fun execute(connectorId: String, body: RequestBody, host: HostBinding): Response<ResponseBody> {
                requests++
                throw SocketTimeoutException("timeout")
            }

            override suspend fun approvals(host: HostBinding): Response<BotApprovalsResponseDto> =
                error("Unexpected read")
        }
        val result = runBlocking { OutboundSendRepositoryImpl(device.hosts, device.registry, slow).send(device.host, device.item()) }
        assertEquals(OutboundSendResult.Unanswered, result)
        assertEquals(1, requests)
    }

    @Test
    fun onlyTheSendWaitsLongerThanAMinuteForItsAnswer() {
        val waits = mutableMapOf<String, Int>()
        val device = Device()
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(device.registry)).newBuilder()
            .addInterceptor { chain ->
                waits[chain.request().url.encodedPath] = chain.readTimeoutMillis()
                chain.proceed(chain.request())
            }
            .build()
        val retrofit = NetworkModule.provideRetrofit(http, NetworkModule.provideJson())
        sends += json(200, sentBody)
        val item = device.item()
        runBlocking {
            NetworkModule.provideApiService(retrofit).getBots()
            OutboundSendRepositoryImpl(device.hosts, device.registry, createOutboundSendApi(retrofit, http)).send(device.host, item)
        }
        assertEquals(TimeUnit.MINUTES.toMillis(5).toInt(), waits["/api/connectors/team-chat/send-execute"])
        assertEquals(TimeUnit.SECONDS.toMillis(60).toInt(), waits["/api/bots"])
    }

    @Test
    fun theDeliveryStateDecidesWhateverTheCodeIs() {
        assertEquals(
            OutboundSendResult.NotSent("slack API error: channel_not_found", "send-2"),
            answer(
                502,
                """{"error":{"code":"delivery_failed","message":"slack API error: channel_not_found"},"delivery":{"state":"not_sent","reasonCode":"channel_not_found","reason":"slack API error: channel_not_found","retryApprovalId":"send-2"}}""",
            ),
        )
        assertEquals(
            OutboundSendResult.NotSent("container was not published"),
            answer(502, """{"error":{"code":"upstream_disconnected","message":"container was not published"},"delivery":{"state":"not_sent"}}"""),
        )
        listOf(
            502 to """{"error":{"code":"upstream_timeout","message":"timed out"},"delivery":{"state":"unknown","reasonCode":"upstream_timeout"}}""",
            502 to """{"error":{"code":"delivery_failed","message":"no post id"},"delivery":{"state":"unknown","reasonCode":"threads_post_id_missing"}}""",
            409 to """{"error":{"code":"approval_already_consumed","message":"closed"},"delivery":{"state":"unknown","reasonCode":"result_not_recorded"}}""",
            200 to """{"ok":true,"delivery":{"state":"never_seen_state"}}""",
        ).forEach { (code, body) ->
            assertTrue(body, answer(code, body) is OutboundSendResult.Unknown)
        }
    }

    private fun askedAgain(delivery: String?) = answer(
        409,
        """{"error":{"code":"approval_already_consumed","message":"Outbound send approval has already been executed or closed"}""" +
            delivery?.let { ""","delivery":$it""" }.orEmpty() + "}",
    )

    @Test
    fun askingAgainShowsTheFirstResultInsteadOfAClosedApproval() {
        assertEquals(
            OutboundSendResult.Sent("2026-12-23T03:40:12.120Z"),
            askedAgain("""{"state":"sent","effectId":"eff-1","deliveredAt":"2026-12-23T03:40:12.120Z"}"""),
        )
        assertEquals(
            OutboundSendResult.NotSent("slack API error: channel_not_found", "send-2"),
            askedAgain(
                """{"state":"not_sent","reasonCode":"channel_not_found","reason":"slack API error: channel_not_found","retryApprovalId":"send-2"}""",
            ),
        )
        assertEquals(
            OutboundSendResult.Unknown("보내기를 시작했지만 결과가 기록되지 않았습니다."),
            askedAgain("""{"state":"unknown","reasonCode":"result_not_recorded","reason":"Sending started, but its result was never recorded"}"""),
        )
        assertEquals(
            OutboundSendResult.NotSent("보내기 직전에 보낼 수 없게 되어 보내지 않았습니다."),
            askedAgain("""{"state":"not_sent","reasonCode":"gate_closed_before_dispatch"}"""),
        )
        assertEquals(
            OutboundSendResult.NotSent("이미 끝났거나 거절된 요청이라 보내기를 시작하지 않았습니다."),
            askedAgain(null),
        )
    }

    @Test
    fun aClosedApprovalReasonCodeIsShownInKorean() {
        assertEquals(
            OutboundSendResult.NotSent("이미 끝났거나 거절된 요청이라 보내기를 시작하지 않았습니다."),
            askedAgain("""{"state":"not_sent","reasonCode":"approval_closed","reason":"Approval closed before sending"}"""),
        )
    }

    @Test
    fun anExpiredApprovalAsksForANewRequestInsteadOfAnotherTry() {
        assertEquals(
            OutboundSendResult.NotSent("유효 시간이 지나 보내지 않았습니다. 새 요청이 필요해요."),
            answer(409, """{"error":{"code":"approval_expired","message":"Approval has expired"}}"""),
        )
    }

    @Test
    fun anEmergencyStopRightAfterTheStartIsNotSentAndHasNoNewCard() {
        val stopped = """"error":{"code":"estop_active","message":"Emergency stop is active"}"""
        val reason = "전체 봇 멈춤이 켜져 있어 보내지 않았습니다."
        assertEquals(
            OutboundSendResult.NotSent(reason),
            answer(409, """{$stopped,"delivery":{"state":"not_sent","reasonCode":"gate_closed_before_dispatch"}}"""),
        )
        assertEquals(OutboundSendResult.Refused(reason), answer(409, "{$stopped}"))
    }

    @Test
    fun aMessengerThatDoesNotConfirmIsUnknown() {
        assertEquals(
            OutboundSendResult.Unknown("telegram did not confirm the message"),
            answer(
                502,
                """{"error":{"code":"delivery_failed","message":"telegram did not confirm the message"},"delivery":{"state":"unknown","reasonCode":"upstream_unconfirmed","reason":"telegram did not confirm the message"}}""",
            ),
        )
    }

    @Test
    fun answersWithoutADeliveryAreReadFromTheCode() {
        listOf("delivery_failed" to 502, "upstream_timeout" to 502, "internal_error" to 500)
            .forEach { (code, status) ->
                assertEquals(code, OutboundSendResult.Unanswered, answer(status, """{"error":{"code":"$code","message":"m"}}"""))
            }
        assertEquals(OutboundSendResult.Unanswered, answer(502, ""))
        listOf("upstream_resolve_failed", "ssrf_blocked", "egress_denied").forEach { code ->
            assertNull((answer(502, """{"error":{"code":"$code","message":"m"}}""") as OutboundSendResult.NotSent).retryApprovalId)
        }
        assertTrue(answer(200, "{}") is OutboundSendResult.Unknown)
        assertTrue(answer(200, "not json") is OutboundSendResult.Unknown)
        assertEquals(
            OutboundSendResult.Refused("The room is closed (never_seen_code)"),
            answer(409, """{"error":{"code":"never_seen_code","message":"The room is closed"}}"""),
        )
        assertEquals(
            OutboundSendResult.Refused("봇이 멈춰 있어 보내지 않았습니다."),
            answer(409, """{"error":{"code":"bot_not_active","message":"Bot is not active"}}"""),
        )
        assertEquals(
            OutboundSendResult.Refused("서버가 까닭을 알려 주지 않았어요 (HTTP 404)"),
            answer(404, "<html>"),
        )
    }

    @Test
    fun anotherProjectsBotAndTodaysServerBothSayWhy() {
        val missing = answer(404, """{"error":{"code":"approval_not_found","message":"Bot approval not found"}}""") as OutboundSendResult.Refused
        val closed = answer(403, """{"error":{"code":"forbidden","message":"This endpoint is not permitted for this mobile session."}}""")
            as OutboundSendResult.Refused
        assertTrue(missing.reason, missing.reason.isNotBlank() && missing.reason != "approval_not_found")
        assertTrue(closed.reason, closed.reason.contains("권한"))
    }

    @Test
    fun aViewOnlyPhoneIsRefusedBeforeAnyRequest() {
        val device = Device(MobileScope.MOBILE_READONLY.wire)
        val result = device.send(device.item(), needsApproval = false)
        assertTrue((result as OutboundSendResult.Refused).reason.isNotBlank())
        assertTrue(calls.isEmpty())
    }

    @Test
    fun switchingComputersStopsTheSend() {
        val device = Device()
        val item = device.item()
        device.registry.update("http://127.0.0.1:1", "other", "other", 9L)
        assertTrue(device.send(item, needsApproval = false) is OutboundSendResult.Refused)
        assertTrue(sendBodies().isEmpty())
    }
}
