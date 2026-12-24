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
import org.junit.rules.Timeout

class C39ConnectionPropagationTest {

    @get:Rule
    val testTimeout: Timeout = Timeout.seconds(30)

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

            val collected = java.util.concurrent.CopyOnWriteArrayList<DeskRealtimeEvent>()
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
                override suspend fun forgetUnlistedTokens() {
                    tokens.keys.retainAll(storedProfiles.value.map { it.id }.toSet())
                }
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

    @Test
    fun botStreamRepositoryCancelsIdleOpen200SseImmediatelyOnExpiryAndReconnectsWithNewTokenOnRepair() = runBlocking(Dispatchers.Default) {
        val idleStreamEntered = CountDownLatch(1)
        val serverSocket = java.net.ServerSocket(0)
        val rawPort = serverSocket.localPort
        val rawIdleClosed = CountDownLatch(1)
        val rawSecondServed = CountDownLatch(1)
        val rawAuths = mutableListOf<String?>()
        val openSockets = java.util.Collections.synchronizedList(mutableListOf<java.net.Socket>())
        val acceptThread = Thread {
            try {
                while (!serverSocket.isClosed) {
                    val clientSock = try {
                        serverSocket.accept()
                    } catch (_: Exception) {
                        break
                    }
                    openSockets += clientSock
                    clientSock.soTimeout = 10_000
                    Thread {
                        try {
                            val reader = clientSock.getInputStream().bufferedReader()
                            var auth: String? = null
                            while (true) {
                                val line = reader.readLine() ?: break
                                if (line.isEmpty()) break
                                if (line.startsWith("Authorization:", ignoreCase = true)) {
                                    auth = line.substringAfter(":").trim()
                                }
                            }
                            synchronized(rawAuths) { rawAuths += auth }
                            val out = clientSock.getOutputStream()
                            if (auth == "Bearer cds_sse_1") {
                                out.write(
                                    ("HTTP/1.1 200 OK\r\n" +
                                        "Content-Type: text/event-stream\r\n" +
                                        "Transfer-Encoding: chunked\r\n\r\n" +
                                        "d\r\n: keepalive\n\n\r\n").toByteArray(),
                                )
                                out.flush()
                                idleStreamEntered.countDown()
                                try {
                                    while (clientSock.getInputStream().read() != -1) {
                                        Thread.sleep(10)
                                    }
                                } catch (_: Exception) {
                                } finally {
                                    rawIdleClosed.countDown()
                                }
                            } else if (auth == "Bearer cds_sse_2") {
                                val payload = "data: {\"type\":\"RUN_STARTED\",\"threadId\":\"t1\",\"runId\":\"r2\",\"timestamp\":200}\n\n"
                                val hexLen = payload.toByteArray().size.toString(16)
                                out.write(
                                    ("HTTP/1.1 200 OK\r\n" +
                                        "Content-Type: text/event-stream\r\n" +
                                        "Transfer-Encoding: chunked\r\n\r\n" +
                                        "$hexLen\r\n$payload\r\n0\r\n\r\n").toByteArray(),
                                )
                                out.flush()
                                rawSecondServed.countDown()
                            }
                        } catch (_: Exception) {
                        } finally {
                            runCatching { clientSock.close() }
                        }
                    }.start()
                }
            } catch (_: Exception) {
            }
        }
        acceptThread.isDaemon = true
        acceptThread.start()

        try {
            val rawBaseUrl = "http://127.0.0.1:$rawPort"
            val registry = ActiveHostRegistry()
            val expiry = SessionExpiry()
            val host1 = HostProfile(
                id = "h-sse",
                displayName = "local",
                baseUrl = rawBaseUrl,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
                pairedAtEpochMs = 100L,
                isActive = true,
            )
            val hostRepo = MutableHostRepo(host1, "cds_sse_1", registry)
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val sseClient = AgUiSseClient(
                httpClient = okHttp,
                reconnectPolicy = AgUiReconnectPolicy(initialDelayMs = 20L, maxDelayMs = 40L, maxRetries = 2),
            )
            val streamRepo = BotStreamRepositoryImpl(hostRepo, sseClient, registry, expiry)

            val signals = mutableListOf<AgUiStreamSignal>()
            val job = launch {
                streamRepo.observeBotStream("bot-1", null).collect { signal ->
                    synchronized(signals) { signals += signal }
                }
            }
            try {
                assertTrue(idleStreamEntered.await(5, TimeUnit.SECONDS))
                withTimeout(5_000) {
                    while (synchronized(signals) { signals.none { it == AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE) } }) {
                        delay(15)
                    }
                }

                expiry.expire(host1)
                assertTrue(rawIdleClosed.await(3, TimeUnit.SECONDS))
                withTimeout(3_000) {
                    while (synchronized(signals) { signals.none { it == AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED) } }) {
                        delay(15)
                    }
                }

                hostRepo.saveAndActivateProfile(host1.copy(pairedAtEpochMs = 200L), "cds_sse_2")
                assertTrue(rawSecondServed.await(5, TimeUnit.SECONDS))
                withTimeout(5_000) {
                    while (synchronized(signals) { signals.none { it is AgUiStreamSignal.EventReceived } }) {
                        delay(15)
                    }
                }
                assertEquals(listOf("Bearer cds_sse_1", "Bearer cds_sse_2"), synchronized(rawAuths) { rawAuths.toList() })
            } finally {
                job.cancel()
                okHttp.dispatcher.executorService.shutdownNow()
                okHttp.connectionPool.evictAll()
            }
        } finally {
            openSockets.forEach { sock -> runCatching { sock.close() } }
            runCatching { serverSocket.close() }
        }
    }

    @Test
    fun removingInactiveHostPreservesBindingSoWebsocketReconnectContinuesCleanly() = runBlocking(Dispatchers.Default) {
        val ws1Opened = CountDownLatch(1)
        val ws2Opened = CountDownLatch(1)
        var connections = 0
        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    connections += 1
                    val idx = connections
                    return MockResponse().withWebSocketUpgrade(
                        object : WebSocketListener() {
                            override fun onOpen(webSocket: WebSocket, response: Response) {
                                webSocket.send("""{"type":"hello","seq":$idx}""")
                                if (idx == 1) {
                                    ws1Opened.countDown()
                                    Thread {
                                        Thread.sleep(150)
                                        webSocket.close(1001, "transient_restart")
                                    }.start()
                                } else {
                                    ws2Opened.countDown()
                                }
                            }
                        },
                    )
                }
            }

            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            val expiry = SessionExpiry()
            val active = HostProfile(
                id = "h-active",
                displayName = "active",
                baseUrl = baseUrl,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
                pairedAtEpochMs = 1_000L,
                isActive = true,
            )
            val inactive = HostProfile(
                id = "h-inactive",
                displayName = "inactive",
                baseUrl = "http://127.0.0.1:19999",
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
                pairedAtEpochMs = 500L,
                isActive = false,
            )
            val tokens = mutableMapOf("h-active" to "cds_active_tok", "h-inactive" to "cds_inactive_tok")
            val storedProfiles = MutableStateFlow(listOf(active, inactive))
            val store = object : HostProfileStore {
                override val profilesFlow: Flow<List<HostProfile>> = storedProfiles
                override suspend fun readProfiles(): List<HostProfile> = storedProfiles.value
                override suspend fun saveProfiles(profiles: List<HostProfile>) { storedProfiles.value = profiles }
                override suspend fun readToken(profileId: String): String? = tokens[profileId]
                override suspend fun forgetUnlistedTokens() {
                    tokens.keys.retainAll(storedProfiles.value.map { it.id }.toSet())
                }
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
            try {
                withTimeout(5_000) {
                    while (hostRepo.activeProfile.value?.id != "h-active") delay(10)
                }
                val bindingBefore = requireNotNull(registry.snapshot()).binding
                val realtimeRepo = DeskRealtimeRepositoryImpl(
                    hostRepository = hostRepo,
                    realtimeClient = DeskRealtimeClient(okHttp, initialReconnectDelayMs = 20L, maxReconnectDelayMs = 50L),
                    registry = registry,
                    sessionExpiry = expiry,
                )
                val wsJob = launch { realtimeRepo.observeEvents().collect {} }
                try {
                    assertTrue(ws1Opened.await(5, TimeUnit.SECONDS))
                    hostRepo.removeProfile("h-inactive")
                    storedProfiles.value = listOf(active)
                    val bindingAfter = requireNotNull(registry.snapshot()).binding
                    assertTrue(bindingBefore === bindingAfter)
                    assertTrue(ws2Opened.await(5, TimeUnit.SECONDS))
                } finally {
                    wsJob.cancel()
                }
            } finally {
                repoScope.cancel()
            }
        }
    }

    @Test
    fun sessionExpiryIsMonotonicSoDelayedOldExpiryCannotResurrectNewerSession() {
        val expiry = SessionExpiry()
        val oldHost = HostProfile(
            id = "h1",
            displayName = "local",
            baseUrl = "http://127.0.0.1:19129",
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            pairedAtEpochMs = 100L,
            isActive = true,
        )
        val newerHost = oldHost.copy(pairedAtEpochMs = 200L)
        val repairedHost = oldHost.copy(pairedAtEpochMs = 201L)

        expiry.expire(newerHost)
        assertTrue(expiry.isExpired(newerHost))
        assertTrue(expiry.isExpired(oldHost))

        expiry.expire(oldHost)
        assertTrue(expiry.isExpired(newerHost))
        assertFalse(expiry.isExpired(repairedHost))
    }

    @Test
    fun switchingHostsH1ToH2AndBackToExpiredH1PreservesFailClosedBlocking() = runBlocking(Dispatchers.Default) {
        MockWebServer().use { server1 ->
            MockWebServer().use { server2 ->
                server1.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))
                server2.enqueue(MockResponse().setResponseCode(200).setBody("""{"ok":true}"""))
                val baseUrl1 = server1.url("/").toString().trimEnd('/')
                val baseUrl2 = server2.url("/").toString().trimEnd('/')
                val registry = ActiveHostRegistry()
                val expiry = SessionExpiry()
                val h1 = HostProfile(
                    id = "h1",
                    displayName = "host-1",
                    baseUrl = baseUrl1,
                    transportKind = TailscaleTransportKind.LAN_FALLBACK,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    pairedAtEpochMs = 100L,
                    isActive = true,
                )
                val h2 = HostProfile(
                    id = "h2",
                    displayName = "host-2",
                    baseUrl = baseUrl2,
                    transportKind = TailscaleTransportKind.LAN_FALLBACK,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    pairedAtEpochMs = 200L,
                    isActive = false,
                )
                val tokens = mutableMapOf("h1" to "cds_h1_tok", "h2" to "cds_h2_tok")
                val storedProfiles = MutableStateFlow(listOf(h1, h2))
                val store = object : HostProfileStore {
                    override val profilesFlow: Flow<List<HostProfile>> = storedProfiles
                    override suspend fun readProfiles(): List<HostProfile> = storedProfiles.value
                    override suspend fun saveProfiles(profiles: List<HostProfile>) { storedProfiles.value = profiles }
                    override suspend fun readToken(profileId: String): String? = tokens[profileId]
                    override suspend fun forgetUnlistedTokens() {
                        tokens.keys.retainAll(storedProfiles.value.map { it.id }.toSet())
                    }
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
                try {
                    withTimeout(5_000) {
                        while (hostRepo.activeProfile.value?.id != "h1") delay(10)
                    }

                    okHttp.newCall(
                        Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
                    ).execute().use { resp ->
                        assertEquals(401, resp.code)
                    }
                    assertEquals(1, server1.requestCount)
                    assertTrue(expiry.isExpired(h1))
                    assertTrue(requireNotNull(registry.snapshot()).isRevoked)

                    hostRepo.switchActiveHost("h2")
                    assertEquals("h2", hostRepo.activeProfile.value?.id)
                    assertFalse(requireNotNull(registry.snapshot()).isRevoked)
                    okHttp.newCall(
                        Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot").build(),
                    ).execute().use { resp ->
                        assertEquals(200, resp.code)
                    }
                    assertEquals(1, server2.requestCount)

                    hostRepo.switchActiveHost("h1")
                    assertEquals("h1", hostRepo.activeProfile.value?.id)
                    assertTrue(expiry.isExpired(h1))
                    assertTrue(requireNotNull(registry.snapshot()).isRevoked)
                    okHttp.newCall(
                        Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/rooms").build(),
                    ).execute().use { blocked ->
                        assertEquals(401, blocked.code)
                        assertTrue(blocked.body?.string().orEmpty().contains("session_revoked"))
                    }
                    assertEquals(1, server1.requestCount)
                } finally {
                    repoScope.cancel()
                    okHttp.dispatcher.executorService.shutdownNow()
                    okHttp.connectionPool.evictAll()
                }
            }
        }
    }
}
