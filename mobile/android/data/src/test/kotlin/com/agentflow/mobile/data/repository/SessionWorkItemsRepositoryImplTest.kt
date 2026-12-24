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
import com.agentflow.mobile.core.network.api.SessionWorkItemsApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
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
}
