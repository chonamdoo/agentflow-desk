package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class A2UiRawHydrationTest {
    private class ConnectedHost(baseUrl: String) : HostConnectionRepository {
        private val profile = HostProfile(
            id = "host-1",
            displayName = "Desk",
            baseUrl = baseUrl,
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(profile))
        override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(profile)
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String): HostProfile? = profile
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(profile)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "tok"
        override suspend fun previewHost(baseUrl: String) = HostPreview()
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
    }

    private fun withServer(test: suspend (MockWebServer, String, AgentFlowApiService) -> Unit) {
        MockWebServer().use { server ->
            server.start()
            val baseUrl = server.url("/").toString()
            val retrofit = NetworkModule.provideRetrofit(OkHttpClient(), NetworkModule.provideJson()).newBuilder().baseUrl(baseUrl).build()
            runBlocking { test(server, baseUrl, NetworkModule.provideApiService(retrofit)) }
        }
    }

    @Test
    fun storedBlocksPassTheRawBoundaryBeforeTheyAreDecoded() {
        val file = generateSequence(File(System.getProperty("user.dir")).canonicalFile) { it.parentFile }
            .map { File(it, "design/fixtures/a2ui-replay/raw-boundary.json") }
            .first { it.isFile }
        val cases = Json.parseToJsonElement(file.readText()).jsonArray.map { it.jsonObject }
        withServer { server, baseUrl, api ->
            val repository = GenUiRepositoryImpl(ConnectedHost(baseUrl), api)
            for (case in cases) {
                val name = case.getValue("name").jsonPrimitive.content
                val raw = case.getValue("raw").jsonPrimitive.content
                val accepted = case.getValue("accepted").jsonPrimitive.boolean
                val declaredBotId = if (accepted) Json.parseToJsonElement(raw).jsonObject["botId"]?.jsonPrimitive?.content else null
                server.enqueue(MockResponse().setBody("""{"blocks":[$raw]}"""))
                val loaded = repository.loadBlocks(declaredBotId ?: "bot-a")
                val cards = GenUiActivityMapper.evaluateStoredBlocks("봇", loaded.getOrDefault(emptyList()))
                    .filterIsInstance<GenUiGateResult.Allowed>()
                val expected = if (accepted) listOf("saved") else emptyList()
                assertEquals(name, expected, cards.map { it.blockId })
            }
        }
    }

    @Test
    fun nonTextBotIdHidesOnlyThatBlock() = withServer { server, baseUrl, api ->
        server.enqueue(MockResponse().setBody("""{"blocks":[{"blockId":"first","botId":{}},{"blockId":"second","botId":"bot-a"}]}"""))
        val loaded = GenUiRepositoryImpl(ConnectedHost(baseUrl), api).loadBlocks("bot-a").getOrThrow()
        assertEquals(listOf("second"), loaded.map { it.getValue("blockId").jsonPrimitive.content })
    }

    @Test
    fun numericBotIdNeverMatchesTheSameDigits() = withServer { server, baseUrl, api ->
        val blocks = """{"blockId":"first","botId":17},{"blockId":"second","botId":"17"},{"blockId":"third"},{"blockId":"fourth","botId":null}"""
        server.enqueue(MockResponse().setBody("""{"blocks":[$blocks]}"""))
        val loaded = GenUiRepositoryImpl(ConnectedHost(baseUrl), api).loadBlocks("17").getOrThrow()
        assertEquals(listOf("second", "third"), loaded.map { it.getValue("blockId").jsonPrimitive.content })
    }

    @Test
    fun invalidBotIdNeverMatchesEvenWhenItEqualsTheRequest() = withServer { server, baseUrl, api ->
        val repository = GenUiRepositoryImpl(ConnectedHost(baseUrl), api)
        for (botId in listOf("bot-\u212a", "a b", " bot-K", "bot-K ", " ", "a".repeat(129))) {
            for (requested in listOf(botId, "bot-K")) {
                val blocks = """{"blockId":"first","botId":"$botId"},{"blockId":"second"}"""
                server.enqueue(MockResponse().setBody("""{"blocks":[$blocks]}"""))
                val loaded = repository.loadBlocks(requested).getOrThrow()
                assertEquals(botId, listOf("second"), loaded.map { it.getValue("blockId").jsonPrimitive.content })
            }
        }
        server.enqueue(MockResponse().setBody("""{"blocks":[{"blockId":"first","botId":""},{"blockId":"second","botId":"bot-K"}]}"""))
        val loaded = repository.loadBlocks("bot-K").getOrThrow()
        assertEquals(listOf("second"), loaded.map { it.getValue("blockId").jsonPrimitive.content })
    }

    @Test
    fun repeatedOrUnreadableBotIdNeverReplacesAnOpenCard() = withServer { server, baseUrl, api ->
        fun choice(extra: String) = """{"blockId":"saved",$extra"kind":"choice_list","title":"고르기","options":[{"id":"a","title":"A"}]}"""
        val repository = GenUiRepositoryImpl(ConnectedHost(baseUrl), api)
        server.enqueue(MockResponse().setBody("""{"blocks":[${choice("\"botId\":\"bot-a\",")}]}"""))
        val open = GenUiActivityMapper.evaluateStoredBlocks("봇", repository.loadBlocks("bot-a").getOrThrow())
        assertTrue((open.single() as GenUiGateResult.Allowed).isOpen)

        val ambiguous = listOf(
            "\"botId\":\"bot-b\",\"botId\":\"bot-b\",",
            "\"botId\":\"bot-a\",\"bot\\u0049d\":\"bot-b\",",
            "\"botId\":\"${"b".repeat(600)}\",\"note\":01,",
            "\"botId\":{},\"note\":01,",
        )
        for (extra in ambiguous) {
            server.enqueue(MockResponse().setBody("""{"blocks":[${choice(extra)}]}"""))
            val loaded = repository.loadBlocks("bot-a").getOrThrow()
            assertTrue(extra, loaded.isEmpty())
            val merged = GenUiActivityMapper.mergeMonotonic(open, GenUiActivityMapper.evaluateStoredBlocks("봇", loaded), null)
            assertEquals(extra, open, merged)
        }
    }

    @Test
    fun sessionBlocksPassTheRawBoundaryAndKeepTheMessage() = withServer { server, _, api ->
        val block = """{"kind":"choice_list","title":"고르기","options":[{"id":"a","title":"A"}]}"""
        val entries = listOf(
            """{"fenceIndex":0,"block":$block}""",
            """{"fenceIndex":1,"blockId":"x","block\u0049d":"y","block":$block}""",
            """{"fenceIndex":2,"blockId":"z","block":{"kind":"choice_list","note":01,"options":[{"id":"a"}]}}""",
        ).joinToString(",")
        val item = """{"id":"i1","kind":"assistant_message","text":"본문","seq":01,"genuiBlocks":[$entries]}"""
        server.enqueue(MockResponse().setBody("""{"items":[{"sessionId":"s1","turnId":"t1","position":1,"item":$item}]}"""))

        val detail = requireNotNull(api.getSessionDetail("s1").body())
        val message = DeskMappers.mapSessionDetail(detail, "s1").messages.single()
        assertEquals("본문", message.content)
        assertEquals(listOf(0, 1, 2), message.renderedFenceIndices)
        assertEquals("i1:0", (message.genuiBlocks[0] as GenUiGateResult.Allowed).blockId)
        assertTrue(message.genuiBlocks.drop(1).all { it is GenUiGateResult.DegradedToProse })
    }
}
