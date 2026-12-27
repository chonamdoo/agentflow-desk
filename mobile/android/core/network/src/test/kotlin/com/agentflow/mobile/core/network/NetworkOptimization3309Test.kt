package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.RealtimeConnectionIdStore
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import java.nio.file.Files
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.first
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
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkOptimization3309Test {

    @Test
    fun fourConcurrentCollectorsShareOneWebSocketAndCloseWhenLastUnsubscribes() = runBlocking {
        val upgradeCount = AtomicInteger(0)
        val serverSocket = AtomicReference<WebSocket?>(null)
        val socketClosed = CompletableDeferred<Unit>()
        val subscribed = CompletableDeferred<Unit>()

        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    upgradeCount.incrementAndGet()
                    return MockResponse().withWebSocketUpgrade(
                        object : WebSocketListener() {
                            override fun onOpen(webSocket: WebSocket, response: Response) {
                                serverSocket.set(webSocket)
                                webSocket.send("""{"type":"hello","seq":10,"connectionId":"wsc_shared_1234"}""")
                            }

                            override fun onMessage(webSocket: WebSocket, text: String) {
                                if (text.contains("subscribe")) {
                                    subscribed.complete(Unit)
                                }
                            }

                            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                                webSocket.close(code, reason)
                                socketClosed.complete(Unit)
                            }

                            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                                socketClosed.complete(Unit)
                            }

                            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                                socketClosed.complete(Unit)
                            }
                        },
                    )
                }
            }
            server.start()

            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry().apply { update(baseUrl, "tok_shared", hostId = "h1", pairedAtEpochMs = 1L) }
            val binding = requireNotNull(registry.snapshot()).binding
            val store = RealtimeConnectionIdStore()
            val client = DeskRealtimeClient(
                httpClient = OkHttpClient(),
                connectionIdStore = store,
                initialReconnectDelayMs = 100L,
                maxReconnectDelayMs = 1_000L,
            )

            val received = List(4) { CompletableDeferred<DeskRealtimeEvent.EstopChanged>() }
            val personalConnected = CompletableDeferred<DeskRealtimeEvent.Reconnected>()
            val sessionConnected = CompletableDeferred<DeskRealtimeEvent.Reconnected>()

            val jobs = listOf(
                launch {
                    client.observeEvents(baseUrl, "tok_shared", binding).collect { ev ->
                        if (ev is DeskRealtimeEvent.EstopChanged) received[0].complete(ev)
                    }
                },
                launch {
                    client.observePersonalEvents(baseUrl, "tok_shared", binding).collect { ev ->
                        if (ev is DeskRealtimeEvent.Reconnected) personalConnected.complete(ev)
                        if (ev is DeskRealtimeEvent.EstopChanged) received[1].complete(ev)
                    }
                },
                launch {
                    client.observeSessionEvents(baseUrl, "tok_shared", binding).collect { ev ->
                        if (ev is DeskRealtimeEvent.Reconnected) sessionConnected.complete(ev)
                        if (ev is DeskRealtimeEvent.EstopChanged) received[2].complete(ev)
                    }
                },
                launch {
                    client.observeEvents(baseUrl, "tok_shared", binding).collect { ev ->
                        if (ev is DeskRealtimeEvent.EstopChanged) received[3].complete(ev)
                    }
                },
            )

            withTimeout(5_000L) {
                subscribed.await()
                val personalEv = personalConnected.await()
                val sessionEv = sessionConnected.await()
                assertEquals(false, personalEv.hasConnectionId)
                assertEquals(true, sessionEv.hasConnectionId)
                assertEquals("wsc_shared_1234", store.current(binding))
                assertEquals(1, upgradeCount.get())
                assertEquals(1, client.activeHubCount())

                serverSocket.get()?.send("""{"type":"events","events":[{"seq":11,"type":"bots.estop.updated","ts":1764755172000,"payload":{"estop":true}}]}""")
                val events = received.map { it.await() }
                assertTrue(events.all { it.active })
            }

            jobs[2].cancelAndJoin()
            assertNull(store.current(binding))
            assertEquals(1, client.activeHubCount())

            jobs[0].cancelAndJoin()
            jobs[1].cancelAndJoin()
            assertEquals(1, client.activeHubCount())

            jobs[3].cancelAndJoin()
            withTimeout(5_000L) { socketClosed.await() }
            assertEquals(0, client.activeHubCount())
            assertEquals(1, upgradeCount.get())
        }
    }

    @Test
    fun distinctHostOrTokenCreatesSeparateWebSocketHub() = runBlocking {
        val upgrades = AtomicInteger(0)
        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    upgrades.incrementAndGet()
                    return MockResponse().withWebSocketUpgrade(
                        object : WebSocketListener() {
                            override fun onOpen(webSocket: WebSocket, response: Response) {
                                webSocket.send("""{"type":"hello","seq":1}""")
                            }
                        },
                    )
                }
            }
            server.start()
            val baseUrl = server.url("/").toString().trimEnd('/')
            val client = DeskRealtimeClient(OkHttpClient(), initialReconnectDelayMs = 100L, maxReconnectDelayMs = 500L)

            val jobA = launch {
                client.observePersonalEvents(baseUrl, "tok_a").first { it is DeskRealtimeEvent.Reconnected }
            }
            val readyA = CompletableDeferred<Unit>()
            val readyB = CompletableDeferred<Unit>()
            val holdA = launch {
                client.observePersonalEvents(baseUrl, "tok_a").collect {
                    if (it is DeskRealtimeEvent.Reconnected) readyA.complete(Unit)
                }
            }
            val holdB = launch {
                client.observePersonalEvents(baseUrl, "tok_b").collect {
                    if (it is DeskRealtimeEvent.Reconnected) readyB.complete(Unit)
                }
            }
            withTimeout(5_000L) {
                jobA.join()
                readyA.await()
                readyB.await()
            }
            assertEquals(2, client.activeHubCount())
            assertEquals(2, upgrades.get())

            holdA.cancelAndJoin()
            holdB.cancelAndJoin()
            assertEquals(0, client.activeHubCount())
        }
    }

    @Test
    fun okHttpCacheHandlesETag304NoStoreAndEvictsOnHostSwitch() {
        val cacheDir = Files.createTempDirectory("af-http-cache-test").toFile()
        val cache = NetworkModule.createHttpCache(cacheDir, maxSizeBytes = 10L * 1024L * 1024L)
        val snapshotHits = AtomicInteger(0)
        val noStoreHits = AtomicInteger(0)
        val seenIfNoneMatch = mutableListOf<String?>()

        try {
            MockWebServer().use { serverA ->
                MockWebServer().use { serverB ->
                    serverA.dispatcher = object : Dispatcher() {
                        override fun dispatch(request: RecordedRequest): MockResponse {
                            return when (request.path) {
                                "/api/snapshot" -> {
                                    seenIfNoneMatch += request.getHeader("If-None-Match")
                                    if (snapshotHits.incrementAndGet() == 1) {
                                        MockResponse()
                                            .setResponseCode(200)
                                            .setHeader("ETag", "\"snap-v1\"")
                                            .setHeader("Cache-Control", "no-cache")
                                            .setBody("""{"serverVersion":"a1"}""")
                                    } else {
                                        MockResponse().setResponseCode(304)
                                    }
                                }
                                "/api/secret" -> {
                                    noStoreHits.incrementAndGet()
                                    MockResponse()
                                        .setResponseCode(200)
                                        .setHeader("ETag", "\"sec-v1\"")
                                        .setHeader("Cache-Control", "no-store")
                                        .setBody("""{"ok":true}""")
                                }
                                else -> MockResponse().setResponseCode(404)
                            }
                        }
                    }
                    serverB.enqueue(
                        MockResponse()
                            .setResponseCode(200)
                            .setHeader("ETag", "\"snap-b1\"")
                            .setHeader("Cache-Control", "no-cache")
                            .setBody("""{"serverVersion":"b1"}"""),
                    )
                    serverA.start()
                    serverB.start()

                    val urlA = serverA.url("/").toString().trimEnd('/')
                    val urlB = serverB.url("/").toString().trimEnd('/')
                    val registry = ActiveHostRegistry().apply {
                        update(urlA, "tok_a", hostId = "a", pairedAtEpochMs = 1L)
                    }
                    val interceptor = DynamicHostInterceptor(registry)
                    val client = NetworkModule.buildOkHttpClient(interceptor, cache)

                    val reqSnapshot = Request.Builder()
                        .url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/snapshot")
                        .build()

                    val firstBody = client.newCall(reqSnapshot).execute().use { res ->
                        assertEquals(200, res.code)
                        assertEquals(200, res.networkResponse?.code)
                        assertNull(res.cacheResponse)
                        res.body?.string()
                    }
                    assertEquals("""{"serverVersion":"a1"}""", firstBody)

                    val secondBody = client.newCall(reqSnapshot).execute().use { res ->
                        assertEquals(200, res.code)
                        assertEquals(304, res.networkResponse?.code)
                        assertNotNull(res.cacheResponse)
                        res.body?.string()
                    }
                    assertEquals("""{"serverVersion":"a1"}""", secondBody)
                    assertEquals(listOf(null, "\"snap-v1\""), seenIfNoneMatch)

                    val reqSecret = Request.Builder()
                        .url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/secret")
                        .build()
                    client.newCall(reqSecret).execute().use { assertEquals(200, it.code) }
                    client.newCall(reqSecret).execute().use { res ->
                        assertEquals(200, res.code)
                        assertNull(res.cacheResponse)
                    }
                    assertEquals(2, noStoreHits.get())
                    assertTrue(cache.size() > 0L)

                    registry.update(urlB, "tok_b", hostId = "b", pairedAtEpochMs = 2L)
                    assertEquals(0L, cache.size())

                    val hostBBody = client.newCall(reqSnapshot).execute().use { res ->
                        assertEquals(200, res.code)
                        assertNull(res.cacheResponse)
                        res.body?.string()
                    }
                    assertEquals("""{"serverVersion":"b1"}""", hostBBody)
                }
            }
        } finally {
            runCatching { cache.close() }
            cacheDir.deleteRecursively()
        }
    }

    @Test
    fun deskRealtimeClientAppliesBoundedJitterToReconnectBackoff() {
        val minClient = DeskRealtimeClient(
            httpClient = OkHttpClient(),
            initialReconnectDelayMs = 1_000L,
            maxReconnectDelayMs = 15_000L,
            jitterRandom = { 0.0 },
        )
        val midClient = DeskRealtimeClient(
            httpClient = OkHttpClient(),
            initialReconnectDelayMs = 1_000L,
            maxReconnectDelayMs = 15_000L,
            jitterRandom = { 0.5 },
        )
        val maxClient = DeskRealtimeClient(
            httpClient = OkHttpClient(),
            initialReconnectDelayMs = 1_000L,
            maxReconnectDelayMs = 15_000L,
            jitterRandom = { 1.0 },
        )

        assertEquals(800L, minClient.computeReconnectBackoffMs(0))
        assertEquals(1_000L, midClient.computeReconnectBackoffMs(0))
        assertEquals(1_200L, maxClient.computeReconnectBackoffMs(0))

        assertEquals(1_600L, minClient.computeReconnectBackoffMs(1))
        assertEquals(2_000L, midClient.computeReconnectBackoffMs(1))
        assertEquals(2_400L, maxClient.computeReconnectBackoffMs(1))

        assertEquals(12_000L, minClient.computeReconnectBackoffMs(5))
        assertEquals(15_000L, midClient.computeReconnectBackoffMs(5))
        assertEquals(15_000L, maxClient.computeReconnectBackoffMs(5))
    }
}
