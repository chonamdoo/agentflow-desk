package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiSseClient
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.BotGenUiBlocksResponseDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitRequestDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.SessionExpiry
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

@OptIn(ExperimentalCoroutinesApi::class)
class GenUiRepositoryRecoveryTest {
    private class FakeApi : StubApiService() {
        var blocks: String? = "[]"
        var origin = "https://desk.tail9f.ts.net"
        var readGate: CompletableDeferred<Unit>? = null
        var submitGate: CompletableDeferred<Unit>? = null
        val posts = mutableListOf<String>()
        val bindings = mutableListOf<HostBinding?>()

        override suspend fun getBotGenUiBlocks(botId: String, binding: HostBinding?): Response<BotGenUiBlocksResponseDto> {
            bindings += binding
            val body = BotGenUiBlocksResponseDto(blocks?.let { raw -> Json.parseToJsonElement(raw).jsonArray.map { it.jsonObject } })
            val request = Request.Builder().url("$origin/api/bots/$botId/genui").build()
            readGate?.await()
            return Response.success(
                body,
                okhttp3.Response.Builder().request(request).protocol(Protocol.HTTP_1_1).code(200).message("OK").build(),
            )
        }

        override suspend fun submitGenUiBlock(
            botId: String,
            blockId: String,
            request: GenUiSubmitRequestDto,
            binding: HostBinding?,
        ): Response<GenUiSubmitResponseDto> {
            bindings += binding
            posts += "$botId/$blockId"
            submitGate?.await()
            return Response.success(201, GenUiSubmitResponseDto(blockId = blockId, approvalId = "apr-1", cardId = "apr:apr-1"))
        }
    }

    private val host = FakeHostRepository()
    private val api = FakeApi()
    private val repository = GenUiRepositoryImpl(host, api)

    private fun card(id: String, extra: String = "", status: String = "\"status\":\"open\",", bot: String = "\"botId\":\"bot-a\",") =
        """{"blockId":"$id",$bot$status$extra"kind":"form","title":"배포","fields":[{"id":"t","label":"T","value":"v"}]}"""

    private fun covers(blockId: String, botId: String = "bot-a") = repository.currentHold(repository.threadFor(botId)).covers(blockId)

    private suspend fun canSubmit(blockId: String, botId: String = "bot-a") =
        repository.submit(botId, blockId, mapOf("t" to "v")).isSuccess

    @Test
    fun aCompleteReadReopensOnlyOpenUnsubmittedCards() = runTest {
        val refused = listOf(
            card("submitted", status = "\"status\":\"submitted\","),
            card("no-status", status = ""),
            card("approved", extra = "\"approvalId\":\"apr-1\","),
            card("answered", extra = "\"submittedValues\":{\"t\":\"v\"},"),
            card("bad-conversation", extra = "\"conversationId\":7,"),
            card("rejected").replace("\"kind\":\"form\"", "\"kind\":\"approval_button\""),
        )
        val accepted = listOf(
            card("open"),
            card("null-fields", extra = "\"approvalId\":null,\"submittedValues\":null,\"conversationId\":null,"),
            card("in-conversation", extra = "\"conversationId\":\"conv-1\","),
        )
        api.blocks = (refused + accepted).joinToString(",", "[", "]")
        repository.holdThread(repository.threadFor("bot-a"))
        assertFalse(canSubmit("open"))

        assertEquals(9, repository.loadBlocks("bot-a").getOrThrow().size)
        for (id in listOf("submitted", "no-status", "approved", "answered", "bad-conversation", "rejected", "absent")) {
            assertTrue(id, covers(id))
        }
        for (id in listOf("open", "null-fields", "in-conversation")) assertFalse(id, covers(id))
        assertTrue(canSubmit("open"))
        assertEquals(listOf("bot-a/open"), api.posts)
    }

    @Test
    fun incompleteResponsesNeverLiftAHoldButStillListCardsWithoutOne() = runTest {
        val incomplete = listOf(
            null,
            "[${card("x")},${card("x")}]",
            "[${card("x")},${card("y", bot = "\"botId\":\"bot-b\",")}]",
            "[${card("x")},${card("y", bot = "")}]",
            "[${card("x")},${card(" y ")}]",
        )
        for (blocks in incomplete) {
            api.blocks = blocks
            assertTrue("$blocks", repository.loadBlocks("bot-a").isSuccess)
        }
        repository.holdBlock(repository.threadFor("bot-a"), "x")
        for (blocks in incomplete) {
            api.blocks = blocks
            assertTrue("$blocks", repository.loadBlocks("bot-a").isFailure)
            assertTrue("$blocks", covers("x"))
        }
        api.blocks = "[${card("x")}]"
        api.origin = "https://other.tail9f.ts.net"
        assertTrue(repository.loadBlocks("bot-a").isFailure)
        assertTrue(covers("x"))

        api.origin = "https://desk.tail9f.ts.net"
        assertTrue(repository.loadBlocks("bot-a").isSuccess)
        assertFalse(covers("x"))
    }

    @Test
    fun aReadInFlightWhenTheDamageArrivesIsRefused() = runTest {
        api.blocks = "[${card("x")}]"
        val gate = CompletableDeferred<Unit>()
        api.readGate = gate
        val stale = async { repository.loadBlocks("bot-a") }
        runCurrent()
        repository.holdThread(repository.threadFor("bot-a"))
        gate.complete(Unit)
        assertTrue(stale.await().isFailure)
        assertTrue(covers("x"))
        assertFalse(canSubmit("x"))

        assertTrue(repository.loadBlocks("bot-a").isSuccess)
        assertTrue(canSubmit("x"))
    }

    @Test
    fun aReadThatOutlivesAHostSwitchReopensNeitherHost() = runTest {
        val first = host.activeProfile.value!!
        api.blocks = "[${card("x")}]"
        repository.holdThread(repository.threadFor("bot-a"))
        val gate = CompletableDeferred<Unit>()
        api.readGate = gate
        val late = async { repository.loadBlocks("bot-a") }
        runCurrent()
        host.activeProfile.value = first.copy(id = "second", baseUrl = "https://second.tail9f.ts.net")
        gate.complete(Unit)
        assertTrue(late.await().isFailure)
        host.activeProfile.value = first
        assertTrue(covers("x"))
    }

    @Test
    fun aHoldStaysOnItsOwnHostAndBot() = runTest {
        val first = host.activeProfile.value!!
        repository.holdThread(repository.threadFor("bot-a"))
        assertTrue(canSubmit("x", botId = "bot-b"))
        assertFalse(canSubmit("x"))

        host.activeProfile.value = first.copy(id = "second")
        assertFalse(repository.observeHold(repository.threadFor("bot-a")).first().isActive)
        assertTrue(canSubmit("x"))

        host.activeProfile.value = first
        assertTrue(repository.observeHold(repository.threadFor("bot-a")).first().isThreadHeld)
        assertFalse(canSubmit("x"))
        assertEquals(listOf("bot-b/x", "bot-a/x"), api.posts)
    }

    @Test
    fun aThreadOpenedOnOneHostNeverActsOnTheHostThatReplacedIt() = runTest {
        val first = host.activeProfile.value!!
        val opened = repository.threadFor("bot-a")
        api.blocks = "[${card("x")}]"
        for (replacement in listOf(first.copy(id = "second"), first.copy(pairedAtEpochMs = first.pairedAtEpochMs + 1), null)) {
            host.activeProfile.value = replacement
            repository.holdThread(opened)
            repository.holdBlock(opened, "x")
            assertFalse(covers("x"))
            assertTrue(repository.loadBlocks(opened).exceptionOrNull() is HostNotConnectedException)
            assertTrue(repository.submit(opened, "x", mapOf("t" to "v")).exceptionOrNull() is HostNotConnectedException)
        }
        assertEquals(emptyList<String>(), api.posts)
        assertEquals(emptyList<HostBinding?>(), api.bindings)

        host.activeProfile.value = first
        assertTrue(covers("x"))
        assertTrue(repository.loadBlocks(opened).isSuccess)
        assertTrue(repository.submit(opened, "x", mapOf("t" to "v")).isSuccess)
    }

    @Test
    fun requestsCarryTheEndpointOfTheirOwnHostAndStopWhenItMovesFirst() = runTest {
        val profile = host.activeProfile.value!!
        val registry = ActiveHostRegistry()
        registry.update(profile.baseUrl, "token", profile.id, profile.pairedAtEpochMs)
        val bound = GenUiRepositoryImpl(host, api, registry)
        val opened = bound.threadFor("bot-a")
        api.blocks = "[${card("x")}]"
        assertTrue(bound.loadBlocks(opened).isSuccess)
        assertTrue(bound.submit(opened, "x", mapOf("t" to "v")).isSuccess)
        assertEquals(2, api.bindings.size)
        api.bindings.forEach { assertSame(registry.snapshot()!!.binding, it) }

        registry.update("https://second.tail9f.ts.net", "token-2", "second", 2L)
        assertTrue(bound.loadBlocks(opened).exceptionOrNull() is HostNotConnectedException)
        assertTrue(bound.submit(opened, "x", mapOf("t" to "v")).exceptionOrNull() is HostNotConnectedException)
        assertEquals(2, api.bindings.size)
        assertEquals(listOf("bot-a/x"), api.posts)
    }

    @Test
    fun aStreamBoundToAnotherHostReportsFailureInsteadOfThatHostsFrames() = runTest {
        val streams = BotStreamRepositoryImpl(host, AgUiSseClient(OkHttpClient()), ActiveHostRegistry(), SessionExpiry())
        val opened = repository.threadFor("bot-a")
        host.activeProfile.value = host.activeProfile.value!!.copy(id = "second")
        assertEquals(
            AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED),
            streams.observeBotStream(opened, null).first(),
        )
    }

    @Test
    fun cardsWithoutAProvenOwnerOrStatusAreListedButLockedUntilProven() = runTest {
        val unproven = listOf(
            card("x", bot = ""),
            card("x", status = ""),
            card("x", extra = "\"approvalId\":\"apr-1\","),
        )
        for (block in unproven) {
            val restarted = GenUiRepositoryImpl(host, api)
            val opened = restarted.threadFor("bot-a")
            api.blocks = "[$block]"
            assertEquals(block, 1, restarted.loadBlocks(opened).getOrThrow().size)
            assertTrue(block, restarted.submit(opened, "x", mapOf("t" to "v")).isFailure)
            assertEquals(emptyList<String>(), api.posts)

            api.blocks = "[${card("x")}]"
            assertTrue(restarted.loadBlocks(opened).isSuccess)
            assertFalse(block, restarted.currentHold(opened).isActive)
        }
    }

    @Test
    fun twoTapsInFlightReachTheHostOnce() = runTest {
        val gate = CompletableDeferred<Unit>()
        api.submitGate = gate
        val first = async { canSubmit("x") }
        runCurrent()
        assertFalse(canSubmit("x"))
        gate.complete(Unit)
        assertTrue(first.await())
        assertEquals(listOf("bot-a/x"), api.posts)
    }

    @Test
    fun aReadOnlySessionCannotLiftAHold() = runTest {
        val owner = host.activeProfile.value!!
        api.blocks = "[${card("x")}]"
        repository.holdThread(repository.threadFor("bot-a"))
        host.activeProfile.value = owner.copy(scope = "mobile:readonly")
        assertTrue(repository.loadBlocks("bot-a").isSuccess)
        assertTrue(covers("x"))

        host.activeProfile.value = owner
        assertTrue(repository.loadBlocks("bot-a").isSuccess)
        assertFalse(covers("x"))
    }

    @Test
    fun theReadBypassesCachesAndAMissingListIsNotAnEmptyOne() = runTest {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setBody("{}"))
            server.enqueue(MockResponse().setBody("""{"blocks":[${card("x")}]}"""))
            server.start()
            val base = server.url("/").toString()
            host.activeProfile.value = host.activeProfile.value!!.copy(baseUrl = base.trimEnd('/'))
            val retrofit = NetworkModule.provideRetrofit(OkHttpClient(), NetworkModule.provideJson()).newBuilder().baseUrl(base).build()
            val real = GenUiRepositoryImpl(host, NetworkModule.provideApiService(retrofit))
            real.holdThread(real.threadFor("bot-a"))

            assertTrue(real.loadBlocks("bot-a").isFailure)
            assertTrue(real.currentHold(real.threadFor("bot-a")).needsRead)
            assertTrue(real.loadBlocks("bot-a").isSuccess)
            assertFalse(real.currentHold(real.threadFor("bot-a")).covers("x"))
            repeat(2) { assertEquals("no-cache", server.takeRequest().getHeader("Cache-Control")) }
        }
    }
}
