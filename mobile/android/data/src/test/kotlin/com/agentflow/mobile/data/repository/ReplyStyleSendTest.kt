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
import java.util.concurrent.atomic.AtomicInteger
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

        @Volatile
        var exampleAfterApply = "e1"

        @Volatile
        var styleAfterApply: MockResponse? = null

        val ownerChecks = AtomicInteger()

        override fun dispatch(request: RecordedRequest): MockResponse {
            val path = request.path.orEmpty().substringBefore('?')
            if (request.method == "POST") posts += path
            if (path.endsWith("/context")) ownerChecks.incrementAndGet()
            val failedStyle = styleAfterApply?.takeIf { path.endsWith("/style") && styleRequests > 0 }
            return failedStyle ?: when {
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
                    """{"accountId":"user:1","styleActive":true,"examples":[{"accountId":"user:1","exampleId":"${if (styleRequests > 0) exampleAfterApply else "e1"}"}]}""",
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

    private fun truncated(status: Int) = MockResponse().setResponseCode(status)
        .setBody("""{"error":{"code":"draft_expired"}}""".padEnd(4096))
        .setSocketPolicy(SocketPolicy.DISCONNECT_DURING_RESPONSE_BODY)

    @Test
    fun aStaleRequestStopsBeforePostingWithoutAnotherOwnerCheck() = withDraft { routes, _, session, draft ->
        val posts = routes.posts.size
        val checks = routes.ownerChecks.get()
        assertEquals(PersonalDraftOutcome.Refused("style_changed"), session.applyStyle(draft) { false })
        assertEquals(checks + 1, routes.ownerChecks.get())
        assertEquals(PersonalDraftOutcome.Refused("draft_cancelled"), session.createDraft("next", "감사 인사") { false })
        assertEquals(checks + 2, routes.ownerChecks.get())
        assertEquals(posts, routes.posts.size)
    }

    @Test
    fun authorityIsCheckedAgainImmediatelyBeforeSending() = withDraft { routes, _, session, draft ->
        val posts = routes.posts.size
        var calls = 0
        assertEquals(PersonalDraftOutcome.Refused("style_changed"), session.applyStyle(draft) { ++calls == 1 })
        assertEquals(2, calls)
        calls = 0
        assertEquals(
            PersonalDraftOutcome.Refused("draft_cancelled"),
            session.createDraft("next", "감사 인사") { ++calls == 1 },
        )
        assertEquals(2, calls)
        assertEquals(posts, routes.posts.size)
    }

    @Test
    fun accessLossIsDeniedEvenWhenItsBodyIsTruncated() {
        val targets = listOf<(Routes, MockResponse) -> Unit>(
            { routes, loss -> routes.applied = loss },
            { routes, loss -> routes.styleAfterApply = loss },
            { routes, loss -> routes.ownerAfterApply = loss },
        )
        for (status in listOf(401, 403, 503)) {
            for (target in targets) {
                withDraft { routes, _, session, draft ->
                    target(routes, truncated(status))
                    assertEquals(PersonalDraftOutcome.Denied, session.applyStyle(draft) { true })
                    assertEquals(1, routes.styleRequests)
                }
            }
        }
    }

    @Test
    fun unreadableExamplesAfterApplyingAlwaysVerifyTheOwner() {
        val failures = listOf(
            MockResponse().setResponseCode(500),
            MockResponse().setResponseCode(422),
            MockResponse().setBody("broken"),
            truncated(200),
            MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST),
        )
        val owners = listOf(
            null to PersonalDraftOutcome.Unconfirmed,
            MockResponse().setResponseCode(500) to PersonalDraftOutcome.Unconfirmed,
            MockResponse().setBody("broken") to PersonalDraftOutcome.Unconfirmed,
            MockResponse().setResponseCode(403) to PersonalDraftOutcome.Denied,
            MockResponse().setBody("""{"accountId":"user:2","deviceId":"device.1"}""") to PersonalDraftOutcome.Denied,
        )
        for (failure in failures) {
            for ((verification, expected) in owners) {
                withDraft { routes, _, session, draft ->
                    val checks = routes.ownerChecks.get()
                    routes.styleAfterApply = failure
                    routes.ownerAfterApply = verification
                    assertEquals(expected, session.applyStyle(draft) { true })
                    assertEquals(checks + 2, routes.ownerChecks.get())
                    assertEquals(1, routes.styleRequests)
                }
            }
        }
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
    fun authorityLostDuringTheOwnerCheckSendsNoExampleWrite() {
        val writes = listOf<suspend (ReplyStyleSession, () -> Boolean) -> ReplyStyleResult>(
            { session, isCurrent -> session.save("감사 예문", isCurrent) },
            { session, isCurrent -> session.revoke(isCurrent) },
        )
        for (write in writes) {
            withDraft { routes, _, session, _ ->
                val before = routes.posts.size
                val gate = Gate()
                routes.gate = gate
                var current = true
                val request = async { write(session) { current } }
                gate.entered.await()
                current = false
                gate.release.countDown()
                assertEquals(ReplyStyleResult.Retry, request.await())
                assertEquals(before, routes.posts.size)
            }
        }
    }

    @Test
    fun changedExamplesSurviveAFailedFinalOwnerCheck() {
        val failures = listOf(
            MockResponse().setResponseCode(500),
            MockResponse().setBody("broken"),
            MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST),
        )
        for (failure in failures) {
            withDraft { routes, _, session, draft ->
                routes.exampleAfterApply = "e2"
                routes.ownerAfterApply = failure
                assertEquals(PersonalDraftOutcome.Refused("style_changed"), session.applyStyle(draft) { true })
                assertEquals(1, routes.styleRequests)
            }
        }
    }

    @Test
    fun permissionLossOverridesChangedExamples() {
        val losses = listOf(
            MockResponse().setResponseCode(403),
            MockResponse().setBody("""{"accountId":"user:2","deviceId":"device.1"}"""),
        )
        for (loss in losses) {
            withDraft { routes, _, session, draft ->
                routes.exampleAfterApply = "e2"
                routes.ownerAfterApply = loss
                assertEquals(PersonalDraftOutcome.Denied, session.applyStyle(draft) { true })
            }
        }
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
