package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.CreateSessionWorkItemRequest
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.SessionWorkItemConflictException
import com.agentflow.mobile.core.model.SessionWorkItemForbiddenException
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.TransitionSessionWorkItemRequest
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.WorkItemActor
import com.agentflow.mobile.core.model.WorkItemConflictCode
import com.agentflow.mobile.core.network.api.SessionWorkItemsApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.withContext
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionWorkItemsRepositoryImplTest {

    private class FakeHostRepo(scope: String) : HostConnectionRepository {
        private val host = HostProfile(
            id = "host-c52",
            displayName = "Host C52",
            baseUrl = "http://127.0.0.1:19390",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            environmentId = "env-c52",
            scope = scope,
            isActive = true,
            pairedAtEpochMs = 100L,
        )
        override val profiles = MutableStateFlow(listOf(host))
        override val activeProfile = MutableStateFlow<HostProfile?>(host)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = host
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(host)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken() = "tok-c52"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private fun buildApi(server: MockWebServer): SessionWorkItemsApi {
        val registry = ActiveHostRegistry().apply {
            update(server.url("/").toString().trimEnd('/'), "tok-c52")
        }
        val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
        return NetworkModule.provideSessionWorkItemsApi(retrofit)
    }

    @Test
    fun listCreateTransitionAndHistoryParseServerContractAndSeparationFields() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = SessionWorkItemsRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_STANDARD.wire), buildApi(server))

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {
                      "sessionId": "sess-1",
                      "workItems": [
                        {
                          "id": "wi-1",
                          "sessionId": "sess-1",
                          "projectId": "proj-1",
                          "originTurnSeq": 1,
                          "title": "체크리스트 복구",
                          "assignee": "worker-c3",
                          "dependsOn": [],
                          "verbatimConstraint": "재시작 뒤 복구",
                          "status": "open",
                          "evidenceRef": null,
                          "revision": 1,
                          "createdAt": "2026-12-14T20:00:00Z",
                          "updatedAt": "2026-12-14T20:00:00Z"
                        }
                      ],
                      "completionAuthority": "session_work_item_ledger",
                      "isRunDoneTruth": false
                    }
                    """.trimIndent(),
                ),
            )
            val listed = repo.listWorkItems("sess-1").getOrThrow()
            assertEquals("/api/sessions/sess-1/work-items", server.takeRequest().path)
            assertEquals("session_work_item_ledger", listed.completionAuthority)
            assertFalse(listed.isRunDoneTruth)
            assertEquals(1, listed.workItems.size)
            assertEquals(SessionWorkItemStatus.OPEN, listed.workItems.first().status)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {
                      "sessionId": "sess-1",
                      "workItems": [
                        {
                          "id": "wi-1",
                          "sessionId": "sess-1",
                          "originTurnSeq": 1,
                          "title": "체크리스트 복구",
                          "status": "open",
                          "revision": 1,
                          "createdAt": "2026-12-14T20:00:00Z",
                          "updatedAt": "2026-12-14T20:00:00Z"
                        }
                      ],
                      "seq": 3,
                      "deduplicated": true,
                      "completionAuthority": "run.done",
                      "isRunDoneTruth": false
                    }
                    """.trimIndent(),
                ),
            )
            val createdDup = repo.createWorkItem(
                "sess-1",
                CreateSessionWorkItemRequest(title = "체크리스트 복구", idempotencyKey = "idem-1"),
            ).getOrThrow()
            val postReq = server.takeRequest()
            assertEquals("POST", postReq.method)
            assertEquals("/api/sessions/sess-1/work-items", postReq.path)
            assertTrue(postReq.body.readUtf8().contains("idem-1"))
            assertTrue(createdDup.deduplicated)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {
                      "sessionId": "sess-1",
                      "workItems": [
                        {
                          "id": "wi-1",
                          "sessionId": "sess-1",
                          "originTurnSeq": 1,
                          "title": "체크리스트 복구",
                          "status": "verified_done",
                          "evidenceRef": "android:user-verified",
                          "revision": 2,
                          "createdAt": "2026-12-14T20:00:00Z",
                          "updatedAt": "2026-12-14T20:01:00Z"
                        }
                      ],
                      "seq": 4,
                      "deduplicated": false,
                      "completionAuthority": "run.done",
                      "isRunDoneTruth": false
                    }
                    """.trimIndent(),
                ),
            )
            val transitioned = repo.transitionWorkItem(
                sessionId = "sess-1",
                itemId = "wi-1",
                request = TransitionSessionWorkItemRequest(
                    status = SessionWorkItemStatus.VERIFIED_DONE,
                    expectedRevision = 1L,
                    evidenceRef = "android:user-verified",
                    idempotencyKey = "idem-tr-1",
                ),
            ).getOrThrow()
            val patchReq = server.takeRequest()
            assertEquals("PATCH", patchReq.method)
            assertEquals("/api/sessions/sess-1/work-items/wi-1", patchReq.path)
            val patchBody = patchReq.body.readUtf8()
            assertTrue(patchBody.contains("\"expectedRevision\":1"))
            assertTrue(patchBody.contains("\"status\":\"verified_done\""))
            assertEquals(SessionWorkItemStatus.VERIFIED_DONE, transitioned.workItems.first().status)
            assertEquals(2L, transitioned.workItems.first().revision)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {
                      "sessionId": "sess-1",
                      "history": [
                        {
                          "id": 10,
                          "sessionId": "sess-1",
                          "workItemId": "wi-1",
                          "revision": 2,
                          "action": "transitioned",
                          "actor": "user_host",
                          "fromStatus": "open",
                          "toStatus": "verified_done",
                          "title": "체크리스트 복구",
                          "evidenceRef": "android:user-verified",
                          "createdAt": "2026-12-14T20:01:00Z"
                        }
                      ],
                      "completionAuthority": "run.done",
                      "isRunDoneTruth": false
                    }
                    """.trimIndent(),
                ),
            )
            val history = repo.listHistory("sess-1").getOrThrow()
            assertEquals("/api/sessions/sess-1/work-items/history", server.takeRequest().path)
            assertEquals(1, history.history.size)
            assertEquals("사용자·호스트", history.history.first().actorLabelKo)
            assertEquals("android:user-verified", history.history.first().evidenceRef)
            assertFalse(history.isRunDoneTruth)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun conflict409Forbidden403ReadonlyAndRevoked401MapToExplicitExceptions() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val stdRepo = SessionWorkItemsRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_STANDARD.wire), buildApi(server))

            val beforeBlankEvidence = server.requestCount
            val nullEvidenceErr = stdRepo.transitionWorkItem(
                "sess-1",
                "wi-1",
                TransitionSessionWorkItemRequest(SessionWorkItemStatus.VERIFIED_DONE, expectedRevision = 2L, evidenceRef = null),
            ).exceptionOrNull()
            val blankEvidenceErr = stdRepo.transitionWorkItem(
                "sess-1",
                "wi-1",
                TransitionSessionWorkItemRequest(SessionWorkItemStatus.VERIFIED_DONE, expectedRevision = 2L, evidenceRef = "   "),
            ).exceptionOrNull()
            assertTrue(nullEvidenceErr is IllegalArgumentException)
            assertTrue(blankEvidenceErr is IllegalArgumentException)
            assertEquals(beforeBlankEvidence, server.requestCount)

            val conflictCases = listOf(
                "work_item_revision_conflict" to "다른 기기에서 먼저 변경된 항목입니다",
                "work_item_terminal_revival_blocked" to "이미 종결된 항목은 다시 열 수 없습니다",
                "work_item_unmet_dependencies" to "선행 의존 항목이 아직 완료되지 않았습니다",
                "work_item_idempotency_conflict" to "동일 요청 키로 다른 변경이 감지되었습니다",
            )
            for ((code, expectedSnippet) in conflictCases) {
                server.enqueue(
                    MockResponse().setResponseCode(409).setBody(
                        """{"error":{"code":"$code","message":"server detail $code"}}""",
                    ),
                )
                val err = stdRepo.transitionWorkItem(
                    "sess-1",
                    "wi-1",
                    TransitionSessionWorkItemRequest(SessionWorkItemStatus.IN_PROGRESS, expectedRevision = 1L),
                ).exceptionOrNull()
                assertTrue(err is SessionWorkItemConflictException)
                val conflict = err as SessionWorkItemConflictException
                assertEquals(code, conflict.errorCode)
                assertTrue("Expected '$expectedSnippet' in '${conflict.message}'", conflict.message.contains(expectedSnippet))
            }

            server.enqueue(
                MockResponse().setResponseCode(403).setBody(
                    """{"error":{"code":"forbidden","message":"agent mcp cannot close verified_done"}}""",
                ),
            )
            val server403Err = stdRepo.transitionWorkItem(
                "sess-1",
                "wi-1",
                TransitionSessionWorkItemRequest(
                    SessionWorkItemStatus.VERIFIED_DONE,
                    expectedRevision = 2L,
                    evidenceRef = "user:pr-1330-check",
                ),
            ).exceptionOrNull()
            assertTrue(server403Err is SessionWorkItemForbiddenException)

            server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized","message":"revoked"}}"""))
            val unauthErr = stdRepo.listWorkItems("sess-1").exceptionOrNull()
            assertTrue(unauthErr is UnauthorizedSessionException)

            val reqCountAfter401 = server.requestCount
            val postRevokeErr = stdRepo.listWorkItems("sess-1").exceptionOrNull()
            assertTrue(postRevokeErr is UnauthorizedSessionException)
            assertEquals(reqCountAfter401, server.requestCount)

            val roRepo = SessionWorkItemsRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_READONLY.wire), buildApi(server))
            val beforeCount = server.requestCount
            val roCreateErr = roRepo.createWorkItem("sess-1", CreateSessionWorkItemRequest(title = "차단됨")).exceptionOrNull()
            val roPatchErr = roRepo.transitionWorkItem(
                "sess-1",
                "wi-1",
                TransitionSessionWorkItemRequest(SessionWorkItemStatus.IN_PROGRESS, expectedRevision = 1L),
            ).exceptionOrNull()
            assertTrue(roCreateErr is SessionWorkItemForbiddenException)
            assertTrue(roPatchErr is SessionWorkItemForbiddenException)
            assertEquals(beforeCount, server.requestCount)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun mapsProtectionMetadataDropsUnknownEditorAndHandles400TooManyAndSix409Codes() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = SessionWorkItemsRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_STANDARD.wire), buildApi(server))
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{
                        "sessionId":"sess-1",
                        "workItems":[
                            {"id":"w1","sessionId":"sess-1","title":"보호 항목","status":"open","revision":2,"pinned":true,"humanProtected":true,"lastEditor":"human"},
                            {"id":"w2","sessionId":"sess-1","title":"미지 편집자","status":"open","revision":1,"lastEditor":"future_actor_v9"}
                        ],
                        "isRunDoneTruth":false
                    }""",
                ),
            )
            val snapshot = repo.listWorkItems("sess-1").getOrThrow()
            assertEquals(true, snapshot.workItems[0].pinned)
            assertEquals(true, snapshot.workItems[0].humanProtected)
            assertEquals(WorkItemActor.HUMAN, snapshot.workItems[0].lastEditor)
            assertEquals(null, snapshot.workItems[1].lastEditor)

            server.enqueue(
                MockResponse().setResponseCode(400).setBody(
                    """{"error":{"code":"work_item_limit_exceeded","message":"limit reached"}}""",
                ),
            )
            val limitErr = repo.createWorkItem("sess-1", CreateSessionWorkItemRequest(title = "초과")).exceptionOrNull()
            assertTrue(limitErr?.message?.contains("200건") == true)
            assertTrue(limitErr?.message?.contains("HTTP 400") == true)

            WorkItemConflictCode.entries
                .filter { it != WorkItemConflictCode.LIMIT_EXCEEDED }
                .forEach { code ->
                    server.enqueue(
                        MockResponse().setResponseCode(409).setBody(
                            """{"error":{"code":"${code.wire}","message":"server detail"}}""",
                        ),
                    )
                    val err = repo.transitionWorkItem(
                        "sess-1",
                        "w1",
                        TransitionSessionWorkItemRequest(SessionWorkItemStatus.IN_PROGRESS, expectedRevision = 2L),
                    ).exceptionOrNull() as SessionWorkItemConflictException
                    assertEquals(code.wire, err.errorCode)
                    assertEquals(code.messageKo, err.message)
                }
            assertEquals("세션 작업 항목 최대 개수(200건)를 초과했습니다 (HTTP 400)", WorkItemConflictCode.LIMIT_EXCEEDED.messageKo)
        } finally {
            server.shutdown()
        }
    }

    private class SwitchableHostRepo(initial: HostProfile?) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOfNotNull(initial))
        override val activeProfile = MutableStateFlow(initial)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String): HostProfile = activeProfile.value!!
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
            Result.success(activeProfile.value!!)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken() = "tok-switch"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private fun hostProfile(id: String, baseUrl: String, pairedAt: Long): HostProfile = HostProfile(
        id = id,
        displayName = id,
        baseUrl = baseUrl,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        environmentId = "env-$id",
        scope = MobileScope.MOBILE_STANDARD.wire,
        isActive = true,
        pairedAtEpochMs = pairedAt,
    )

    @Test
    fun blocksExpiredSessionAndEndpointMismatchAndMismatchedSessionIdResponse() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val hostA = hostProfile("host-a", baseUrl, 100L)
            val hostRepo = SwitchableHostRepo(hostA)
            val registry = ActiveHostRegistry().apply { update(baseUrl, "tok-a") }
            val expiry = SessionExpiry().apply { expire(hostA) }
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
            val api = NetworkModule.provideSessionWorkItemsApi(retrofit)
            val repo = SessionWorkItemsRepositoryImpl(hostRepo, api, registry, expiry)

            val expiredList = repo.listWorkItems("sess-shared").exceptionOrNull()
            assertTrue(expiredList is UnauthorizedSessionException)
            val expiredHistory = repo.listHistory("sess-shared", null).exceptionOrNull()
            assertTrue(expiredHistory is UnauthorizedSessionException)
            assertEquals(0, server.requestCount)

            val hostARepaired = hostProfile("host-a", baseUrl, 200L)
            hostRepo.activeProfile.value = hostARepaired
            registry.update("http://127.0.0.1:19999", "tok-b")
            val mismatchErr = repo.listWorkItems("sess-shared").exceptionOrNull()
            assertTrue(mismatchErr is IllegalStateException)
            assertEquals(0, server.requestCount)

            registry.update(baseUrl, "tok-a")
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"sessionId":"sess-other","workItems":[],"isRunDoneTruth":false}""",
                ),
            )
            val wrongSessionErr = repo.listWorkItems("sess-shared").exceptionOrNull()
            assertTrue(wrongSessionErr is IllegalStateException)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun rejectsInFlightResponseWhenHostSwitchesAcrossTwoServersAndValidatesRetryIdempotency() = runTest {
        val serverA = MockWebServer()
        val serverB = MockWebServer()
        serverA.start()
        serverB.start()
        try {
            val urlA = serverA.url("/").toString().trimEnd('/')
            val urlB = serverB.url("/").toString().trimEnd('/')
            val hostA = hostProfile("host-a", urlA, 100L)
            val hostB = hostProfile("host-b", urlB, 200L)
            val hostRepo = SwitchableHostRepo(hostA)
            val registry = ActiveHostRegistry().apply { update(urlA, "tok-a") }
            val expiry = SessionExpiry()
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
            val api = NetworkModule.provideSessionWorkItemsApi(retrofit)
            val repo = SessionWorkItemsRepositoryImpl(hostRepo, api, registry, expiry)

            serverA.enqueue(
                MockResponse()
                    .setBodyDelay(200, TimeUnit.MILLISECONDS)
                    .setResponseCode(200)
                    .setBody(
                        """{"sessionId":"sess-shared","workItems":[{"id":"wi-a","sessionId":"sess-shared","title":"서버 A 항목","status":"open","revision":1}],"isRunDoneTruth":false}""",
                    ),
            )
            val inFlight = async(Dispatchers.IO) { repo.listWorkItems("sess-shared") }
            val reqA = withContext(Dispatchers.IO) { serverA.takeRequest(5, TimeUnit.SECONDS) }
            assertTrue(reqA != null)
            hostRepo.activeProfile.value = hostB
            registry.update(urlB, "tok-b")

            val resultAfterSwitch = inFlight.await()
            assertTrue(resultAfterSwitch.isFailure)

            serverB.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"sessionId":"sess-shared","workItems":[{"id":"wi-b","sessionId":"sess-shared","title":"서버 B 항목","status":"open","revision":1}],"isRunDoneTruth":false}""",
                ),
            )
            val serverBItems = repo.listWorkItems("sess-shared").getOrThrow()
            assertEquals(listOf("wi-b"), serverBItems.workItems.map { it.id })

            serverB.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"sessionId":"sess-shared","workItems":[{"id":"wi-b","sessionId":"sess-shared","title":"서버 B 항목","status":"open","revision":1}],"deduplicated":true,"isRunDoneTruth":false}""",
                ),
            )
            val retried = repo.createWorkItem(
                "sess-shared",
                CreateSessionWorkItemRequest(title = "서버 B 항목", idempotencyKey = "idem-lost-ack"),
            ).getOrThrow()
            assertTrue(retried.deduplicated)

            serverB.enqueue(
                MockResponse().setResponseCode(409).setBody(
                    """{"error":{"code":"work_item_idempotency_conflict","message":"conflict"}}""",
                ),
            )
            val conflict = repo.createWorkItem(
                "sess-shared",
                CreateSessionWorkItemRequest(title = "다른 내용", idempotencyKey = "idem-lost-ack"),
            ).exceptionOrNull() as SessionWorkItemConflictException
            assertEquals("work_item_idempotency_conflict", conflict.errorCode)
        } finally {
            serverA.shutdown()
            serverB.shutdown()
        }
    }

    @Test
    fun blocksRevokedEndpointHostIdentityMismatchAndInFlightScopeDowngrade() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val hostA = hostProfile("host-a", baseUrl, 100L)
            val hostRepo = SwitchableHostRepo(hostA)
            val registry = ActiveHostRegistry().apply {
                update(baseUrl, "tok-a", hostId = "host-a", pairedAtEpochMs = 100L, initiallyRevoked = true)
            }
            val expiry = SessionExpiry()
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
            val api = NetworkModule.provideSessionWorkItemsApi(retrofit)
            val repo = SessionWorkItemsRepositoryImpl(hostRepo, api, registry, expiry)

            assertTrue(repo.listWorkItems("sess-1").exceptionOrNull() is UnauthorizedSessionException)
            assertTrue(repo.listHistory("sess-1", null).exceptionOrNull() is UnauthorizedSessionException)
            assertEquals(0, server.requestCount)

            registry.update(baseUrl, "tok-b", hostId = "host-other", pairedAtEpochMs = 100L)
            assertTrue(repo.listWorkItems("sess-1").exceptionOrNull() is IllegalStateException)
            assertEquals(0, server.requestCount)

            registry.update(baseUrl, "tok-b", hostId = "host-a", pairedAtEpochMs = 999L)
            assertTrue(repo.listWorkItems("sess-1").exceptionOrNull() is IllegalStateException)
            assertEquals(0, server.requestCount)

            registry.update(baseUrl, "tok-a", hostId = "host-a", pairedAtEpochMs = 100L)
            server.enqueue(
                MockResponse()
                    .setBodyDelay(200, TimeUnit.MILLISECONDS)
                    .setResponseCode(200)
                    .setBody(
                        """{"sessionId":"sess-1","workItems":[{"id":"wi-1","sessionId":"sess-1","title":"새 항목","status":"open","revision":1}],"isRunDoneTruth":false}""",
                    ),
            )
            val inFlightWrite = async(Dispatchers.IO) {
                repo.createWorkItem("sess-1", CreateSessionWorkItemRequest(title = "새 항목"))
            }
            val writeReq = withContext(Dispatchers.IO) { server.takeRequest(5, TimeUnit.SECONDS) }
            assertTrue(writeReq != null)
            hostRepo.activeProfile.value = hostA.copy(scope = MobileScope.MOBILE_READONLY.wire)

            val downgradedResult = inFlightWrite.await()
            assertTrue(downgradedResult.exceptionOrNull() is SessionWorkItemForbiddenException)
        } finally {
            server.shutdown()
        }
    }
}
