package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.network.api.ReplyStyleAccount
import com.agentflow.mobile.core.network.api.ReplyStyleIdentity
import com.agentflow.mobile.core.network.api.ReplyStyleResponse
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.domain.repository.PersonalDraftOutcome
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.StyledPersonalDraft
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.OkHttpClient
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import kotlinx.serialization.SerializationException
import org.junit.Assert.assertEquals
import kotlinx.serialization.json.Json
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ReplyStyleBoundaryTest {
    @Test
    fun invalidDraftDoesNotWriteOrDismissTheVerifiedSession() = runBlocking {
        MockWebServer().use { server ->
            val hostRepository = FakeHostRepository()
            val host = requireNotNull(hostRepository.activeProfile.value)
            val registry = ActiveHostRegistry()
            registry.update(host.baseUrl, null, host.id, host.pairedAtEpochMs)
            val retrofit = NetworkModule.provideRetrofit(OkHttpClient(), NetworkModule.provideJson())
                .newBuilder().baseUrl(server.url("/")).build()
            val repository = ReplyStyleRepositoryImpl(
                hostRepository, registry, SessionExpiry(),
                NetworkModule.provideReviewConfigApi(retrofit), NetworkModule.provideReplyStyleApi(retrofit),
            )
            val available = """{"capabilities":{"schema":1,"items":{"personal_assist.reply_style":{"state":"available"}}}}"""
            val identity = """{"accountId":"user:1","deviceId":"device.1"}"""
            val style = """{"accountId":"user:1","styleActive":false,"examples":[]}"""
            val other = """{"accountId":"user:1","deviceId":"device.2"}"""
            for (body in listOf(available, identity, style, identity, available, identity, identity, available, other)) {
                server.enqueue(MockResponse().setBody(body))
            }
            val session = (repository.open(host) as ReplyStyleResult.Ready).session
            assertEquals(ReplyStyleResult.Rejected, session.save("  ") { true })
            assertEquals(ReplyStyleResult.Denied, session.save("valid") { true })
            assertEquals(9, server.requestCount)
            repeat(server.requestCount) { assertEquals("GET", server.takeRequest().method) }
        }
    }

    @Test
    fun draftRequestsSendOnlyTheirContractBodiesAndDiscardChangedExamples() = runBlocking {
        MockWebServer().use { server ->
            val hostRepository = FakeHostRepository()
            val host = requireNotNull(hostRepository.activeProfile.value)
            val registry = ActiveHostRegistry()
            registry.update(host.baseUrl, null, host.id, host.pairedAtEpochMs)
            val retrofit = NetworkModule.provideRetrofit(OkHttpClient(), NetworkModule.provideJson())
                .newBuilder().baseUrl(server.url("/")).build()
            val repository = ReplyStyleRepositoryImpl(
                hostRepository, registry, SessionExpiry(),
                NetworkModule.provideReviewConfigApi(retrofit), NetworkModule.provideReplyStyleApi(retrofit),
            )
            val available = """{"capabilities":{"schema":1,"items":{"personal_assist.reply_style":{"state":"available"}}}}"""
            val identity = """{"accountId":"user:1","deviceId":"device.1"}"""
            val other = """{"accountId":"user:1","deviceId":"device.2"}"""
            fun style(id: String) =
                """{"accountId":"user:1","styleActive":true,"examples":[{"accountId":"user:1","exampleId":"$id"}]}"""
            val created = """{"requestId":"r:1","draft":"감사합니다"}"""
            val styled = """{"requestId":"r:1","styledDraft":"고맙습니다"}"""
            val bodies = listOf(available, identity, style("e1"), identity) +
                listOf(identity, created, identity) +
                listOf(style("e1"), identity, styled, style("e1"), identity) +
                listOf(style("e1"), identity, styled, style("e2"), identity) +
                listOf(style("e1"), other)
            bodies.forEach { server.enqueue(MockResponse().setBody(it)) }

            val session = (repository.open(host) as ReplyStyleResult.Ready).session
            assertEquals(PersonalDraftOutcome.Rejected, session.createDraft("key", " ") { true })
            val draft = (session.createDraft("key", "감사 인사") { true } as PersonalDraftOutcome.Success).value
            assertEquals(
                PersonalDraftOutcome.Success(StyledPersonalDraft("고맙습니다", listOf("e1"))),
                session.applyStyle(draft) { true },
            )
            assertEquals(PersonalDraftOutcome.Refused("style_changed"), session.applyStyle(draft) { true })
            assertEquals(PersonalDraftOutcome.Denied, session.applyStyle(draft) { true })

            val posts = List(server.requestCount) { server.takeRequest() }.filter { it.method == "POST" }
            assertEquals(
                listOf(
                    "/api/personal-assist/drafts",
                    "/api/personal-assist/drafts/r:1/apply-style",
                    "/api/personal-assist/drafts/r:1/apply-style",
                ),
                posts.map { it.path },
            )
            assertEquals(
                listOf("""{"clientRequestId":"key","input":"감사 인사"}""", "{}", "{}"),
                posts.map { it.body.readUtf8() },
            )
        }
    }

    @Test
    fun draftFailuresSeparateAccessLossRefusalAndUnknownResults() {
        fun body(code: String) = """{"error":{"code":"$code"}}"""
        for (status in listOf(401, 403, 503)) {
            assertEquals(PersonalDraftOutcome.Denied, personalDraftFailure(status, body("draft_expired")))
        }
        assertEquals(PersonalDraftOutcome.Rejected, personalDraftFailure(400, body("secret_detected")))
        assertEquals(PersonalDraftOutcome.Rejected, personalDraftFailure(422, body("style_example_too_long")))
        assertEquals(
            PersonalDraftOutcome.Refused("style_facts_unverified"),
            personalDraftFailure(422, body("style_facts_unverified")),
        )
        assertEquals(PersonalDraftOutcome.Refused("style_pending"), personalDraftFailure(409, body("style_pending")))
        assertEquals(PersonalDraftOutcome.Unconfirmed, personalDraftFailure(500, "broken"))
    }

    @Test
    fun privateNoticesAreParsedFromRealtimeFrames() {
        fun parse(type: String, seq: Long = 1L) = DeskRealtimeEventParser.parseFrame(
            """{"type":"events","events":[{"seq":$seq,"type":"$type","payload":{},"sessionId":null,"ts":1766000000000}]}""",
        ).single()
        assertTrue(parse("personal_assist.style_changed") is DeskRealtimeEvent.PersonalStyleChanged)
        assertTrue(parse("personal_assist.access_revoked") is DeskRealtimeEvent.PersonalAccessRevoked)
        val capabilityChanged = parse("personal_assist.capability_changed", seq = 0L)
        assertTrue(capabilityChanged is DeskRealtimeEvent.PersonalCapabilityChanged)
        assertEquals(1766000000000L, capabilityChanged.timestampEpochMs)
    }

    @Test
    fun onlyRefusedExampleWritesCanRetainInput() {
        for (saving in listOf(false, true)) {
            for (code in listOf(401, 403, 503)) assertEquals(ReplyStyleResult.Denied, styleFailure(code, saving))
            for (code in listOf(409, 500)) assertEquals(ReplyStyleResult.Retry, styleFailure(code, saving))
        }
        for (code in listOf(400, 422)) {
            assertEquals(ReplyStyleResult.Rejected, styleFailure(code, true))
            assertEquals(ReplyStyleResult.Retry, styleFailure(code, false))
        }
    }

    @Test
    fun capabilityUnavailableOrMissingDeniesOpenSaveAndRevoke() = runBlocking {
        val unavailableSnapshots = listOf(
            """{"capabilities":{"schema":1,"items":{"personal_assist.reply_style":{"state":"unavailable"}}}}""",
            """{"capabilities":{"schema":1,"items":{}}}""",
            """{"capabilities":{"schema":2,"items":{"personal_assist.reply_style":{"state":"available"}}}}""",
        )
        val available = """{"capabilities":{"schema":1,"items":{"personal_assist.reply_style":{"state":"available"}}}}"""
        val identity = """{"accountId":"user:1","deviceId":"device.1"}"""
        val style = """{"accountId":"user:1","styleActive":false,"examples":[]}"""
        for (blocked in unavailableSnapshots) {
            MockWebServer().use { server ->
                val hostRepository = FakeHostRepository()
                val host = requireNotNull(hostRepository.activeProfile.value)
                val registry = ActiveHostRegistry()
                registry.update(host.baseUrl, null, host.id, host.pairedAtEpochMs)
                val retrofit = NetworkModule.provideRetrofit(OkHttpClient(), NetworkModule.provideJson())
                    .newBuilder().baseUrl(server.url("/")).build()
                val repository = ReplyStyleRepositoryImpl(
                    hostRepository, registry, SessionExpiry(),
                    NetworkModule.provideReviewConfigApi(retrofit), NetworkModule.provideReplyStyleApi(retrofit),
                )
                server.enqueue(MockResponse().setBody(blocked))
                assertEquals(ReplyStyleResult.Denied, repository.open(host))

                for (body in listOf(available, identity, style, identity, blocked, blocked)) {
                    server.enqueue(MockResponse().setBody(body))
                }
                val session = (repository.open(host) as ReplyStyleResult.Ready).session
                assertEquals(ReplyStyleResult.Denied, session.save("감사 예문") { true })
                assertEquals(ReplyStyleResult.Denied, session.revoke { true })
                repeat(server.requestCount) { assertEquals("GET", server.takeRequest().method) }
            }
        }
    }

    @Test
    fun http503OnPersonalAssistDeniesOpenSaveAndRevoke() = runBlocking {
        val available = """{"capabilities":{"schema":1,"items":{"personal_assist.reply_style":{"state":"available"}}}}"""
        val identity = """{"accountId":"user:1","deviceId":"device.1"}"""
        val style = """{"accountId":"user:1","styleActive":false,"examples":[]}"""
        MockWebServer().use { server ->
            val hostRepository = FakeHostRepository()
            val host = requireNotNull(hostRepository.activeProfile.value)
            val registry = ActiveHostRegistry()
            registry.update(host.baseUrl, null, host.id, host.pairedAtEpochMs)
            val retrofit = NetworkModule.provideRetrofit(OkHttpClient(), NetworkModule.provideJson())
                .newBuilder().baseUrl(server.url("/")).build()
            val repository = ReplyStyleRepositoryImpl(
                hostRepository, registry, SessionExpiry(),
                NetworkModule.provideReviewConfigApi(retrofit), NetworkModule.provideReplyStyleApi(retrofit),
            )
            server.enqueue(MockResponse().setBody(available))
            server.enqueue(MockResponse().setResponseCode(503))
            assertEquals(ReplyStyleResult.Denied, repository.open(host))

            for (resp in listOf(
                MockResponse().setBody(available),
                MockResponse().setBody(identity),
                MockResponse().setBody(style),
                MockResponse().setBody(identity),
                MockResponse().setBody(available),
                MockResponse().setBody(identity),
                MockResponse().setResponseCode(503),
                MockResponse().setBody(available),
                MockResponse().setBody(identity),
                MockResponse().setResponseCode(503),
            )) {
                server.enqueue(resp)
            }
            val session = (repository.open(host) as ReplyStyleResult.Ready).session
            assertEquals(ReplyStyleResult.Denied, session.save("감사 예문") { true })
            assertEquals(ReplyStyleResult.Denied, session.revoke { true })
        }
    }

    @Test
    fun personalRealtimeStreamEmitsCapabilityChangedDisconnectAndReconnect() = runBlocking {
        MockWebServer().use { server ->
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            webSocket.send("""{"type":"hello","seq":10}""")
                        }

                        override fun onMessage(webSocket: WebSocket, text: String) {
                            if (text.contains("\"subscribe\"")) {
                                webSocket.send(
                                    """{"type":"events","events":[{"seq":0,"type":"personal_assist.capability_changed","payload":{},"sessionId":null,"ts":1766000000000}]}""",
                                )
                                webSocket.close(1001, "going_away")
                            }
                        }
                    },
                ),
            )
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            webSocket.send("""{"type":"hello","seq":10}""")
                        }
                    },
                ),
            )
            val baseUrl = server.url("/").toString().trimEnd('/')
            val hostRepository = FakeHostRepository()
            val host = requireNotNull(hostRepository.activeProfile.value).copy(baseUrl = baseUrl)
            hostRepository.activeProfile.value = host
            val registry = ActiveHostRegistry()
            registry.update(baseUrl, null, host.id, host.pairedAtEpochMs)
            val client = DeskRealtimeClient(
                httpClient = OkHttpClient(),
                initialReconnectDelayMs = 20L,
                maxReconnectDelayMs = 40L,
            )
            val repo = DeskRealtimeRepositoryImpl(hostRepository, client, registry, SessionExpiry())
            val collected = withTimeout(5_000L) {
                async { repo.observePersonalEvents().take(4).toList() }.await()
            }
            assertEquals("ws_connected", (collected[0] as DeskRealtimeEvent.Reconnected).reason)
            assertTrue(collected[1] is DeskRealtimeEvent.PersonalCapabilityChanged)
            assertTrue(collected[2] is DeskRealtimeEvent.Disconnected)
            assertEquals("ws_reconnected", (collected[3] as DeskRealtimeEvent.Reconnected).reason)
        }
    }

    @Test
    fun personalRealtimeStreamPreservesOrderAndDeliversCapabilityChangedThroughBurst() = runBlocking {
        MockWebServer().use { server ->
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            webSocket.send("""{"type":"hello","seq":1}""")
                        }

                        override fun onMessage(webSocket: WebSocket, text: String) {
                            if (text.contains("\"subscribe\"")) {
                                repeat(80) { index ->
                                    webSocket.send(
                                        """{"type":"events","events":[{"seq":${index + 2},"type":"personal_assist.style_changed","payload":{},"sessionId":null,"ts":1766000000000}]}""",
                                    )
                                }
                                webSocket.send(
                                    """{"type":"events","events":[{"seq":0,"type":"personal_assist.capability_changed","payload":{},"sessionId":null,"ts":1766000000001}]}""",
                                )
                                webSocket.close(1001, "going_away")
                            }
                        }
                    },
                ),
            )
            val baseUrl = server.url("/").toString().trimEnd('/')
            val hostRepository = FakeHostRepository()
            val host = requireNotNull(hostRepository.activeProfile.value).copy(baseUrl = baseUrl)
            hostRepository.activeProfile.value = host
            val registry = ActiveHostRegistry()
            registry.update(baseUrl, null, host.id, host.pairedAtEpochMs)
            val client = DeskRealtimeClient(
                httpClient = OkHttpClient(),
                initialReconnectDelayMs = 20L,
                maxReconnectDelayMs = 40L,
            )
            val repo = DeskRealtimeRepositoryImpl(hostRepository, client, registry, SessionExpiry())
            val collected = withTimeout(5_000L) {
                async { repo.observePersonalEvents().take(83).toList() }.await()
            }
            assertEquals("ws_connected", (collected[0] as DeskRealtimeEvent.Reconnected).reason)
            for (index in 1..80) {
                assertTrue(collected[index] is DeskRealtimeEvent.PersonalStyleChanged)
            }
            assertTrue(collected[81] is DeskRealtimeEvent.PersonalCapabilityChanged)
            assertTrue(collected[82] is DeskRealtimeEvent.Disconnected)
        }
    }

    @Test
    fun personalRealtimeStreamRecoversWithReconnectedAfterInitialHandshakeFailure() = runBlocking {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setResponseCode(503).setBody("unavailable"))
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            webSocket.send("""{"type":"hello","seq":1}""")
                        }
                    },
                ),
            )
            val baseUrl = server.url("/").toString().trimEnd('/')
            val hostRepository = FakeHostRepository()
            val host = requireNotNull(hostRepository.activeProfile.value).copy(baseUrl = baseUrl)
            hostRepository.activeProfile.value = host
            val registry = ActiveHostRegistry()
            registry.update(baseUrl, null, host.id, host.pairedAtEpochMs)
            val client = DeskRealtimeClient(
                httpClient = OkHttpClient(),
                initialReconnectDelayMs = 20L,
                maxReconnectDelayMs = 40L,
            )
            val repo = DeskRealtimeRepositoryImpl(hostRepository, client, registry, SessionExpiry())
            val collected = withTimeout(5_000L) {
                async { repo.observePersonalEvents().take(2).toList() }.await()
            }
            assertTrue(collected[0] is DeskRealtimeEvent.Disconnected)
            assertEquals("ws_connected", (collected[1] as DeskRealtimeEvent.Reconnected).reason)
        }
    }

    @Test
    fun contextRequiresVerifiedAccountAndDevice() {
        val id = Json.decodeFromString<ReplyStyleIdentity>("""{"accountId":"user:1","deviceId":"android.2"}""")
        assertTrue(id.valid)
        assertThrows(SerializationException::class.java) {
            Json.decodeFromString<ReplyStyleIdentity>("""{"accountId":"user:1"}""")
        }
        assertFalse(id.copy(deviceId = "").valid)
        assertFalse(id.copy(accountId = "a/b").valid)
        val own = ReplyStyleResponse("user:1", true, listOf(ReplyStyleAccount("user:1")))
        assertTrue(own.matches(id))
        assertFalse(own.copy(styleActive = false).matches(id))
        assertFalse(own.copy(examples = List(11) { ReplyStyleAccount(id.accountId) }).matches(id))
        assertFalse(own.copy(examples = listOf(ReplyStyleAccount("user:2"))).matches(id))
    }
}
