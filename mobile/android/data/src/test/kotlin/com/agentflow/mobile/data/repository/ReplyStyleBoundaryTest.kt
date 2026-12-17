package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.api.ReplyStyleAccount
import com.agentflow.mobile.core.network.api.ReplyStyleIdentity
import com.agentflow.mobile.core.network.api.ReplyStyleResponse
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.SessionExpiry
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
            assertEquals(ReplyStyleResult.Rejected, session.save("  "))
            assertEquals(ReplyStyleResult.Denied, session.save("valid"))
            assertEquals(9, server.requestCount)
            repeat(server.requestCount) { assertEquals("GET", server.takeRequest().method) }
        }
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
