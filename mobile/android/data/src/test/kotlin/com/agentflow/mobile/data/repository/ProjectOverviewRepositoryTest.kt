package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.api.ProjectOverviewApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.ProjectBot
import com.agentflow.mobile.domain.repository.ProjectGithubCount
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

private const val FETCHED_AT = "2026-12-23T00:00:00Z"

class ProjectOverviewRepositoryTest {
    private val server = MockWebServer()
    private lateinit var hosts: FakeHostRepository
    private lateinit var sessionExpiry: SessionExpiry
    private lateinit var host: HostProfile
    private lateinit var repository: ProjectOverviewRepositoryImpl

    @Before
    fun setUp() {
        server.start()
        hosts = FakeHostRepository()
        sessionExpiry = SessionExpiry()
        host = requireNotNull(hosts.activeProfile.value).copy(
            baseUrl = server.url("/").toString().trimEnd('/'),
            scope = MobileScope.MOBILE_READONLY.wire,
        )
        hosts.activeProfile.value = host
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, "tok-1", host.id, host.pairedAtEpochMs) }
        val json = NetworkModule.provideJson()
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideRetrofit(client, json).create(ProjectOverviewApi::class.java)
        repository = ProjectOverviewRepositoryImpl(hosts, registry, api, sessionExpiry, json)
    }

    @After
    fun tearDown() {
        server.shutdown()
    }

    private fun answer(body: String, code: Int = 200) {
        server.enqueue(MockResponse().setResponseCode(code).setBody(body))
    }

    private fun list(
        key: String,
        states: List<String>,
        connected: Boolean = true,
        lastSyncAt: String? = FETCHED_AT,
        lastError: String? = null,
    ): String {
        val rows = states.joinToString(",") { """{"state":"$it","number":1,"title":"t"}""" }
        val synced = lastSyncAt?.let { "\"$it\"" } ?: "null"
        val failed = lastError?.let { "\"$it\"" } ?: "null"
        val sync = if (lastSyncAt == null && lastError == null) "null" else """{"lastSyncAt":$synced,"lastError":$failed}"""
        val message = if (connected) "null" else "\"로그인이 필요합니다\""
        return """{"connection":{"connected":$connected,"message":$message},"sync":$sync,"$key":[$rows]}"""
    }

    private suspend fun issues(known: Boolean = true) = repository.openIssues(host, "p1", known)

    @Test
    fun onlyOpenIssuesAndOpenOrDraftPullsAreCounted() = runTest {
        answer(list("issues", listOf("open", "open", "closed")))
        answer(list("prs", listOf("open", "draft", "merged", "closed")))

        assertEquals(ProjectGithubCount.Counted(2, atLeast = false, syncFailed = false, syncedAt = FETCHED_AT), issues().getOrThrow())
        assertEquals(
            ProjectGithubCount.Counted(2, atLeast = false, syncFailed = false, syncedAt = FETCHED_AT),
            repository.openPulls(host, "p1", true).getOrThrow(),
        )
        assertEquals("/api/projects/p1/github/issues", server.takeRequest().path)
        assertEquals("/api/projects/p1/github/prs", server.takeRequest().path)
    }

    @Test
    fun aFullSyncWindowIsReportedAsALowerBound() = runTest {
        answer(list("issues", List(100) { if (it < 50) "open" else "closed" }))

        assertEquals(ProjectGithubCount.Counted(50, atLeast = true, syncFailed = false, syncedAt = FETCHED_AT), issues().getOrThrow())
    }

    @Test
    fun anEmptyCacheIsNotZeroUntilItWasSynced() = runTest {
        answer(list("issues", emptyList(), lastSyncAt = null))
        answer(list("issues", emptyList(), lastSyncAt = null))
        answer(list("issues", emptyList(), lastSyncAt = null, lastError = "rate limited"))
        answer(list("issues", emptyList(), connected = false))
        answer(list("issues", emptyList()))

        assertEquals(ProjectGithubCount.NeverSynced, issues().getOrThrow())
        assertEquals(ProjectGithubCount.NotConnected(null), issues(known = false).getOrThrow())
        assertEquals(ProjectGithubCount.SyncFailed("rate limited"), issues().getOrThrow())
        assertEquals(ProjectGithubCount.NotConnected("로그인이 필요합니다"), issues().getOrThrow())
        assertEquals(ProjectGithubCount.Counted(0, atLeast = false, syncFailed = false, syncedAt = FETCHED_AT), issues().getOrThrow())
    }

    @Test
    fun aFailedOrIncompleteAnswerNeverBecomesZero() = runTest {
        answer("""{"error":{"code":"internal","message":"boom"}}""", code = 500)
        answer("""{"connection":{"connected":true}}""")

        assertTrue(issues().isFailure)
        assertTrue(issues().isFailure)
    }

    @Test
    fun aDisconnectedProjectWithCachedCountDoesNotLookLive() = runTest {
        answer(list("issues", emptyList()))

        assertEquals(
            ProjectGithubCount.NotConnected(
                reason = null,
                previous = ProjectGithubCount.Counted(0, atLeast = false, syncFailed = false, syncedAt = FETCHED_AT),
            ),
            issues(known = false).getOrThrow(),
        )
    }

    @Test
    fun qaNodeIsRejectedAndUnauthorizedExpiresSession() = runTest {
        val qaHost = host.copy(scope = MobileScope.QA_NODE.wire)
        hosts.activeProfile.value = qaHost
        listOf(
            repository.openIssues(qaHost, "p1", true),
            repository.openPulls(qaHost, "p1", true),
            repository.bots(qaHost, "p1"),
        ).forEach { result ->
            val err = result.exceptionOrNull() as ParityFailureException
            assertEquals("forbidden", err.code)
            assertEquals(403, err.httpStatus)
        }
        assertEquals(0, server.requestCount)

        hosts.activeProfile.value = host
        answer("""{"error":{"code":"unauthorized","message":"expired"}}""", code = 401)
        assertTrue(issues().exceptionOrNull() is UnauthorizedSessionException)
        assertTrue(sessionExpiry.isExpired(host))
        assertEquals(1, server.requestCount)
        assertTrue(issues().exceptionOrNull() is UnauthorizedSessionException)
        assertEquals(1, server.requestCount)
    }

    @Test
    fun botsOfEveryProviderAreListedTheSameWay() = runTest {
        val providers = listOf("claude", "codex", "agy", "local-llm")
        val rows = providers.joinToString(",") {
            """{"botId":"$it","displayName":"$it","state":"active","projectId":"p1","provider":"$it"}"""
        }
        answer("""{"bots":[$rows]}""")

        assertEquals(providers.map { ProjectBot(it, it, null, "active") }, repository.bots(host, "p1").getOrThrow())
    }

    @Test
    fun onlyThisProjectsBotsAreListedWhateverTheirProvider() = runTest {
        answer(
            """{"bots":[
                {"botId":"a","slug":"a","displayName":"점검 봇","role":"reviewer","state":"active","projectId":"p1","provider":"fake-local"},
                {"botId":"b","slug":"b-slug","state":"paused","projectId":"p1","model":null},
                {"botId":"c","displayName":"다른 프로젝트","state":"active","projectId":"p2"},
                {"botId":"d","displayName":"담당 없음","state":"active","projectId":null},
                {"botId":"e","displayName":"보관","state":"archived","projectId":"p1"}
            ]}""",
        )

        assertEquals(
            listOf(ProjectBot("a", "점검 봇", "reviewer", "active"), ProjectBot("b", "b-slug", null, "paused")),
            repository.bots(host, "p1").getOrThrow(),
        )
    }
}
