package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiReconnectPolicy
import com.agentflow.mobile.core.agui.AgUiSseClient
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.storage.HostProfileStore
import com.agentflow.mobile.core.network.vpn.VpnTransportMonitor
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.RoomDeliveryDeferred
import com.agentflow.mobile.domain.repository.RoomSubmission
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class C39ConnectionPropagationTest {

    @get:Rule
    val folder = TemporaryFolder()

    private class MutableHostRepo(
        initialProfile: HostProfile,
        initialToken: String,
        private val registry: ActiveHostRegistry,
    ) : HostConnectionRepository {
        private val tokenRef = AtomicReference<String?>(initialToken)
        override val profiles = MutableStateFlow(listOf(initialProfile))
        override val activeProfile = MutableStateFlow<HostProfile?>(initialProfile)
        override val vpnState = MutableStateFlow(VpnTransportState())

        init {
            registry.update(initialProfile.baseUrl, initialToken)
        }

        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
            tokenRef.set(bearerToken)
            registry.update(profile.baseUrl, bearerToken)
            profiles.value = listOf(profile)
            activeProfile.value = profile
        }

        override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
        override suspend fun removeProfile(profileId: String) {
            tokenRef.set(null)
            registry.update(null, null)
            profiles.value = emptyList()
            activeProfile.value = null
        }

        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
            Result.failure<HostProfile>(UnsupportedOperationException())
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
        override suspend fun activeBearerToken(): String? = tokenRef.get()
        override suspend fun signOutActiveDevice() = Result.success(Unit)
    }

    @Test
    fun deskRealtimeRepositoryCancelsOpenSocketOnExpiryAndReconnectsWithNewTokenOnRepair() = runBlocking(Dispatchers.Default) {
        val firstOpened = CountDownLatch(1)
        val firstClosed = CountDownLatch(1)
        val secondOpened = CountDownLatch(1)
        val receivedAuthHeaders = mutableListOf<String?>()

        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    val auth = request.getHeader("Authorization")
                    synchronized(receivedAuthHeaders) { receivedAuthHeaders += auth }
                    return when (auth) {
                        "Bearer cds_tok_1" -> MockResponse().withWebSocketUpgrade(
                            object : WebSocketListener() {
                                override fun onOpen(webSocket: WebSocket, response: Response) {
                                    firstOpened.countDown()
                                    webSocket.send("""{"type":"hello","seq":1}""")
                                    webSocket.send(
                                        """{"type":"events","events":[{"seq":2,"type":"room.message","payload":{"roomId":"r1","message":{"messageId":"m1","senderRole":"assistant","content":"from-tok-1"}}}]}""",
                                    )
                                }

                                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                                    firstClosed.countDown()
                                }

                                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                                    firstClosed.countDown()
                                }
                            },
                        )

                        "Bearer cds_tok_2" -> MockResponse().withWebSocketUpgrade(
                            object : WebSocketListener() {
                                override fun onOpen(webSocket: WebSocket, response: Response) {
                                    secondOpened.countDown()
                                    webSocket.send("""{"type":"hello","seq":2}""")
                                    webSocket.send(
                                        """{"type":"events","events":[{"seq":3,"type":"room.message","payload":{"roomId":"r1","message":{"messageId":"m2","senderRole":"assistant","content":"from-tok-2"}}}]}""",
                                    )
                                }
                            },
                        )

                        else -> MockResponse().setResponseCode(401)
                    }
                }
            }

            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            val expiry = SessionExpiry()
            val host1 = HostProfile(
                id = "h1",
                displayName = "local",
                baseUrl = baseUrl,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
                pairedAtEpochMs = 100L,
                isActive = true,
            )
            val hostRepo = MutableHostRepo(host1, "cds_tok_1", registry)
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val realtimeRepo = DeskRealtimeRepositoryImpl(
                hostRepository = hostRepo,
                realtimeClient = DeskRealtimeClient(okHttp, initialReconnectDelayMs = 20L, maxReconnectDelayMs = 50L),
                registry = registry,
                sessionExpiry = expiry,
            )

            val collected = mutableListOf<DeskRealtimeEvent>()
            val collector = launch {
                realtimeRepo.observeEvents().collect { collected += it }
            }
            try {
                assertTrue(firstOpened.await(5, TimeUnit.SECONDS))
                withTimeout(5_000) {
                    while (collected.none { (it as? DeskRealtimeEvent.RoomMessageReceived)?.message?.content == "from-tok-1" }) {
                        delay(15)
                    }
                }

                expiry.expire(host1)
                assertTrue(firstClosed.await(5, TimeUnit.SECONDS))
                delay(150)
                assertEquals(1, server.requestCount)

                hostRepo.saveAndActivateProfile(host1.copy(pairedAtEpochMs = 200L), "cds_tok_2")
                assertTrue(secondOpened.await(5, TimeUnit.SECONDS))
                withTimeout(5_000) {
                    while (collected.none { (it as? DeskRealtimeEvent.RoomMessageReceived)?.message?.content == "from-tok-2" }) {
                        delay(15)
                    }
                }
                assertEquals(listOf("Bearer cds_tok_1", "Bearer cds_tok_2"), receivedAuthHeaders)
            } finally {
                collector.cancel()
            }
        }
    }

    @Test
    fun botStreamRepositoryExpiresSessionOn401AndCancelsOpenStreamOnRevocation() = runBlocking {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))
            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            val expiry = SessionExpiry()
            val host = HostProfile(
                id = "h1",
                displayName = "local",
                baseUrl = baseUrl,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
                pairedAtEpochMs = 100L,
                isActive = true,
            )
            val hostRepo = MutableHostRepo(host, "cds_revoked_sse", registry)
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val sseClient = AgUiSseClient(
                httpClient = okHttp,
                reconnectPolicy = AgUiReconnectPolicy(initialDelayMs = 10L, maxDelayMs = 20L, maxRetries = 2),
            )
            val streamRepo = BotStreamRepositoryImpl(hostRepo, sseClient, registry, expiry)

            val failedSignal = withTimeout(5_000) {
                streamRepo.observeBotStream("bot-1", null)
                    .first { it is AgUiStreamSignal.ConnectionChanged && it.status == AgUiConnectionStatus.FAILED }
            }

            assertTrue(failedSignal is AgUiStreamSignal.ConnectionChanged)
            assertTrue(expiry.isExpired(host))
            assertEquals(1, server.requestCount)
        }
    }

    @Test
    fun roomRepositoryBlocksAllWritesAndOutboxRetryAfterRevocationWithZeroSideEffects() = runBlocking {
        val validScope = "a".repeat(64)
        MockWebServer().use { server ->
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"room":{"roomId":"r1","name":"Team","mode":"coordinator","memberBotIds":["b1","b2"],"status":"idle","turnSeq":1},"roomSendScope":"$validScope"}""",
                ),
            )
            server.enqueue(MockResponse().setResponseCode(503).setBody("""{"error":{"code":"unavailable"}}"""))
            server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))

            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            val expiry = SessionExpiry()
            val host = HostProfile(
                id = "h1",
                displayName = "local",
                baseUrl = baseUrl,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
                pairedAtEpochMs = 100L,
                isActive = true,
            )
            val hostRepo = MutableHostRepo(host, "cds_tok_1", registry)
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val json = NetworkModule.provideJson()
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(okHttp, json))
            val realtime = DeskRealtimeRepositoryImpl(hostRepo, DeskRealtimeClient(okHttp), registry, expiry)
            val outbox = RoomOutbox(folder.root, json)
            val roomRepo = RoomRepositoryImpl(hostRepo, api, realtime, registry, outbox, expiry)

            val thread = roomRepo.openThread("r1").getOrThrow()
            val context = requireNotNull(thread.context)

            val deferred = roomRepo.submit(context, RoomSubmission("queued-while-offline", 1)).exceptionOrNull()
            assertTrue(deferred is RoomDeliveryDeferred)
            val pending = (deferred as RoomDeliveryDeferred).pending

            val revokedRetry = roomRepo.retry(context, pending).exceptionOrNull()
            assertTrue(revokedRetry is RoomDeliveryDeferred)
            assertTrue((revokedRetry as RoomDeliveryDeferred).cause is UnauthorizedSessionException)
            assertTrue(expiry.isExpired(host))
            val requestsAfterRevoke = server.requestCount
            assertEquals(3, requestsAfterRevoke)

            assertTrue(roomRepo.retry(context, pending).exceptionOrNull() is UnauthorizedSessionException)
            assertTrue(roomRepo.listRooms().exceptionOrNull() is UnauthorizedSessionException)
            assertTrue(roomRepo.createRoom("X", listOf("b1", "b2")).exceptionOrNull() is UnauthorizedSessionException)
            assertTrue(roomRepo.stopRoom("r1").exceptionOrNull() is UnauthorizedSessionException)
            assertTrue(roomRepo.commitRoomCard("r1", "c1", RoomCardActionKind.SAVE_RESEARCH_ARTIFACT).exceptionOrNull() is UnauthorizedSessionException)
            assertEquals(requestsAfterRevoke, server.requestCount)

            val repairedHost = host.copy(pairedAtEpochMs = 200L)
            hostRepo.saveAndActivateProfile(repairedHost, "cds_tok_2")
            assertFalse(expiry.isExpired(repairedHost))
            assertFalse(roomRepo.isCurrentDelivery(context))
        }
    }

    @Test
    fun http401OnAnyEndpointPropagatesViaDynamicHostInterceptorToHostRepoExpiryAndClosesOpenWebSocket() = runBlocking(Dispatchers.Default) {
        val wsOpened = CountDownLatch(1)
        val wsClosed = CountDownLatch(1)
        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse = when (request.path) {
                    "/ws" -> MockResponse().withWebSocketUpgrade(
                        object : WebSocketListener() {
                            override fun onOpen(webSocket: WebSocket, response: Response) {
                                wsOpened.countDown()
                                webSocket.send("""{"type":"hello","seq":1}""")
                            }

                            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                                wsClosed.countDown()
                            }

                            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                                wsClosed.countDown()
                            }
                        },
                    )
                    else -> MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}""")
                }
            }

            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            val expiry = SessionExpiry()
            val tokens = mutableMapOf<String, String?>()
            val storedProfiles = MutableStateFlow<List<HostProfile>>(emptyList())
            val store = object : HostProfileStore {
                override val profilesFlow: Flow<List<HostProfile>> = storedProfiles
                override suspend fun readProfiles(): List<HostProfile> = storedProfiles.value
                override suspend fun saveProfiles(profiles: List<HostProfile>) { storedProfiles.value = profiles }
                override suspend fun readToken(profileId: String): String? = tokens[profileId]
                override suspend fun saveToken(profileId: String, token: String?) {
                    if (token == null) tokens.remove(profileId) else tokens[profileId] = token
                }
            }
            val vpn = object : VpnTransportMonitor {
                override val state: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
                override fun refresh() = Unit
            }
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val json = NetworkModule.provideJson()
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(okHttp, json))
            val unauthApi = NetworkModule.provideUnauthenticatedApiService(
                NetworkModule.provideUnauthenticatedOkHttpClient(),
                json,
            )
            val repoScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
            val hostRepo = HostConnectionRepositoryImpl(
                store = store,
                activeHostRegistry = registry,
                unauthenticatedApiService = unauthApi,
                vpnMonitor = vpn,
                apiService = api,
                biometricKeys = object : BiometricKeyProvider {
                    override fun publicKeyBase64(): String? = null
                },
                scope = repoScope,
                clockMs = { 1_000L },
                json = json,
                sessionExpiry = expiry,
            )
            val host = HostProfile(
                id = "h-real",
                displayName = "local",
                baseUrl = baseUrl,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
                pairedAtEpochMs = 1_000L,
                isActive = true,
            )
            hostRepo.saveAndActivateProfile(host, "cds_live_tok")
            val activeHost = requireNotNull(hostRepo.activeProfile.value)
            val realtimeRepo = DeskRealtimeRepositoryImpl(
                hostRepository = hostRepo,
                realtimeClient = DeskRealtimeClient(okHttp, initialReconnectDelayMs = 20L, maxReconnectDelayMs = 50L),
                registry = registry,
                sessionExpiry = expiry,
            )

            val wsJob = launch { realtimeRepo.observeEvents().collect {} }
            try {
                assertTrue(wsOpened.await(5, TimeUnit.SECONDS))
                assertFalse(expiry.isExpired(activeHost))

                okHttp.newCall(
                    Request.Builder()
                        .url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/projects")
                        .build(),
                ).execute().use { resp ->
                    assertEquals(401, resp.code)
                }

                assertTrue(expiry.isExpired(activeHost))
                assertTrue(wsClosed.await(5, TimeUnit.SECONDS))
            } finally {
                wsJob.cancel()
                repoScope.cancel()
            }
        }
    }
}
