package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.network.api.ReplyStyleAccount
import com.agentflow.mobile.core.network.api.ReplyStyleIdentity
import com.agentflow.mobile.core.network.api.ReplyStyleResponse
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.domain.repository.PersonalDraftOutcome
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.StyledPersonalDraft
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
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
        fun parse(type: String) = DeskRealtimeEventParser.parseFrame(
            """{"type":"events","events":[{"seq":1,"type":"$type","payload":{},"sessionId":null,"ts":1766000000000}]}""",
        ).single()
        assertTrue(parse("personal_assist.style_changed") is DeskRealtimeEvent.PersonalStyleChanged)
        assertTrue(parse("personal_assist.access_revoked") is DeskRealtimeEvent.PersonalAccessRevoked)
    }

    @Test
    fun onlyRefusedExampleWritesCanRetainInput() {
        for (saving in listOf(false, true)) {
            for (code in listOf(401, 403)) assertEquals(ReplyStyleResult.Denied, styleFailure(code, saving))
            for (code in listOf(409, 500, 503)) assertEquals(ReplyStyleResult.Retry, styleFailure(code, saving))
        }
        for (code in listOf(400, 422)) {
            assertEquals(ReplyStyleResult.Rejected, styleFailure(code, true))
            assertEquals(ReplyStyleResult.Retry, styleFailure(code, false))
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
