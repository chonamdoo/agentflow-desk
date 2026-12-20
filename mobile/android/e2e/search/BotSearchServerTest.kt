package com.agentflow.mobile.e2e

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.data.mapper.DeskMappers
import kotlinx.collections.immutable.toPersistentList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient

import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextReplacement
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.BotThreadScreen
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class BotSearchServerTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun searchingLiveConversationPreservesComposer() {
        val port = requireNotNull(System.getenv("AF_SEARCH_PORT")).toInt()
        require(port in 1..65535)
        val key = requireNotNull(System.getenv("AF_SEARCH_TEST_KEY"))
        val client = OkHttpClient.Builder().followRedirects(false).addInterceptor { chain ->
            chain.proceed(chain.request().newBuilder().header("Authorization", "Bearer $key").build())
        }.build()
        val retrofit = NetworkModule.provideRetrofit(client, NetworkModule.provideJson())
            .newBuilder().baseUrl("http://127.0.0.1:$port/").build()
        val api = NetworkModule.provideApiService(retrofit)
        val bot = runBlocking(Dispatchers.IO) {
            val bots = requireNotNull(api.getBots().body()).bots
            DeskMappers.mapBot(bots.single { it.slug == "search-test" })
        }
        val thread = runBlocking(Dispatchers.IO) {
            val response = api.getBotMessages(bot.botId)
            assertEquals(200, response.code())
            requireNotNull(response.body())
        }
        val conversation = requireNotNull(thread.conversationId)
        val messages = thread.messages.map { DeskMappers.mapBotChatMessage(it, conversation) }.toPersistentList()
        assertEquals(listOf("이번 주 점검", "다음 주 QA"), messages.map { it.content })
        val draft = MutableStateFlow(BotChatComposerState(input = "작성 중"))
        lateinit var back: OnBackPressedDispatcher
        compose.setContent {
            back = checkNotNull(LocalOnBackPressedDispatcherOwner.current).onBackPressedDispatcher
            AgentFlowTheme(darkTheme = false) {
                BotThreadScreen(
                    bot = bot,
                    live = BotLiveUiState(
                        bot = bot,
                        conversationId = conversation,
                        chatMessages = messages,
                    ),
                    composerStateFlow = draft,
                    inbox = InboxUiState(),
                    nowMs = 0L,
                    dispatchInbox = { error("unexpected dispatch") },
                    formStates = persistentMapOf(),
                    onSubmitForm = { _, _ -> error("unexpected submit") },
                    onEditChatInput = { error("unexpected edit") },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onOpenApproval = {},
                    onBack = {},
                )
            }
        }
        fun find(text: String) {
            compose.onNodeWithContentDescription("대화에서 찾기").performTextReplacement(text)
        }
        fun open() {
            compose.onNodeWithContentDescription("대화 검색").performClick()
            compose.onNodeWithText("2건").assertIsDisplayed()
        }
        compose.onNodeWithText("작성 중").assertIsDisplayed()
        open()
        find("점검")
        compose.runOnIdle { back.onBackPressed() }
        compose.onNodeWithContentDescription("대화에서 찾기").assertDoesNotExist()
        compose.onNodeWithText("작성 중").assertIsDisplayed()
        open()
        find(" 점검 ")
        compose.onNodeWithText("1건").assertIsDisplayed()
        compose.onNodeWithText("이번 주 점검").assertIsDisplayed()
        compose.onNodeWithText("다음 주 QA").assertDoesNotExist()
        find("qa")
        compose.onNodeWithText("1건").assertIsDisplayed()
        compose.onNodeWithText("이번 주 점검").assertDoesNotExist()
        compose.onNodeWithText("다음 주 QA").assertIsDisplayed()
        find("없는 내용")
        compose.onNodeWithText("0건").assertIsDisplayed()
        compose.onNodeWithContentDescription("대화 검색 닫기").performClick()
        compose.onNodeWithText("이번 주 점검").assertIsDisplayed()
        compose.onNodeWithText("작성 중").assertIsDisplayed()
    }
}
