package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.UnauthenticatedAgentFlowApiService
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.EnvironmentInfoDto
import com.agentflow.mobile.core.network.dto.HealthResponseDto
import com.agentflow.mobile.core.network.dto.PairExchangeRequestDto
import com.agentflow.mobile.core.network.dto.PairExchangeResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.storage.HostProfileStore
import com.agentflow.mobile.core.network.vpn.VpnTransportMonitor
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.PairingFailedException
import com.agentflow.mobile.domain.repository.PairingFailureReason
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import java.io.IOException
import java.net.ConnectException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import javax.net.ssl.SSLHandshakeException
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import okhttp3.RequestBody
import okhttp3.ResponseBody.Companion.toResponseBody
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

@OptIn(ExperimentalCoroutinesApi::class)
class HostConnectionPairingTest {

    private class MemoryStore : HostProfileStore {
        private val profiles = MutableStateFlow<List<HostProfile>>(emptyList())
        val tokens = LinkedHashMap<String, String>()
        override val profilesFlow: Flow<List<HostProfile>> = profiles
        override suspend fun readProfiles(): List<HostProfile> = profiles.value
        override suspend fun saveProfiles(profiles: List<HostProfile>) {
            this.profiles.value = profiles
        }
        override suspend fun saveToken(profileId: String, token: String?) {
            if (token == null) tokens.remove(profileId) else tokens[profileId] = token
        }
        override suspend fun readToken(profileId: String): String? = tokens[profileId]
        override suspend fun forgetUnlistedTokens() {
            tokens.keys.retainAll(profiles.value.map { it.id }.toSet())
        }
    }

    private class FakeVpn : VpnTransportMonitor {
        override val state: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override fun refresh() = Unit
    }

    private class ScriptedApi(
        var environment: () -> Response<EnvironmentInfoDto> = { Response.success(EnvironmentInfoDto(environmentId = "env-probed")) },
        var exchange: (PairExchangeRequestDto) -> Response<PairExchangeResponseDto> = {
            Response.success(PairExchangeResponseDto(sessionId = "s1", sessionToken = "cds_session", scope = "mobile:readonly", hostId = "env-probed"))
        },
    ) : UnauthenticatedAgentFlowApiService {
        private val json = NetworkModule.provideJson()
        val calls = mutableListOf<String>()
        val exchangeRequests = mutableListOf<PairExchangeRequestDto>()
        val requestOneShotFlags = mutableListOf<Boolean>()

        override suspend fun probeHealth(fullUrl: String): Response<HealthResponseDto> =
            Response.success(HealthResponseDto(ok = true, version = "0.1.0"))

        override suspend fun getEnvironmentInfo(fullUrl: String): Response<EnvironmentInfoDto> {
            calls += "GET $fullUrl"
            return environment()
        }

        override suspend fun exchangePairingCode(fullUrl: String, request: RequestBody): Response<PairExchangeResponseDto> {
            calls += "POST $fullUrl"
            requestOneShotFlags += request.isOneShot()
            val buffer = Buffer()
            request.writeTo(buffer)
            val decoded = json.decodeFromString(PairExchangeRequestDto.serializer(), buffer.readUtf8())
            exchangeRequests += decoded
            return exchange(decoded)
        }
    }

    private val payload = PairingPayload(
        primaryBaseUrl = "https://macbookpro.tail64535c.ts.net",
        tailscaleHost = "https://macbookpro.tail64535c.ts.net",
        lanHost = null,
        pairingCodeOrToken = "afp_test_0123456789abcdef",
        environmentId = "env-probed",
        scope = "mobile:standard",
        serverVersion = "0.1.0",
        agUiTemplate = "/api/ag-ui/bots/{botId}/stream",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isExchangeCode = true,
        expiresAtEpochMs = 100_000L,
    )

    private fun TestScope.repository(
        api: UnauthenticatedAgentFlowApiService,
        store: MemoryStore = MemoryStore(),
        nowMs: Long = 1_000L,
    ) = HostConnectionRepositoryImpl(
        store = store,
        activeHostRegistry = ActiveHostRegistry(),
        unauthenticatedApiService = api,
        vpnMonitor = FakeVpn(),
        apiService = StubApiService(),
        biometricKeys = object : BiometricKeyProvider {
            override fun publicKeyBase64(): String? = null
        },
        scope = TestScope(UnconfinedTestDispatcher(testScheduler)),
        clockMs = { nowMs },
    )

    private fun Result<HostProfile>.pairingFailure(): PairingFailedException =
        exceptionOrNull() as? PairingFailedException ?: error("expected PairingFailedException, got ${exceptionOrNull()}")

    @Test
    fun matchingQrAndProbedEnvironmentSucceedsWithOneShotExchangeBody() = runTest {
        val api = ScriptedApi()
        val store = MemoryStore()
        val result = repository(api, store).pairFromPayload(payload, "Pixel")

        assertTrue(result.isSuccess)
        assertEquals(
            listOf(
                "GET https://macbookpro.tail64535c.ts.net/.well-known/afdesk/environment",
                "POST https://macbookpro.tail64535c.ts.net/api/auth/pair/exchange",
            ),
            api.calls,
        )
        assertEquals(listOf(true), api.requestOneShotFlags)
        assertEquals("env-probed", api.exchangeRequests.single().env)
        assertEquals("mobile:readonly", result.getOrThrow().scope)
        assertEquals("cds_session", store.tokens.values.single())
    }

    @Test
    fun qrWithoutEnvironmentUsesProbedEnvironmentId() = runTest {
        val api = ScriptedApi()
        val result = repository(api).pairFromPayload(payload.copy(environmentId = null), "Pixel")
        assertTrue(result.isSuccess)
        assertEquals("env-probed", api.exchangeRequests.single().env)
    }

    @Test
    fun mismatchedQrAndProbedEnvironmentAbortsBeforeExchangePost() = runTest {
        val api = ScriptedApi(environment = { Response.success(EnvironmentInfoDto(environmentId = "env-other-mac")) })
        val failure = repository(api).pairFromPayload(payload.copy(environmentId = "env-from-qr"), "Pixel").pairingFailure()

        assertEquals(PairingFailureReason.ENVIRONMENT_MISMATCH, failure.reason)
        assertFalse(failure.exchangeRequestSent)
        assertEquals(listOf("GET https://macbookpro.tail64535c.ts.net/.well-known/afdesk/environment"), api.calls)
        assertTrue(api.exchangeRequests.isEmpty())
    }

    @Test
    fun qrEnvironmentIsTheFallbackWhenTheProbeHasNoId() = runTest {
        val api = ScriptedApi(environment = { Response.error(404, "".toResponseBody()) })
        repository(api).pairFromPayload(payload.copy(environmentId = "env-from-qr"), "Pixel")
        assertEquals("env-from-qr", api.exchangeRequests.single().env)
    }

    @Test
    fun dnsFailureOnTheProbeIsHostNotFoundAndNeverPostsTheCode() = runTest {
        val api = ScriptedApi(environment = { throw UnknownHostException("Unable to resolve host \"macbookpro.tail64535c.ts.net\"") })
        val failure = repository(api).pairFromPayload(payload, "Pixel").pairingFailure()

        assertEquals(PairingFailureReason.HOST_NOT_FOUND, failure.reason)
        assertFalse(failure.exchangeRequestSent)
        assertTrue(api.exchangeRequests.isEmpty())
    }

    @Test
    fun probeTransportFailuresAreClassifiedByType() = runTest {
        val cases = listOf(
            SSLHandshakeException("cert") to PairingFailureReason.TLS_FAILED,
            SocketTimeoutException("timeout") to PairingFailureReason.TIMED_OUT,
            ConnectException("refused") to PairingFailureReason.NOT_ON_TAILNET,
            IOException("wrapped", UnknownHostException("nope")) to PairingFailureReason.HOST_NOT_FOUND,
        )
        cases.forEach { (error, expected) ->
            val api = ScriptedApi(environment = { throw error })
            val failure = repository(api).pairFromPayload(payload, "Pixel").pairingFailure()
            assertEquals(error.toString(), expected, failure.reason)
            assertFalse(failure.exchangeRequestSent)
            assertTrue(api.exchangeRequests.isEmpty())
        }
    }

    @Test
    fun invalidPairCode401IsCodeRejected() = runTest {
        val api = ScriptedApi(
            exchange = {
                Response.error(
                    401,
                    """{"error":{"code":"invalid_pair_code","message":"Invalid or expired pairing code."}}""".toResponseBody(),
                )
            },
        )
        val failure = repository(api).pairFromPayload(payload, "Pixel").pairingFailure()
        assertEquals(PairingFailureReason.CODE_REJECTED, failure.reason)
        assertTrue(failure.exchangeRequestSent)
        assertTrue(failure.message.orEmpty().contains("invalid_pair_code"))
    }

    @Test
    fun bodyless2xxExchangeResponseIsResponseLostAndNotServerRejected() = runTest {
        val api = ScriptedApi(exchange = { Response.success(204, null as PairExchangeResponseDto?) })
        val failure = repository(api).pairFromPayload(payload, "Pixel").pairingFailure()
        assertEquals(PairingFailureReason.RESPONSE_LOST, failure.reason)
        assertTrue(failure.exchangeRequestSent)
    }

    @Test
    fun otherServerRefusalsKeepTheirCode() = runTest {
        val api = ScriptedApi(
            exchange = {
                Response.error(409, """{"error":{"code":"tailscale_not_enabled","message":"Enable Serve"}}""".toResponseBody())
            },
        )
        val failure = repository(api).pairFromPayload(payload, "Pixel").pairingFailure()
        assertEquals(PairingFailureReason.SERVER_REJECTED, failure.reason)
        assertTrue(failure.message.orEmpty().contains("tailscale_not_enabled"))
    }

    @Test
    fun timeoutAfterThePostWasSentIsResponseLostAndNotRetryable() = runTest {
        val api = ScriptedApi(exchange = { throw SocketTimeoutException("read timed out") })
        val failure = repository(api).pairFromPayload(payload, "Pixel").pairingFailure()
        assertEquals(PairingFailureReason.RESPONSE_LOST, failure.reason)
        assertTrue(failure.exchangeRequestSent)
    }

    @Test
    fun postThatNeverConnectedIsStillSafeToRetry() = runTest {
        val api = ScriptedApi(exchange = { throw ConnectException("refused") })
        val failure = repository(api).pairFromPayload(payload, "Pixel").pairingFailure()
        assertEquals(PairingFailureReason.NOT_ON_TAILNET, failure.reason)
        assertFalse(failure.exchangeRequestSent)
    }

    @Test
    fun expiredQrFailsWithoutAnyNetworkCall() = runTest {
        val api = ScriptedApi()
        val failure = repository(api, nowMs = 100_000L).pairFromPayload(payload, "Pixel").pairingFailure()
        assertEquals(PairingFailureReason.TICKET_EXPIRED, failure.reason)
        assertTrue(api.calls.isEmpty())
    }

    @Test
    fun manualPairingCodeIsExchangedInsteadOfStoredAsABearerToken() = runTest {
        val api = ScriptedApi()
        val store = MemoryStore()
        val useCase = ConnectRemoteHostUseCase(repository(api, store))

        val result = useCase.connectManual(
            displayName = "",
            rawEndpoint = "macbookpro.tail64535c.ts.net",
            bearerToken = " afp_manual_code ",
        )

        assertTrue(result.isSuccess)
        assertEquals("afp_manual_code", api.exchangeRequests.single().code)
        assertEquals("env-probed", api.exchangeRequests.single().env)
        assertEquals(listOf("cds_session"), store.tokens.values.toList())
        assertFalse(store.tokens.values.any { it.startsWith("afp_") })
    }

    @Test
    fun manualSessionTokenIsStillStoredDirectly() = runTest {
        val api = ScriptedApi()
        val store = MemoryStore()
        val useCase = ConnectRemoteHostUseCase(repository(api, store))

        val result = useCase.connectManual(displayName = "", rawEndpoint = "macbookpro.tail64535c.ts.net", bearerToken = "cds_direct")

        assertTrue(result.isSuccess)
        assertTrue(api.calls.isEmpty())
        assertEquals(listOf("cds_direct"), store.tokens.values.toList())
    }

    @Test
    fun manualPairingPayloadNeedsAPairingCode() {
        val useCase = ConnectRemoteHostUseCase(FakeHostRepository())
        assertTrue(useCase.manualPairingPayload("macbookpro.tail64535c.ts.net", "cds_x").isFailure)
        val built = useCase.manualPairingPayload("macbookpro.tail64535c.ts.net", "afp_x").getOrThrow()
        assertEquals("https://macbookpro.tail64535c.ts.net", built.primaryBaseUrl)
        assertTrue(built.isExchangeCode)
        assertNull(built.environmentId)
    }

    @Test
    fun mockWebServerHttp408NeverReplaysExchangePost() = runTest {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"environmentId":"env-probed"}"""))
            server.enqueue(MockResponse().setResponseCode(408).setBody("""{"error":{"code":"request_timeout","message":"timeout"}}"""))
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"sessionId":"s","sessionToken":"cds_dup","scope":"mobile:standard","hostId":"env-probed"}"""))

            val baseUrl = server.url("/").toString().trimEnd('/')
            val okHttp = NetworkModule.provideUnauthenticatedOkHttpClient()
            val api = NetworkModule.provideUnauthenticatedApiService(okHttp, NetworkModule.provideJson())
            val repo = repository(api)
            val localPayload = payload.copy(primaryBaseUrl = baseUrl, tailscaleHost = null, transportKind = TailscaleTransportKind.LAN_FALLBACK)

            val failure = repo.pairFromPayload(localPayload, "Pixel").pairingFailure()

            assertEquals(PairingFailureReason.SERVER_REJECTED, failure.reason)
            assertTrue(failure.exchangeRequestSent)
            assertEquals(2, server.requestCount)
            assertEquals("GET", server.takeRequest().method)
            assertEquals("POST", server.takeRequest().method)
        }
    }

    @Test
    fun mockWebServerRedirectDoesNotReplayExchangePost() = runTest {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"environmentId":"env-probed"}"""))
            server.enqueue(MockResponse().setResponseCode(307).setHeader("Location", "/api/auth/pair/exchange"))
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"sessionId":"s","sessionToken":"cds_dup","scope":"mobile:standard","hostId":"env-probed"}"""))

            val baseUrl = server.url("/").toString().trimEnd('/')
            val okHttp = NetworkModule.provideUnauthenticatedOkHttpClient()
            val api = NetworkModule.provideUnauthenticatedApiService(okHttp, NetworkModule.provideJson())
            val repo = repository(api)
            val localPayload = payload.copy(primaryBaseUrl = baseUrl, tailscaleHost = null, transportKind = TailscaleTransportKind.LAN_FALLBACK)

            val failure = repo.pairFromPayload(localPayload, "Pixel").pairingFailure()

            assertEquals(PairingFailureReason.SERVER_REJECTED, failure.reason)
            assertTrue(failure.exchangeRequestSent)
            assertEquals(2, server.requestCount)
            assertEquals("GET", server.takeRequest().method)
            assertEquals("POST", server.takeRequest().method)
        }
    }

    @Test
    fun mockWebServerEmpty200ExchangeResponseIsResponseLost() = runTest {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"environmentId":"env-probed"}"""))
            server.enqueue(MockResponse().setResponseCode(200).setBody(""))

            val baseUrl = server.url("/").toString().trimEnd('/')
            val okHttp = NetworkModule.provideUnauthenticatedOkHttpClient()
            val api = NetworkModule.provideUnauthenticatedApiService(okHttp, NetworkModule.provideJson())
            val repo = repository(api)
            val localPayload = payload.copy(primaryBaseUrl = baseUrl, tailscaleHost = null, transportKind = TailscaleTransportKind.LAN_FALLBACK)

            val failure = repo.pairFromPayload(localPayload, "Pixel").pairingFailure()

            assertEquals(PairingFailureReason.RESPONSE_LOST, failure.reason)
            assertTrue(failure.exchangeRequestSent)
            assertEquals(2, server.requestCount)
        }
    }

    @Test
    fun previewHostUsesRealServerVersionOverCratePlaceholderZeroOneZero() = runTest {
        MockWebServer().use { server ->
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"ok":true,"schema":1,"version":"0.7.14","serverVersion":"0.1.0","environmentId":"env-real"}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"ok":true,"name":"agentflow-desk-server","version":"0.7.14"}""",
                ),
            )

            val baseUrl = server.url("/").toString().trimEnd('/')
            val okHttp = NetworkModule.provideUnauthenticatedOkHttpClient()
            val api = NetworkModule.provideUnauthenticatedApiService(okHttp, NetworkModule.provideJson())
            val repo = repository(api)

            val preview = repo.previewHost(baseUrl)

            assertEquals("env-real", preview.environmentId)
            assertEquals("0.7.14", preview.serverVersion)
        }
    }

    @Test
    fun previewHostFallsBackToEnvironmentVersionWhenHealthUnavailable() = runTest {
        MockWebServer().use { server ->
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"ok":true,"schema":1,"version":"0.7.14","serverVersion":"0.1.0","environmentId":"env-real"}""",
                ),
            )
            server.enqueue(MockResponse().setResponseCode(503))

            val baseUrl = server.url("/").toString().trimEnd('/')
            val okHttp = NetworkModule.provideUnauthenticatedOkHttpClient()
            val api = NetworkModule.provideUnauthenticatedApiService(okHttp, NetworkModule.provideJson())
            val repo = repository(api)

            val preview = repo.previewHost(baseUrl)

            assertEquals("0.7.14", preview.serverVersion)
        }
    }

    @Test
    fun previewHostReturnsNullInsteadOfFakeZeroOneZeroWhenRealVersionMissing() = runTest {
        MockWebServer().use { server ->
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"ok":true,"schema":1,"serverVersion":"0.1.0","environmentId":"env-only-placeholder"}""",
                ),
            )
            server.enqueue(MockResponse().setResponseCode(503))

            val baseUrl = server.url("/").toString().trimEnd('/')
            val okHttp = NetworkModule.provideUnauthenticatedOkHttpClient()
            val api = NetworkModule.provideUnauthenticatedApiService(okHttp, NetworkModule.provideJson())
            val repo = repository(api)

            val preview = repo.previewHost(baseUrl)

            assertEquals("env-only-placeholder", preview.environmentId)
            assertNull(preview.serverVersion)
        }
    }
}
