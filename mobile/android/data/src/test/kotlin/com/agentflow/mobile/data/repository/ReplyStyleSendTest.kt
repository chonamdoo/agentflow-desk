package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.repository.PersonalDraftOutcome
import com.agentflow.mobile.domain.repository.PersonalDraftSource
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okhttp3.mockwebserver.SocketPolicy
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ReplyStyleSendTest {
    private class Gate {
        val entered = CompletableDeferred<Unit>()
        val release = CountDownLatch(1)
    }

    private class Routes : Dispatcher() {
        val posts = CopyOnWriteArrayList<String>()

        @Volatile
        var gate: Gate? = null

        @Volatile
        var applied = MockResponse().setBody("""{"requestId":"r:1","styledDraft":"고맙습니다"}""")

        @Volatile
        var ownerAfterApply: MockResponse? = null

        override fun dispatch(request: RecordedRequest): MockResponse {
            val path = request.path.orEmpty().substringBefore('?')
            if (request.method == "POST") posts += path
            return when {
                path.endsWith("/apply-style") -> applied
                path.endsWith("/drafts") -> MockResponse().setBody("""{"requestId":"r:1","draft":"감사합니다"}""")
                path.endsWith("/context") -> {
                    gate?.let {
                        it.entered.complete(Unit)
                        it.release.await(5, TimeUnit.SECONDS)
                    }
                    ownerAfterApply?.takeIf { posts.any { post -> post.endsWith("/apply-style") } }
                        ?: MockResponse().setBody("""{"accountId":"user:1","deviceId":"device.1"}""")
                }
                path.endsWith("/style") -> MockResponse().setBody(
                    """{"accountId":"user:1","styleActive":true,"examples":[{"accountId":"user:1","exampleId":"e1"}]}""",
                )
                else -> MockResponse().setBody(
                    """{"capabilities":{"schema":1,"items":{"personal_assist.reply_style":{"state":"available"}}}}""",
                )
            }
        }

        val styleRequests: Int get() = posts.count { it.endsWith("/apply-style") }
    }

    private fun withDraft(
        block: suspend CoroutineScope.(Routes, ActiveHostRegistry, ReplyStyleSession, PersonalDraftSource) -> Unit,
    ) = runBlocking {
        MockWebServer().use { server ->
            val routes = Routes()
            server.dispatcher = routes
            val hosts = FakeHostRepository()
            val host = requireNotNull(hosts.activeProfile.value)
            val registry = ActiveHostRegistry()
            registry.update(host.baseUrl, null, host.id, host.pairedAtEpochMs)
            val retrofit = NetworkModule.provideRetrofit(OkHttpClient(), NetworkModule.provideJson())
                .newBuilder().baseUrl(server.url("/")).build()
            val repository = ReplyStyleRepositoryImpl(
                hosts, registry, SessionExpiry(),
                NetworkModule.provideReviewConfigApi(retrofit), NetworkModule.provideReplyStyleApi(retrofit),
            )
            val session = (repository.open(host) as ReplyStyleResult.Ready).session
            val draft = (session.createDraft("key", "감사 인사") { true } as PersonalDraftOutcome.Success).value
            assertEquals(session.access, draft.access)
            block(routes, registry, session, draft)
        }
    }

    @Test
    fun cancellationDuringTheOwnerCheckSendsNoStyleRequest() = withDraft { routes, _, session, draft ->
        val gate = Gate()
        routes.gate = gate
        val request = async { session.applyStyle(draft) { true } }
        gate.entered.await()
        request.cancel()
        gate.release.countDown()
        request.join()
        assertTrue(request.isCancelled)
        assertEquals(0, routes.styleRequests)
    }

    @Test
    fun aDraftChangedDuringTheOwnerCheckSendsNoStyleRequest() = withDraft { routes, _, session, draft ->
        val gate = Gate()
        routes.gate = gate
        var current = true
        val request = async { session.applyStyle(draft) { current } }
        gate.entered.await()
        current = false
        gate.release.countDown()
        assertEquals(PersonalDraftOutcome.Refused("style_changed"), request.await())
        assertEquals(0, routes.styleRequests)
    }

    @Test
    fun authorityLostDuringTheOwnerCheckSendsNoDraftRequest() = withDraft { routes, _, session, _ ->
        val before = routes.posts.size
        val gate = Gate()
        routes.gate = gate
        var current = true
        val request = async { session.createDraft("next", "감사 인사") { current } }
        gate.entered.await()
        current = false
        gate.release.countDown()
        assertEquals(PersonalDraftOutcome.Refused("draft_cancelled"), request.await())
        assertEquals(before, routes.posts.size)
    }

    @Test
    fun accessRevokedDuringTheOwnerCheckSendsNoStyleRequest() = withDraft { routes, registry, session, draft ->
        val gate = Gate()
        routes.gate = gate
        val request = async { session.applyStyle(draft) { true } }
        gate.entered.await()
        registry.notifyUnauthorized(requireNotNull(registry.snapshot()))
        gate.release.countDown()
        assertEquals(PersonalDraftOutcome.Denied, request.await())
        assertEquals(0, routes.styleRequests)
    }

    @Test
    fun aDraftFromAnotherSessionSendsNoStyleRequest() = withDraft { routes, _, session, draft ->
        val other = PersonalDraftSource(draft.requestId, draft.body, Unit)
        assertEquals(PersonalDraftOutcome.Denied, session.applyStyle(other) { true })
        assertEquals(0, routes.styleRequests)
    }

    @Test
    fun aTerminalRefusalSurvivesAFailedOwnerCheck() {
        val failures = listOf(
            MockResponse().setResponseCode(500),
            MockResponse().setBody("broken"),
            MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST),
        )
        for (failure in failures) {
            withDraft { routes, _, session, draft ->
                routes.applied = MockResponse().setResponseCode(422)
                    .setBody("""{"error":{"code":"style_facts_unverified"}}""")
                routes.ownerAfterApply = failure
                assertEquals(
                    PersonalDraftOutcome.Refused("style_facts_unverified"),
                    session.applyStyle(draft) { true },
                )
                assertEquals(1, routes.styleRequests)
            }
        }
    }

    @Test
    fun aChangedOwnerOverridesATerminalRefusal() = withDraft { routes, _, session, draft ->
        routes.applied = MockResponse().setResponseCode(422)
            .setBody("""{"error":{"code":"style_facts_unverified"}}""")
        routes.ownerAfterApply = MockResponse().setBody("""{"accountId":"user:2","deviceId":"device.1"}""")
        assertEquals(PersonalDraftOutcome.Denied, session.applyStyle(draft) { true })
        assertEquals(1, routes.styleRequests)
    }
}
