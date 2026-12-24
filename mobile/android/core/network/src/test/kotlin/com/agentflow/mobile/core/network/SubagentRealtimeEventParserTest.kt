package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.core.network.dto.StopSubagentRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.RealtimeConnectionIdStore
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SubagentRealtimeEventParserTest {
    @Test
    fun rejectsMalformedOrCompletedControlIdFailClosed() {
        val paddedControlRaw = """
            {
              "type": "agent.item.updated",
              "sessionId": "sess-1",
              "payload": {
                "item": {
                  "id": "sub-padded",
                  "kind": "subagent",
                  "status": "in_progress",
                  "childThreadId": "child-1",
                  "controllable": true,
                  "controlId": " ctrl-with-space "
                }
              }
            }
        """.trimIndent()
        val padded = DeskRealtimeEventParser.parseFrame(paddedControlRaw).single() as DeskRealtimeEvent.SubagentItemUpdated
        assertFalse(padded.item.controllable)
        assertNull(padded.item.controlId)
        assertFalse(padded.item.hasValidControlId)

        val completedRaw = """
            {
              "type": "agent.item.completed",
              "sessionId": "sess-1",
              "payload": {
                "item": {
                  "id": "sub-done",
                  "kind": "subagent",
                  "status": "cancelled",
                  "childThreadId": "child-1",
                  "controllable": true,
                  "controlId": "ctrl-should-strip"
                }
              }
            }
        """.trimIndent()
        val completed = DeskRealtimeEventParser.parseFrame(completedRaw).single() as DeskRealtimeEvent.SubagentItemUpdated
        assertEquals(SubagentStatus.CANCELLED, completed.item.status)
        assertFalse(completed.item.controllable)
        assertNull(completed.item.controlId)
    }

    @Test
    fun attachesConnectionIdHeaderToSessionReadsAndStopAndClearsOnDisconnectReconnectAndCancel() = runBlocking {
        val firstWs = AtomicReference<WebSocket?>(null)
        val firstConnected = CompletableDeferred<DeskRealtimeEvent.Reconnected>()
        val disconnected = CompletableDeferred<DeskRealtimeEvent.Disconnected>()
        val reconnected = CompletableDeferred<DeskRealtimeEvent.Reconnected>()
        val wsAttempt = java.util.concurrent.atomic.AtomicInteger(0)
        val capturedHeadersByPath = java.util.concurrent.ConcurrentHashMap<String, List<String>>()
        val capturedStopBody = AtomicReference<String?>(null)
        val reconnectGate = CountDownLatch(1)

        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    val path = request.path.orEmpty()
                    if (path == "/ws") {
                        val attempt = wsAttempt.incrementAndGet()
                        if (attempt == 2) {
                            reconnectGate.await(5, TimeUnit.SECONDS)
                        }
                        val connId = if (attempt == 1) {
                            "wsc_11111111111111111111111111111111"
                        } else {
                            "wsc_22222222222222222222222222222222"
                        }
                        return MockResponse().withWebSocketUpgrade(
                            object : WebSocketListener() {
                                override fun onOpen(webSocket: WebSocket, response: Response) {
                                    if (attempt == 1) firstWs.set(webSocket)
                                    webSocket.send(
                                        """{"type":"hello","protocolVersion":1,"seq":$attempt,"connectionId":"$connId"}""",
                                    )
                                }
                            },
                        )
                    }
                    capturedHeadersByPath[path] = request.headers.values(RealtimeConnectionIdStore.HEADER_NAME)
                    if (path == "/api/sessions/s1/subagents/stop") {
                        capturedStopBody.set(request.body.readUtf8())
                        return MockResponse().setResponseCode(202).setBody("""{"status":"requested"}""")
                    }
                    return MockResponse().setResponseCode(200).setBody("""{"ok":true}""")
                }
            }
            server.start()

            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            registry.update(baseUrl, "cds_standard_token", hostId = "h1", pairedAtEpochMs = 100L)
            val binding = requireNotNull(registry.snapshot()).binding
            val store = RealtimeConnectionIdStore()
            val interceptor = DynamicHostInterceptor(registry, store)
            val httpClient = OkHttpClient.Builder().addInterceptor(interceptor).build()
            val realtimeClient = DeskRealtimeClient(
                httpClient = httpClient,
                connectionIdStore = store,
                initialReconnectDelayMs = 20L,
                maxReconnectDelayMs = 40L,
            )

            httpClient.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/sessions/before-ws").build(),
            ).execute().use { assertEquals(200, it.code) }
            assertEquals(emptyList<String>(), capturedHeadersByPath["/api/sessions/before-ws"])

            val collectJob = launch {
                realtimeClient.observeSessionEvents(
                    baseUrl = baseUrl,
                    bearerToken = "cds_standard_token",
                    binding = binding,
                ).collect { ev ->
                    when (ev) {
                        is DeskRealtimeEvent.Reconnected -> {
                            if (ev.reason == "ws_connected" && !firstConnected.isCompleted) {
                                firstConnected.complete(ev)
                            } else if (ev.reason == "ws_reconnected" && !reconnected.isCompleted) {
                                reconnected.complete(ev)
                            }
                        }
                        is DeskRealtimeEvent.Disconnected -> {
                            if (!disconnected.isCompleted) disconnected.complete(ev)
                        }
                        else -> Unit
                    }
                }
            }

            try {
                val firstEv = withTimeout(5_000L) { firstConnected.await() }
                assertTrue(firstEv.hasConnectionId)
                assertEquals("wsc_11111111111111111111111111111111", store.current(binding))
                assertFalse(store.toString().contains("wsc_1111"))

                val readPaths = listOf(
                    "api/sessions/s1",
                    "api/sessions/s1/snapshot?turns=1&countEarlier=false",
                    "api/sessions/s1/threads/t1/items",
                )
                for (path in readPaths) {
                    httpClient.newCall(
                        Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}$path").build(),
                    ).execute().use { assertEquals(200, it.code) }
                    assertEquals(
                        listOf("wsc_11111111111111111111111111111111"),
                        capturedHeadersByPath["/$path"],
                    )
                }

                val stopJson = Json.encodeToString(StopSubagentRequestDto(itemId = "sub-1", controlId = "ctrl-1"))
                httpClient.newCall(
                    Request.Builder()
                        .url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/sessions/s1/subagents/stop")
                        .post(stopJson.toRequestBody("application/json; charset=utf-8".toMediaType()))
                        .build(),
                ).execute().use { assertEquals(202, it.code) }
                assertEquals(
                    listOf("wsc_11111111111111111111111111111111"),
                    capturedHeadersByPath["/api/sessions/s1/subagents/stop"],
                )
                assertEquals("""{"itemId":"sub-1","controlId":"ctrl-1"}""", capturedStopBody.get())

                firstWs.get()?.close(1000, "drop")
                withTimeout(5_000L) { disconnected.await() }
                assertNull(store.current(binding))

                httpClient.newCall(
                    Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/sessions/while-disconnected").build(),
                ).execute().use { assertEquals(200, it.code) }
                assertEquals(emptyList<String>(), capturedHeadersByPath["/api/sessions/while-disconnected"])

                reconnectGate.countDown()
                val secondEv = withTimeout(5_000L) { reconnected.await() }
                assertTrue(secondEv.hasConnectionId)
                assertEquals("wsc_22222222222222222222222222222222", store.current(binding))

                httpClient.newCall(
                    Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/sessions/after-reconnect").build(),
                ).execute().use { assertEquals(200, it.code) }
                assertEquals(
                    listOf("wsc_22222222222222222222222222222222"),
                    capturedHeadersByPath["/api/sessions/after-reconnect"],
                )
            } finally {
                collectJob.cancelAndJoin()
            }
            assertNull(store.current(binding))
        }
    }

    @Test
    fun omitsConnectionIdOnReadonlyAndClearsOnHostSwitchAndAuthLoss401And403() = runBlocking {
        val serverA = MockWebServer()
        val serverB = MockWebServer()
        val connectedWithoutId = CompletableDeferred<DeskRealtimeEvent.Reconnected>()
        val capturedA = java.util.concurrent.ConcurrentHashMap<String, List<String>>()
        val capturedB = java.util.concurrent.ConcurrentHashMap<String, List<String>>()

        serverA.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path.orEmpty()
                if (path == "/ws") {
                    return MockResponse().withWebSocketUpgrade(
                        object : WebSocketListener() {
                            override fun onOpen(webSocket: WebSocket, response: Response) {
                                webSocket.send("""{"type":"hello","protocolVersion":1,"seq":1}""")
                            }
                        },
                    )
                }
                capturedA[path] = request.headers.values(RealtimeConnectionIdStore.HEADER_NAME)
                return when (path) {
                    "/api/sessions/s1/subagents/stop" -> MockResponse().setResponseCode(403).setBody("""{"error":{"code":"forbidden"}}""")
                    "/api/sessions/s1/unauth" -> MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}""")
                    else -> MockResponse().setResponseCode(200).setBody("""{"ok":true}""")
                }
            }
        }
        serverB.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                capturedB[request.path.orEmpty()] = request.headers.values(RealtimeConnectionIdStore.HEADER_NAME)
                return MockResponse().setResponseCode(200).setBody("""{"ok":true}""")
            }
        }
        serverA.start()
        serverB.start()
        try {
            val baseA = serverA.url("/").toString().trimEnd('/')
            val baseB = serverB.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            registry.update(baseA, "cds_a", hostId = "a", pairedAtEpochMs = 1L)
            val bindingA = requireNotNull(registry.snapshot()).binding
            val store = RealtimeConnectionIdStore()
            val interceptor = DynamicHostInterceptor(registry, store)
            val httpClient = OkHttpClient.Builder().addInterceptor(interceptor).build()
            val realtimeClient = DeskRealtimeClient(httpClient = httpClient, connectionIdStore = store)

            val readonlyJob = launch {
                realtimeClient.observeSessionEvents(
                    baseUrl = baseA,
                    bearerToken = "cds_a",
                    binding = bindingA,
                    allowConnectionId = true,
                ).collect { ev ->
                    if (ev is DeskRealtimeEvent.Reconnected && !connectedWithoutId.isCompleted) {
                        connectedWithoutId.complete(ev)
                    }
                }
            }
            try {
                val ev = withTimeout(5_000L) { connectedWithoutId.await() }
                assertFalse(ev.hasConnectionId)
                assertNull(store.current(bindingA))
                httpClient.newCall(
                    Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/sessions/readonly-check").build(),
                ).execute().use { assertEquals(200, it.code) }
                assertEquals(emptyList<String>(), capturedA["/api/sessions/readonly-check"])
            } finally {
                readonlyJob.cancelAndJoin()
            }

            val owner403 = Any()
            store.update(owner403, bindingA, "wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
            assertEquals("wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", store.current(bindingA))
            httpClient.newCall(
                Request.Builder()
                    .url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/sessions/s1/subagents/stop")
                    .post("""{"itemId":"sub-1","controlId":"ctrl-1"}""".toRequestBody("application/json; charset=utf-8".toMediaType()))
                    .build(),
            ).execute().use { assertEquals(403, it.code) }
            assertNull(store.current(bindingA))

            val owner401 = Any()
            store.update(owner401, bindingA, "wsc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
            httpClient.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/sessions/s1/unauth").build(),
            ).execute().use { assertEquals(401, it.code) }
            assertNull(store.current(bindingA))

            registry.update(baseA, "cds_a_fresh", hostId = "a", pairedAtEpochMs = 2L)
            val freshBindingA = requireNotNull(registry.snapshot()).binding
            val ownerSwitch = Any()
            store.update(ownerSwitch, freshBindingA, "wsc_cccccccccccccccccccccccccccccccc")
            assertFalse(store.update(Any(), null, "wsc_dddddddddddddddddddddddddddddddd"))
            httpClient.newCall(
                Request.Builder().url(serverB.url("/api/sessions/other-host")).build(),
            ).execute().use { assertEquals(200, it.code) }
            assertEquals(emptyList<String>(), capturedB["/api/sessions/other-host"])

            registry.update(baseB, "cds_b", hostId = "b", pairedAtEpochMs = 3L)
            assertNull(store.current(requireNotNull(registry.snapshot()).binding))
            httpClient.newCall(
                Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/sessions/after-switch").build(),
            ).execute().use { assertEquals(200, it.code) }
            assertEquals(emptyList<String>(), capturedB["/api/sessions/after-switch"])
        } finally {
            serverA.shutdown()
            serverB.shutdown()
        }
    }

    @Test
    fun doesNotBorrowNonSessionWsConnectionIdAndEnforcesReadonlyGate() = runBlocking {
        val personalConnected = CompletableDeferred<DeskRealtimeEvent.Reconnected>()
        val readonlySessionConnected = CompletableDeferred<DeskRealtimeEvent.Reconnected>()
        val capturedHeadersByPath = java.util.concurrent.ConcurrentHashMap<String, List<String>>()

        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    val path = request.path.orEmpty()
                    if (path == "/ws") {
                        return MockResponse().withWebSocketUpgrade(
                            object : WebSocketListener() {
                                override fun onOpen(webSocket: WebSocket, response: Response) {
                                    webSocket.send(
                                        """{"type":"hello","protocolVersion":1,"seq":1,"connectionId":"wsc_99999999999999999999999999999999"}""",
                                    )
                                }
                            },
                        )
                    }
                    capturedHeadersByPath[path] = request.headers.values(RealtimeConnectionIdStore.HEADER_NAME)
                    return MockResponse().setResponseCode(200).setBody("""{"ok":true}""")
                }
            }
            server.start()

            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            registry.update(baseUrl, "cds_token", hostId = "h1", pairedAtEpochMs = 10L)
            val binding = requireNotNull(registry.snapshot()).binding
            val store = RealtimeConnectionIdStore()
            val interceptor = DynamicHostInterceptor(registry, store)
            val httpClient = OkHttpClient.Builder().addInterceptor(interceptor).build()
            val realtimeClient = DeskRealtimeClient(httpClient = httpClient, connectionIdStore = store)

            val personalJob = launch {
                realtimeClient.observePersonalEvents(
                    baseUrl = baseUrl,
                    bearerToken = "cds_token",
                    binding = binding,
                    allowConnectionId = true,
                ).collect { ev ->
                    if (ev is DeskRealtimeEvent.Reconnected && !personalConnected.isCompleted) {
                        personalConnected.complete(ev)
                    }
                }
            }
            val readonlySessionJob = launch {
                realtimeClient.observeSessionEvents(
                    baseUrl = baseUrl,
                    bearerToken = "cds_token",
                    binding = binding,
                    allowConnectionId = false,
                ).collect { ev ->
                    if (ev is DeskRealtimeEvent.Reconnected && !readonlySessionConnected.isCompleted) {
                        readonlySessionConnected.complete(ev)
                    }
                }
            }
            try {
                val personalEv = withTimeout(5_000L) { personalConnected.await() }
                val readonlyEv = withTimeout(5_000L) { readonlySessionConnected.await() }
                assertFalse(personalEv.hasConnectionId)
                assertFalse(readonlyEv.hasConnectionId)
                assertNull(store.current(binding))

                httpClient.newCall(
                    Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/sessions/no-borrow").build(),
                ).execute().use { assertEquals(200, it.code) }
                assertEquals(emptyList<String>(), capturedHeadersByPath["/api/sessions/no-borrow"])
            } finally {
                personalJob.cancelAndJoin()
                readonlySessionJob.cancelAndJoin()
            }
        }
    }
}
