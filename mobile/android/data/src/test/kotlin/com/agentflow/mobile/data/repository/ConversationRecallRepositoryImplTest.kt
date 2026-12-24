package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ConversationRecallApiException
import com.agentflow.mobile.core.model.ConversationRecallBlockReason
import com.agentflow.mobile.core.model.ConversationRecallPolicy
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.recall.ConversationRecallNetworkModule
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class ConversationRecallRepositoryImplTest {
    private lateinit var server: MockWebServer
    private lateinit var registry: ActiveHostRegistry
    private lateinit var hostRepo: FakeHostRepo
    private lateinit var expiry: SessionExpiry
    private lateinit var recallRepo: ConversationRecallRepositoryImpl
    private lateinit var sessionRepo: ProjectSessionRepositoryImpl
    private val json = Json { ignoreUnknownKeys = true }
    private val shaA = "a".repeat(64)

    private class FakeHostRepo(initial: HostProfile?) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOfNotNull(initial))
        override val activeProfile = MutableStateFlow(initial)
        override val vpnState = MutableStateFlow(VpnTransportState(vpnInterfaceActive = true, hasValidatedInternet = true))
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
            activeProfile.value = profile
            profiles.value = listOf(profile)
        }
        override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> =
            Result.failure(UnsupportedOperationException())
        override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult =
            throw UnsupportedOperationException()
        override suspend fun activeBearerToken(): String? = "cds_test_token"
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String): HostPreview = throw UnsupportedOperationException()
    }

    private fun hostProfile(
        id: String = "host-1",
        baseUrl: String = server.url("/").toString().trimEnd('/'),
        scope: String = MobileScope.MOBILE_STANDARD.wire,
    ) = HostProfile(
        id = id,
        displayName = "Desk",
        baseUrl = baseUrl,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        environmentId = "env-1",
        scope = scope,
        isActive = true,
        pairedAtEpochMs = 100L,
    )

    @Before
    fun setUp() {
        server = MockWebServer()
        server.start()
        registry = ActiveHostRegistry()
        val host = hostProfile()
        hostRepo = FakeHostRepo(host)
        expiry = SessionExpiry()
        registry.update(
            baseUrl = host.baseUrl,
            bearerToken = "cds_test_token",
            hostId = host.id,
            pairedAtEpochMs = host.pairedAtEpochMs,
        )
        val okHttp = OkHttpClient.Builder()
            .addInterceptor(DynamicHostInterceptor(registry))
            .build()
        val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
        recallRepo = ConversationRecallRepositoryImpl(
            hostRepository = hostRepo,
            api = ConversationRecallNetworkModule.provideConversationRecallApiService(retrofit),
            registry = registry,
            sessionExpiry = expiry,
        )
        sessionRepo = ProjectSessionRepositoryImpl(
            hostRepository = hostRepo,
            api = NetworkModule.provideApiService(retrofit),
        )
    }

    @After
    fun tearDown() {
        server.shutdown()
    }

    @Test
    fun readonlyScopeBlocksApprovedMemoryCallsLocallyAnd401ExpiresSession() = runTest {
        val readonlyHost = hostProfile(scope = MobileScope.MOBILE_READONLY.wire)
        hostRepo.activeProfile.value = readonlyHost
        val blocked = recallRepo.listMemories("proj-1")
        assertTrue(blocked.isFailure)
        assertEquals(ConversationRecallBlockReason.Readonly, ConversationRecallPolicy.classifyError(blocked.exceptionOrNull()!!))
        assertEquals(0, server.requestCount)

        server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized","message":"expired"}}"""))
        val unauth = recallRepo.fetchItemSource("sess-1", "item-1")
        assertTrue(unauth.exceptionOrNull() is UnauthorizedSessionException)
        assertTrue(expiry.isExpired(readonlyHost))
    }

    @Test
    fun sendMessageSendsOnlyQuoteRefsWithoutRawTextAndPreservesMaterialRefusalErrors() = runTest {
        server.enqueue(MockResponse().setBody("""{"status":"running","plannedMemoryIds":["mem-2"]}"""))
        val ref = QuoteRef("sess-src", "item-src", 3L, shaA)
        val result = sessionRepo.sendMessage(
            sessionId = "sess-target",
            text = "적용해줘",
            selection = null,
            attachments = emptyList(),
            quoteRefs = listOf(ref),
            excludeMemoryIds = listOf("mem-1"),
            clientMessageId = "cmid-1",
        )
        assertTrue(result.isSuccess)
        val reqBody = json.parseToJsonElement(server.takeRequest().body.readUtf8()).jsonObject
        val sentQuote = reqBody["quoteRefs"]!!.jsonArray.single().jsonObject
        assertEquals(setOf("sessionId", "itemId", "contentRevision", "contentSha256"), sentQuote.keys)
        assertEquals("sess-src", sentQuote["sessionId"]!!.jsonPrimitive.content)
        assertEquals("mem-1", reqBody["excludeMemoryIds"]!!.jsonArray.single().jsonPrimitive.content)
        assertEquals("cmid-1", reqBody["clientMessageId"]!!.jsonPrimitive.content)

        server.enqueue(
            MockResponse().setResponseCode(409).setBody(
                """{"error":{"code":"source_revision_mismatch","message":"source changed"}}""",
            ),
        )
        val recallFailure = sessionRepo.sendMessage(
            sessionId = "sess-target",
            text = "적용해줘",
            selection = null,
            attachments = emptyList(),
            quoteRefs = listOf(ref),
            excludeMemoryIds = emptyList(),
            clientMessageId = "cmid-2",
        )
        assertTrue(recallFailure.exceptionOrNull() is ConversationRecallApiException)
        assertEquals(
            ConversationRecallBlockReason.SourceRevisionMismatch,
            ConversationRecallPolicy.classifyError(recallFailure.exceptionOrNull()!!),
        )

        server.enqueue(
            MockResponse().setResponseCode(403).setBody(
                """{"error":{"code":"material_forbidden","message":"최근 자료 접근이 거부되었습니다"}}""",
            ),
        )
        val materialFailure = sessionRepo.sendMessage(
            sessionId = "sess-target",
            text = "적용해줘",
            selection = null,
            attachments = emptyList(),
            quoteRefs = listOf(ref),
            excludeMemoryIds = emptyList(),
            clientMessageId = "cmid-3",
        )
        val materialErr = materialFailure.exceptionOrNull()!!
        assertFalse(materialErr is ConversationRecallApiException)
        assertFalse(ConversationRecallPolicy.isRecallSendError(materialErr, sentQuotes = true, sentExcludes = false))
        assertEquals("최근 자료 접근이 거부되었습니다", materialErr.message)
        assertNull(reqBody["text"])
    }
}
