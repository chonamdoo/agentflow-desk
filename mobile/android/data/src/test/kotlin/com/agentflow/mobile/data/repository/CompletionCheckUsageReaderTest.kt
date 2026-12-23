package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class CompletionCheckUsageReaderTest {
    private val server = MockWebServer()
    private val hosts = FakeHostRepository()
    private val usagePath = "/api/usage/sessions/s-1"
    private val totals = """{"turns":2,"totalTokens":18400,"inputTokens":18000,"outputTokens":400,"costUsd":0.31,
        "resolvedCostUsd":0.31,"estimatedCostUsd":0.31,"unpricedTurns":0}"""
    private var checks = listOf(check("cc_1", """["t-2","t-3"]"""))
    private var usage = MockResponse().setResponseCode(404)
    private var beforeUsage: () -> Unit = {}

    @Before
    fun setUp() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse = when (request.path) {
                "/api/sessions/s-1" -> MockResponse().setBody(
                    """{"session":{"id":"s-1","projectId":"proj-1","title":"대화","status":"idle","provider":"local-llm"},
                        "turns":[],"items":[${checks.joinToString(",")}]}""",
                )
                usagePath -> usage.also { beforeUsage() }
                else -> MockResponse().setResponseCode(500)
            }
        }
        server.start()
    }

    @After
    fun tearDown() = server.shutdown()

    private fun check(id: String, autoTurnIds: String) =
        """{"sessionId":"s-1","threadId":"th-1","turnId":"t-$id","position":1,"item":{"id":"$id","kind":"completion_check",
            "state":"reported","status":"passed","returnedCount":2,"maxReturns":3,"failures":[],"autoTurnIds":$autoTurnIds}}"""

    private fun answer(completionChecks: String?, sessionId: String = "s-1") = MockResponse().setBody(
        """{"sessionId":"$sessionId","totals":{"turns":9,"totalTokens":99999,"costUsd":9.9},"turns":[]
            ${completionChecks?.let { ",\"completionChecks\":$it" }.orEmpty()}}""",
    )

    private suspend fun load(): ProjectSessionDetail {
        val host = hosts.profiles.value.single().copy(baseUrl = server.url("/").toString().trimEnd('/'))
        hosts.activeProfile.value = host
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
        return ProjectSessionRepositoryImpl(hosts, api).loadSession("s-1").getOrThrow()
    }

    private suspend fun loadedUsage() = load().completionChecks.map { it.usage }

    private fun paths() = List(server.requestCount) { server.takeRequest().path }

    @Test
    fun theAmountOfTheOnlyChainIsReadFromTheAutomaticTurns() = runTest {
        usage = answer("""{"turns":2,"unknownTurns":0,"usageStatus":"observed","totals":$totals}""")
        assertEquals(listOf(CompletionCheckUsage(18_400, 0.31)), loadedUsage())
        assertEquals(listOf("/api/sessions/s-1", usagePath), paths())
    }

    @Test
    fun aDifferentOrMissingCountLeavesTheAmountUnknown() = runTest {
        val observed = """"unknownTurns":0,"usageStatus":"observed","totals":$totals"""
        for (completionChecks in listOf("""{"turns":3,$observed}""", """{"turns":1,$observed}""", "{$observed}", "null", null)) {
            usage = answer(completionChecks)
            assertEquals(completionChecks, listOf<CompletionCheckUsage?>(null), loadedUsage())
        }
    }

    @Test
    fun aFailedOrForeignReadStillOpensTheConversation() = runTest {
        val whole = """{"turns":2,"unknownTurns":0,"usageStatus":"observed","totals":$totals}"""
        val failures = listOf(
            MockResponse().setResponseCode(404),
            MockResponse().setResponseCode(500),
            MockResponse().setBody("{"),
            answer("""{"turns":"many"}"""),
            answer(whole, sessionId = "s-2"),
        )
        for (failure in failures) {
            usage = failure
            assertEquals(failure.toString(), listOf<CompletionCheckUsage?>(null), loadedUsage())
        }
    }

    @Test
    fun turnsTheServerDoesNotKnowAreNotShownAsASmallerAmount() = runTest {
        val unread = listOf(
            """{"turns":2,"unknownTurns":1,"usageStatus":"partial","totals":$totals}""",
            """{"turns":2,"unknownTurns":2,"usageStatus":"unknown","totals":null}""",
            """{"turns":2,"unknownTurns":0,"usageStatus":"a_new_status","totals":$totals}""",
        )
        for (completionChecks in unread) {
            usage = answer(completionChecks)
            assertEquals(completionChecks, listOf(CompletionCheckUsage()), loadedUsage())
        }
        val unpriced = """{"turns":2,"totalTokens":18400,"costUsd":0.1,"unpricedTurns":1}"""
        usage = answer("""{"turns":2,"unknownTurns":0,"usageStatus":"observed","totals":$unpriced}""")
        assertEquals(listOf(CompletionCheckUsage(18_400)), loadedUsage())
    }

    @Test
    fun twoChainsNeverShareOneAmount() = runTest {
        checks = listOf(check("cc_1", """["t-2"]"""), check("cc_2", """["t-queued"]"""))
        usage = answer("""{"turns":1,"unknownTurns":0,"usageStatus":"observed","totals":$totals}""")
        assertEquals(listOf<CompletionCheckUsage?>(null, null), loadedUsage())
        assertEquals(listOf("/api/sessions/s-1"), paths())
    }

    @Test
    fun aConversationWithoutAutomaticTurnsAsksForNothingMore() = runTest {
        checks = listOf(check("cc_1", "[]"))
        assertEquals(listOf<CompletionCheckUsage?>(null), loadedUsage())
        checks = emptyList()
        assertTrue(loadedUsage().isEmpty())
        assertEquals(listOf("/api/sessions/s-1", "/api/sessions/s-1"), paths())
    }

    @Test
    fun anAmountFromAComputerThatIsNoLongerActiveIsDropped() = runTest {
        usage = answer("""{"turns":2,"unknownTurns":0,"usageStatus":"observed","totals":$totals}""")
        beforeUsage = { hosts.activeProfile.value = hosts.activeProfile.value?.copy(id = "other-desk") }
        assertEquals(listOf<CompletionCheckUsage?>(null), loadedUsage())
    }
}
