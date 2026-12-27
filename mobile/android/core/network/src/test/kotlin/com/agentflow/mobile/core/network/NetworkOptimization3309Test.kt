package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.RealtimeConnectionIdStore
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.OkHttpClient
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkOptimization3309Test {

    @Test
    fun noDiskCacheConfiguredOnProvidedOkHttpClient() {
        val registry = ActiveHostRegistry()
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        assertNull(client.cache)
    }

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
    fun terminatedHubJoinCompletesWithoutHangingAndCleansUpRefCount() = runBlocking {
        val upgrades = AtomicInteger(0)
        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    upgrades.incrementAndGet()
                    return MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}""")
                }
            }
            server.start()
            val baseUrl = server.url("/").toString().trimEnd('/')
            val client = DeskRealtimeClient(
                httpClient = OkHttpClient(),
                initialReconnectDelayMs = 20L,
                maxReconnectDelayMs = 40L,
            )

            withTimeout(5_000L) {
                val results = List(3) {
                    launch {
                        val events = client.observeEvents(baseUrl, "tok_revoked").toList()
                        assertTrue(events.isEmpty())
                    }
                }
                results.forEach { it.join() }
            }
            assertEquals(0, client.activeHubCount())
            assertTrue(upgrades.get() >= 1)
        }
    }

    @Test
    fun bufferOverflowForcesReconnectWithoutAdvancingLastSeenSeq() = runBlocking {
        val subscribeFrames = CopyOnWriteArrayList<String>()
        val connectionCount = AtomicInteger(0)
        val reconnected = CompletableDeferred<Unit>()
        val overflowObserved = CompletableDeferred<Unit>()

        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    val conn = connectionCount.incrementAndGet()
                    return MockResponse().withWebSocketUpgrade(
                        object : WebSocketListener() {
                            override fun onOpen(webSocket: WebSocket, response: Response) {
                                webSocket.send("""{"type":"hello","seq":100}""")
                            }

                            override fun onMessage(webSocket: WebSocket, text: String) {
                                subscribeFrames.add(text)
                                if (conn == 1) {
                                    val batch = (101..120).joinToString(",") { seq ->
                                        """{"seq":$seq,"type":"bots.estop.updated","ts":1764755172000,"payload":{"estop":true}}"""
                                    }
                                    webSocket.send("""{"type":"events","events":[$batch]}""")
                                } else {
                                    reconnected.complete(Unit)
                                }
                            }
                        },
                    )
                }
            }
            server.start()

            val baseUrl = server.url("/").toString().trimEnd('/')
            val client = DeskRealtimeClient(
                httpClient = OkHttpClient(),
                initialReconnectDelayMs = 20L,
                maxReconnectDelayMs = 40L,
                jitterRandom = { 0.5 },
                eventBufferCapacity = 1,
            )

            val job = launch {
                client.observeEvents(baseUrl, "tok_overflow").collect { ev ->
                    if (ev is DeskRealtimeEvent.EstopChanged) {
                        overflowObserved.complete(Unit)
                        delay(500L)
                    }
                }
            }
            try {
                withTimeout(5_000L) {
                    overflowObserved.await()
                    reconnected.await()
                }
                assertTrue(subscribeFrames.size >= 2)
                assertEquals("""{"type":"subscribe","fromSeq":100}""", subscribeFrames[0])
                assertEquals("""{"type":"subscribe","fromSeq":100}""", subscribeFrames[1])
            } finally {
                job.cancelAndJoin()
            }
            assertEquals(0, client.activeHubCount())
        }
    }

    @Test
    fun parsesExpandedServerRealtimeEvents() {
        val types = listOf(
            "session.created",
            "session.archived",
            "session.finished",
            "session.failed",
            "session.needs_input",
            "session.queue.updated",
            "session.todo_plan.changed",
            "session.pr_feedback",
            "message.queued",
            "message.dequeued",
            "message.edited",
            "agent.turn.started",
            "conflict.resolved",
            "checkpoint.created",
            "bot.created",
            "bot.updated",
            "bot.run.started",
            "projects.reordered",
            "project.created",
            "project.archived",
            "project.removed",
            "project.github_disconnected",
            "af.delegation.started",
            "github.updated",
            "git.updated",
            "issue.created",
            "pr.updated",
            "qa.passed",
            "factory.step",
        )
        for (type in types) {
            val raw = """{"type":"$type","sessionId":"s1","projectId":"p1","botId":"b1","ts":1764755172000}"""
            val parsed = DeskRealtimeEventParser.parseFrame(raw)
            assertEquals("Expected event for $type", 1, parsed.size)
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
