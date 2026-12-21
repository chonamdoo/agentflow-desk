package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.mapper.AndroidParityMappers
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.viewmodel.BotParityUiState
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h880dp-xhdpi")
class AndroidParityServerTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun realServerParityEndpointsDecodeAndRenderBotParityTabs() {
        val port = requireNotNull(System.getenv("AF_PARITY_PORT")).toInt()
        require(port in 1..65535)
        val key = requireNotNull(System.getenv("AF_PARITY_TEST_KEY"))
        val botId = requireNotNull(System.getenv("AF_PARITY_BOT_ID"))
        val baseUrl = "http://127.0.0.1:$port"

        val registry = ActiveHostRegistry()
        registry.update(baseUrl, key, "parity-host", 1L)
        val binding = requireNotNull(registry.snapshot()).binding
        val json = NetworkModule.provideJson()
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(client, json).newBuilder().baseUrl("$baseUrl/").build()
        val api = retrofit.create(BotParityApi::class.java)

        data class FetchedParity(
            val tone: com.agentflow.mobile.core.model.BotToneSnapshot,
            val pages: List<com.agentflow.mobile.core.model.BotPageSummary>,
            val dashboard: com.agentflow.mobile.core.model.BotDashboardSnapshot,
            val memory: List<com.agentflow.mobile.core.model.BotMemoryNote>,
        )

        val fetched = runBlocking(Dispatchers.IO) {
            val toneRes = api.tone(binding, botId)
            assertEquals(200, toneRes.code())
            val pagesRes = api.pages(binding, botId)
            assertEquals(200, pagesRes.code())
            val dashRes = api.dashboard(binding, botId)
            assertEquals(200, dashRes.code())
            val memRes = api.memory(binding, botId, includeInactive = true)
            assertEquals(200, memRes.code())
            val tonePutRes = api.putTone(
                binding,
                botId,
                kotlinx.serialization.json.buildJsonObject {
                    put("fileName", kotlinx.serialization.json.JsonPrimitive("tone.md"))
                    put("content", kotlinx.serialization.json.JsonPrimitive("hello"))
                },
            )
            assertEquals(403, tonePutRes.code())
            FetchedParity(
                tone = AndroidParityMappers.mapTone(requireNotNull(toneRes.body()), botId),
                pages = AndroidParityMappers.mapPages(requireNotNull(pagesRes.body()), botId),
                dashboard = AndroidParityMappers.mapDashboard(requireNotNull(dashRes.body()), botId),
                memory = AndroidParityMappers.mapMemoryList(requireNotNull(memRes.body()), botId),
            )
        }

        val state = BotParityUiState(
            hostId = "parity-host",
            botId = botId,
            writable = true,
            tone = fetched.tone,
            pages = fetched.pages.toImmutableList(),
            dashboard = fetched.dashboard,
            memoryNotes = fetched.memory.toImmutableList(),
        )
        assertEquals(false, state.tone?.canMutateOnMobile)

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotParitySection(
                    state = state,
                    onRefresh = {},
                    onOpenPage = {},
                    onClosePage = {},
                    onRevokePage = {},
                    onConfirmDashboard = {},
                    onEditMemoryDraft = {},
                    onSaveMemoryDraft = {},
                    onApproveMemory = {},
                    onForgetMemory = {},
                    onToggleChecklistItem = { _, _, _ -> },
                )
            }
        }
        compose.onNodeWithTag("bot-parity-section").assertIsDisplayed()
        compose.onNodeWithText("말투").performClick()
        compose.onNodeWithTag("bot-tone-card").assertIsDisplayed()
        compose.onNodeWithText("자료").performClick()
        compose.onNodeWithTag("bot-pages-card").assertIsDisplayed()
        compose.onNodeWithText("기억").performClick()
        compose.onNodeWithTag("bot-memory-card").assertIsDisplayed()
        compose.onNodeWithText("대시보드").performClick()
        compose.onNodeWithTag("bot-dashboard-card").assertIsDisplayed()
        assertEquals(MobileScope.MOBILE_STANDARD, MobileScope.fromWire("mobile:standard"))
    }
}
