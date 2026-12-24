package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BusyInterval
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PendingDeviceQueryRequest
import com.agentflow.mobile.core.model.PersonalActionKind
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.PersonalActionSummaryModel
import com.agentflow.mobile.core.model.PersonalContactField
import com.agentflow.mobile.core.model.PersonalDeviceScope
import com.agentflow.mobile.core.model.PersonalQueryKind
import com.agentflow.mobile.core.model.SelectedContactShare
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.repository.PersonalAssistResult
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PersonalAssistRepositoryImplTest {

    private fun buildRepo(
        server: MockWebServer,
        scope: String,
    ): Pair<PersonalAssistRepositoryImpl, ActiveHostRegistry> {
        val baseUrl = server.url("/").toString().trimEnd('/')
        val profile = HostProfile(
            id = "host-1",
            displayName = "desk.local",
            baseUrl = baseUrl,
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = scope,
            isActive = true,
        )
        val hosts = FakeHostRepository().apply {
            activeProfile.value = profile
        }
        val registry = ActiveHostRegistry()
        registry.update(profile.baseUrl, "cds_test_token", profile.id, profile.pairedAtEpochMs)
        val retrofit = NetworkModule.provideRetrofit(OkHttpClient(), NetworkModule.provideJson())
            .newBuilder()
            .baseUrl(server.url("/"))
            .build()
        val api = NetworkModule.providePersonalAssistApi(retrofit)
        return PersonalAssistRepositoryImpl(hosts, registry, SessionExpiry(), api) to registry
    }

    private fun sampleAction(
        state: String = "pending_approval",
        approvedAt: Long? = null,
        sha: String = "sha-v1",
        permVer: Long = 2L,
    ) = PersonalActionSummaryModel(
        actionId = "act-1",
        approvalId = "apr-1",
        owner = "owner-1",
        deviceScope = "any_owner_device",
        botId = "bot-pa",
        conversationId = "conv-1",
        connectionId = "conn-1",
        connectorId = "ext-1",
        serviceKind = "gmail",
        accountId = "alice@example.com",
        actionKind = PersonalActionKind.MAIL_SEND,
        rawState = state,
        effectiveState = PersonalActionState.resolve(state, approvedAt),
        canonicalPayloadSha256 = sha,
        effectFingerprint = "fp-1",
        effectId = "eff-1",
        permissionVersion = permVer,
        policyEpoch = 1L,
        expiresAtEpochMs = 1900000000000L,
        confirmRepeat = false,
        targetRef = "bob@example.com",
        previewSummary = "받는 사람: bob@example.com",
        approvedAt = approvedAt,
        approvedBy = null,
        approvedDevice = null,
        completedAt = null,
        outcomeCode = null,
        externalRef = null,
        createdAt = 1800000000000L,
        updatedAt = 1800000000000L,
    )

    @Test
    fun readOnlyScopeSendsZeroSharesAndZeroApprovals() = runBlocking {
        MockWebServer().use { server ->
            val recordedPaths = CopyOnWriteArrayList<String>()
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    recordedPaths += "${request.method} ${request.path}"
                    return MockResponse().setResponseCode(200).setBody("{}")
                }
            }
            val (repo, _) = buildRepo(server, MobileScope.MOBILE_READONLY.wire)

            val presenceRes = repo.updateDevicePresence(true, listOf(PersonalQueryKind.CALENDAR_BUSY))
            assertTrue(presenceRes is PersonalAssistResult.Forbidden)

            val req = PendingDeviceQueryRequest(
                requestId = "req-1",
                deviceId = "dev-1",
                botId = "bot-pa",
                conversationId = "conv-1",
                queryKind = PersonalQueryKind.CALENDAR_BUSY,
                scope = PersonalDeviceScope.CalendarBusy(
                    timeZone = "Asia/Seoul",
                    startIso = "2026-12-20T09:00:00+09:00",
                    endIso = "2026-12-20T18:00:00+09:00",
                ),
                expiresAtIso = "2026-12-20T12:00:00Z",
                permissionVersion = 1L,
            )
            val respondRes = repo.respondToDeviceQuery(
                request = req,
                accepted = true,
                busyIntervals = listOf(BusyInterval("2026-12-20T01:00:00Z", "2026-12-20T02:00:00Z")),
            )
            assertTrue(respondRes is PersonalAssistResult.Forbidden)

            val approveRes = repo.approvePersonalAction(sampleAction())
            assertTrue(approveRes is PersonalAssistResult.Forbidden)

            val rejectRes = repo.rejectPersonalAction("act-1", "no")
            assertTrue(rejectRes is PersonalAssistResult.Forbidden)

            assertEquals(0, recordedPaths.size)
        }
    }

    @Test
    fun contactRespondTransmitsOnlyAllowedFieldsOfSelectedContact() = runBlocking {
        MockWebServer().use { server ->
            val capturedBodies = CopyOnWriteArrayList<String>()
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    capturedBodies += request.body.readUtf8()
                    return MockResponse().setBody("""{"recorded":true,"requestId":"req-c1","status":"accepted"}""")
                }
            }
            val (repo, _) = buildRepo(server, MobileScope.MOBILE_STANDARD.wire)
            val req = PendingDeviceQueryRequest(
                requestId = "req-c1",
                deviceId = "dev-1",
                botId = "bot-pa",
                conversationId = "conv-1",
                queryKind = PersonalQueryKind.CONTACT_SELECTED,
                scope = PersonalDeviceScope.ContactSelected(
                    allowedFields = listOf(PersonalContactField.DISPLAY_NAME, PersonalContactField.PHONE),
                ),
                expiresAtIso = "2026-12-20T12:00:00Z",
                permissionVersion = 2L,
            )
            val res = repo.respondToDeviceQuery(
                request = req,
                accepted = true,
                selectedContact = SelectedContactShare(
                    fields = mapOf(
                        PersonalContactField.DISPLAY_NAME to "홍길동",
                        PersonalContactField.PHONE to "010-1234-5678",
                        PersonalContactField.EMAIL to "secret@example.com",
                        PersonalContactField.ORGANIZATION to "비공개조직",
                    ),
                ),
            )
            assertTrue(res is PersonalAssistResult.Success)
            assertEquals(1, capturedBodies.size)
            val root = Json.parseToJsonElement(capturedBodies[0]).jsonObject
            val contact = root["payload"]!!.jsonObject["contact"]!!.jsonObject
            assertEquals(setOf("displayName", "phone"), contact.keys)
            assertEquals("홍길동", contact["displayName"]!!.jsonPrimitive.content)
            assertEquals("010-1234-5678", contact["phone"]!!.jsonPrimitive.content)
            assertFalse(capturedBodies[0].contains("secret@example.com"))
            assertFalse(capturedBodies[0].contains("비공개조직"))

            val denied = repo.respondToDeviceQuery(request = req, accepted = false)
            assertTrue(denied is PersonalAssistResult.Success)
            val deniedJson = Json.parseToJsonElement(capturedBodies[1]).jsonObject
            assertEquals("denied", deniedJson["decision"]!!.jsonPrimitive.content)
            assertFalse(deniedJson.containsKey("payload"))
        }
    }

    @Test
    fun calendarRespondTransmitsOnlyBusyIntervalsWithZeroTitles() = runBlocking {
        MockWebServer().use { server ->
            val capturedBodies = CopyOnWriteArrayList<String>()
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    capturedBodies += request.body.readUtf8()
                    return MockResponse().setBody("""{"recorded":true,"requestId":"req-cal","status":"accepted"}""")
                }
            }
            val (repo, _) = buildRepo(server, MobileScope.MOBILE_STANDARD.wire)
            val req = PendingDeviceQueryRequest(
                requestId = "req-cal",
                deviceId = "dev-1",
                botId = "bot-pa",
                conversationId = "conv-1",
                queryKind = PersonalQueryKind.CALENDAR_BUSY,
                scope = PersonalDeviceScope.CalendarBusy(
                    timeZone = "Asia/Seoul",
                    startIso = "2026-12-20T09:00:00+09:00",
                    endIso = "2026-12-20T18:00:00+09:00",
                ),
                expiresAtIso = "2026-12-20T12:00:00Z",
                permissionVersion = 2L,
            )
            val res = repo.respondToDeviceQuery(
                request = req,
                accepted = true,
                busyIntervals = listOf(BusyInterval("2026-12-20T01:00:00Z", "2026-12-20T02:00:00Z")),
            )
            assertTrue(res is PersonalAssistResult.Success)
            val root = Json.parseToJsonElement(capturedBodies[0]).jsonObject
            val busy = root["payload"]!!.jsonObject["busy"]!!.jsonArray
            assertEquals(1, busy.size)
            assertEquals(setOf("start", "end"), busy[0].jsonObject.keys)
        }
    }

    @Test
    fun twoDeviceConvergenceRefetchesBeforeApproveAndSkipsDuplicatePost() = runBlocking {
        MockWebServer().use { server ->
            val paths = CopyOnWriteArrayList<String>()
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    val path = request.path.orEmpty()
                    paths += "${request.method} $path"
                    return when {
                        path == "/api/snapshot" -> MockResponse().setBody(
                            """{"hostMode":"normal","capabilities":{"schema":1,"items":{"personal_assist.action":{"state":"available"}}}}""",
                        )
                        path == "/api/bots/status" -> MockResponse().setBody("""{"estop":false}""")
                        path == "/api/personal-connections/actions/act-1" -> MockResponse().setBody(
                            """
                            {
                              "action": {
                                "actionId": "act-1",
                                "approvalId": "apr-1",
                                "actionKind": "mail.send",
                                "state": "pending_approval",
                                "canonicalPayloadSha256": "sha-v1",
                                "effectId": "eff-1",
                                "permissionVersion": 2,
                                "approvedAt": 1800000009000,
                                "approvedDevice": "mobile:other-device"
                              }
                            }
                            """.trimIndent(),
                        )
                        else -> MockResponse().setResponseCode(500)
                    }
                }
            }
            val (repo, _) = buildRepo(server, MobileScope.MOBILE_STANDARD.wire)
            val res = repo.approvePersonalAction(sampleAction())
            assertTrue(res is PersonalAssistResult.AlreadyDecided)
            val decided = res as PersonalAssistResult.AlreadyDecided
            assertEquals(PersonalActionState.APPROVED_AWAITING_EXECUTE, decided.latestAction?.effectiveState)
            assertEquals("mobile:other-device", decided.latestAction?.approvedDevice)
            assertFalse(paths.any { it.contains("/approve") })
        }
    }

    @Test
    fun webHandoffOwnerRequiredGuidesUserToOwnerHostWithoutMarkingVerified() = runBlocking {
        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse =
                    MockResponse()
                        .setResponseCode(403)
                        .setBody("""{"ok":false,"outcome":"owner_required","error":{"code":"owner_required","message":"Local owner required"}}""")
            }
            val (repo, _) = buildRepo(server, MobileScope.MOBILE_STANDARD.wire)
            val res = repo.fetchWebHandoffSessionStatus("ws-1")
            assertTrue(res is PersonalAssistResult.OwnerHostRequired)
            assertTrue((res as PersonalAssistResult.OwnerHostRequired).guidance.contains("소유자 컴퓨터 화면"))
        }
    }

    @Test
    fun hostInvalidationDuringInFlightRequestDiscardsLateResponse() = runBlocking {
        MockWebServer().use { server ->
            val entered = CompletableDeferred<Unit>()
            val release = CountDownLatch(1)
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    entered.complete(Unit)
                    release.await(5, TimeUnit.SECONDS)
                    return MockResponse().setBody("""{"deviceId":"dev-1","requests":[]}""")
                }
            }
            val (repo, registry) = buildRepo(server, MobileScope.MOBILE_STANDARD.wire)
            val job = async { repo.fetchPendingDeviceQueries() }
            entered.await()
            registry.update(null, null)
            release.countDown()
            val result = job.await()
            assertTrue(result is PersonalAssistResult.Offline)
        }
    }

    @Test
    fun concurrentApprove409RaceRefetchesAndReturnsLatestResolvedAction() = runBlocking {
        MockWebServer().use { server ->
            var getActionCalls = 0
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    val path = request.path.orEmpty()
                    return when {
                        path == "/api/snapshot" -> MockResponse().setBody(
                            """{"hostMode":"normal","capabilities":{"schema":1,"items":{"personal_assist.action":{"state":"available"}}}}""",
                        )
                        path == "/api/bots/status" -> MockResponse().setBody("""{"estop":false}""")
                        path == "/api/personal-connections/actions/act-1" && request.method == "GET" -> {
                            getActionCalls += 1
                            if (getActionCalls == 1) {
                                MockResponse().setBody(
                                    """
                                    {
                                      "action": {
                                        "actionId": "act-1",
                                        "approvalId": "apr-1",
                                        "actionKind": "mail.send",
                                        "state": "pending_approval",
                                        "canonicalPayloadSha256": "sha-v1",
                                        "effectId": "eff-1",
                                        "permissionVersion": 2,
                                        "approvedAt": null
                                      }
                                    }
                                    """.trimIndent(),
                                )
                            } else {
                                MockResponse().setBody(
                                    """
                                    {
                                      "action": {
                                        "actionId": "act-1",
                                        "approvalId": "apr-1",
                                        "actionKind": "mail.send",
                                        "state": "pending_approval",
                                        "canonicalPayloadSha256": "sha-v1",
                                        "effectId": "eff-1",
                                        "permissionVersion": 2,
                                        "approvedAt": 1800000012000,
                                        "approvedDevice": "mobile:winner-device"
                                      }
                                    }
                                    """.trimIndent(),
                                )
                            }
                        }
                        path == "/api/personal-connections/actions/act-1/approve" -> MockResponse()
                            .setResponseCode(409)
                            .setBody("""{"error":{"code":"approval_already_decided","message":"Already decided"}}""")
                        else -> MockResponse().setResponseCode(500)
                    }
                }
            }
            val (repo, _) = buildRepo(server, MobileScope.MOBILE_STANDARD.wire)
            val res = repo.approvePersonalAction(sampleAction())
            assertTrue(res is PersonalAssistResult.AlreadyDecided)
            val decided = res as PersonalAssistResult.AlreadyDecided
            assertEquals(PersonalActionState.APPROVED_AWAITING_EXECUTE, decided.latestAction?.effectiveState)
            assertEquals("mobile:winner-device", decided.latestAction?.approvedDevice)
            assertEquals(2, getActionCalls)
        }
    }

    @Test
    fun utf8MultibyteContactFieldExceeding256BytesIsFilteredOut() = runBlocking {
        MockWebServer().use { server ->
            val (repo, _) = buildRepo(server, MobileScope.MOBILE_STANDARD.wire)
            val req = PendingDeviceQueryRequest(
                requestId = "req-utf8",
                deviceId = "dev-1",
                botId = "bot-pa",
                conversationId = "conv-1",
                queryKind = PersonalQueryKind.CONTACT_SELECTED,
                scope = PersonalDeviceScope.ContactSelected(
                    allowedFields = listOf(PersonalContactField.DISPLAY_NAME),
                ),
                expiresAtIso = "2026-12-20T12:00:00Z",
                permissionVersion = 1L,
            )
            val overLimitKorean = "가".repeat(90)
            val res = repo.respondToDeviceQuery(
                request = req,
                accepted = true,
                selectedContact = SelectedContactShare(
                    fields = mapOf(PersonalContactField.DISPLAY_NAME to overLimitKorean),
                ),
            )
            assertTrue(res is PersonalAssistResult.InvalidPayload)
        }
    }

    private fun actionJson(state: String, sha: String = "sha-v1", expiresAt: Long = 4102444800000L) =
        """{"actionId":"act-1","approvalId":"apr-1","actionKind":"mail.send","state":"$state","canonicalPayloadSha256":"$sha","effectId":"eff-1","permissionVersion":2,"approvedAt":1800000012000,"expiresAt":$expiresAt}"""

    private fun runActionRequests(
        scope: String,
        latest: String,
        outcomeCode: Int,
        outcome: String,
        call: suspend (PersonalAssistRepositoryImpl) -> PersonalAssistResult<PersonalActionSummaryModel>,
    ): Pair<PersonalAssistResult<PersonalActionSummaryModel>, List<String>> = runBlocking {
        MockWebServer().use { server ->
            val requests = CopyOnWriteArrayList<String>()
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    requests += "${request.method} ${request.path.orEmpty().substringAfterLast("/actions/")} ${request.body.readUtf8()}".trim()
                    return if (request.method == "GET") {
                        MockResponse().setBody("""{"action":$latest}""")
                    } else {
                        MockResponse().setResponseCode(outcomeCode).setBody(outcome)
                    }
                }
            }
            val (repo, _) = buildRepo(server, scope)
            call(repo) to requests.toList()
        }
    }

    private val approved = sampleAction(approvedAt = 1800000012000L)
    private val executeRequest =
        """POST act-1/execute {"approvalId":"apr-1","canonicalPayloadSha256":"sha-v1","permissionVersion":2,"effectId":"eff-1"}"""

    @Test
    fun executeRechecksThenPostsTheApprovedBindingOnceAndKeepsUncertainOutcome() {
        val standard = MobileScope.MOBILE_STANDARD.wire
        val (done, doneRequests) = runActionRequests(
            standard, actionJson("pending_approval"), 200, """{"ok":true,"action":${actionJson("succeeded")}}""",
        ) { it.executePersonalAction(approved) }
        assertEquals(PersonalActionState.SUCCEEDED, (done as PersonalAssistResult.Success).value.effectiveState)
        assertEquals(listOf("GET act-1", executeRequest), doneRequests)

        val (uncertain, uncertainRequests) = runActionRequests(
            standard,
            actionJson("pending_approval"),
            502,
            """{"ok":false,"reconcileRequired":true,"action":${actionJson("outcome_uncertain")}}""",
        ) { it.executePersonalAction(approved) }
        assertEquals(PersonalActionState.OUTCOME_UNCERTAIN, (uncertain as PersonalAssistResult.Success).value.effectiveState)
        assertEquals(listOf("GET act-1", executeRequest), uncertainRequests)
    }

    @Test
    fun executeNeverPostsWhenTheActionChangedOrTheScopeIsReadonly() {
        val standard = MobileScope.MOBILE_STANDARD.wire
        val execute: suspend (PersonalAssistRepositoryImpl) -> PersonalAssistResult<PersonalActionSummaryModel> =
            { it.executePersonalAction(approved) }
        val (claimed, claimedRequests) = runActionRequests(standard, actionJson("claimed"), 200, "{}", execute)
        assertEquals(PersonalActionState.CLAIMED, (claimed as PersonalAssistResult.AlreadyDecided).latestAction?.effectiveState)
        assertEquals(listOf("GET act-1"), claimedRequests)
        val (expired, expiredRequests) =
            runActionRequests(standard, actionJson("pending_approval", expiresAt = 1L), 200, "{}", execute)
        assertTrue(expired is PersonalAssistResult.AlreadyDecided)
        assertEquals(listOf("GET act-1"), expiredRequests)
        val (changed, changedRequests) =
            runActionRequests(standard, actionJson("pending_approval", sha = "sha-v2"), 200, "{}", execute)
        assertTrue(changed is PersonalAssistResult.PermissionChanged)
        assertEquals(listOf("GET act-1"), changedRequests)
        val (readonly, readonlyRequests) =
            runActionRequests(MobileScope.MOBILE_READONLY.wire, actionJson("pending_approval"), 200, "{}", execute)
        assertTrue(readonly is PersonalAssistResult.Forbidden)
        assertEquals(emptyList<String>(), readonlyRequests)
    }

    @Test
    fun reconcileReadsInconclusiveBodyAndSurfacesRefusal() {
        val standard = MobileScope.MOBILE_STANDARD.wire
        val reconcile: suspend (PersonalAssistRepositoryImpl) -> PersonalAssistResult<PersonalActionSummaryModel> =
            { it.reconcilePersonalAction("act-1") }
        val (pending, pendingRequests) = runActionRequests(
            standard, "{}", 503, """{"reconciled":false,"action":${actionJson("outcome_uncertain")}}""", reconcile,
        )
        assertEquals(PersonalActionState.OUTCOME_UNCERTAIN, (pending as PersonalAssistResult.Success).value.effectiveState)
        assertEquals(1, pendingRequests.size)
        assertTrue(pendingRequests.single().startsWith("POST act-1/reconcile"))
        val (refused, _) = runActionRequests(
            standard, "{}", 409, """{"error":{"code":"estop_active","message":"stopped"}}""", reconcile,
        )
        assertEquals("estop_active", (refused as PersonalAssistResult.Forbidden).code)
        val (readonly, readonlyRequests) = runActionRequests(MobileScope.MOBILE_READONLY.wire, "{}", 200, "{}", reconcile)
        assertTrue(readonly is PersonalAssistResult.Forbidden)
        assertEquals(emptyList<String>(), readonlyRequests)
    }

    @Test
    fun executeRefusalsNameTheCauseAndUnknownCodesStayVisible() {
        fun refusal(status: Int, code: String): PersonalAssistResult<PersonalActionSummaryModel> = runActionRequests(
            MobileScope.MOBILE_STANDARD.wire,
            actionJson("pending_approval"),
            status,
            """{"error":{"code":"$code","message":"refused"}}""",
        ) { it.executePersonalAction(approved) }.first

        val expected = mapOf(
            (409 to "calendar_conflict_reconfirm_required") to "다른 일정이 있어",
            (409 to "reauth_required") to "로그인이 풀렸습니다",
            (409 to "connector_credentials_missing") to "로그인 정보가 없습니다",
            (404 to "connector_not_found") to "외부 계정을 찾을 수 없습니다",
            (409 to "action_already_claimed") to "이미 실행 중",
            (409 to "outcome_uncertain_reconcile_required") to "실행 결과 확인",
            (503 to "provider_endpoint_unavailable") to "외부 서비스에는 아직",
            (503 to "source_unavailable") to "외부 서비스에 연결하지 못했습니다",
            (409 to "a_new_server_code") to "HTTP 409 · a_new_server_code",
        )
        expected.forEach { (refused, text) ->
            val message = (refusal(refused.first, refused.second) as PersonalAssistResult.Failure).message
            assertTrue("${refused.second}: $message", text in message)
        }
        val scope = refusal(403, "insufficient_scope") as PersonalAssistResult.Forbidden
        assertEquals("insufficient_scope", scope.code)
        assertTrue(scope.message, "권한을 다시 허용" in scope.message)
    }
}
