package com.agentflow.mobile.e2e

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.data.mapper.DeskMappers
import kotlinx.collections.immutable.toPersistentList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertTouchHeightIsEqualTo
import androidx.compose.ui.test.assertTouchWidthIsEqualTo
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.domain.mvi.BotChatComposerReducer
import com.agentflow.mobile.ui.components.BotAvatar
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
class AvatarTouchServerTest {
    @get:Rule val compose = createComposeRule()

    private fun service() = run {
        val port = requireNotNull(System.getenv("AF_TOUCH_PORT")).toInt()
        require(port in 1..65535)
        val key = requireNotNull(System.getenv("AF_TOUCH_TEST_KEY"))
        val client = OkHttpClient.Builder().followRedirects(false).addInterceptor { chain ->
            chain.proceed(chain.request().newBuilder().header("Authorization", "Bearer $key").build())
        }.build()
        val retrofit = NetworkModule.provideRetrofit(client, NetworkModule.provideJson())
            .newBuilder().baseUrl("http://127.0.0.1:$port/").build()
        NetworkModule.provideApiService(retrofit)
    }

    @Test
    fun serverPresetsReachAvatarGrid() {
        val api = service()
        val records = runBlocking(Dispatchers.IO) { requireNotNull(api.getBots().body()).bots }
        val profiles = (0..15).map { index ->
            DeskMappers.mapBot(records.single { it.slug == "preset-$index" })
        }
        val rows = DeskMappers.mapThreadBots(profiles, emptyList(), false)
        assertEquals(16, rows.size)
        rows.forEachIndexed { index, row -> assertEquals("preset:$index", row.identitySeed) }
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column {
                    rows.chunked(4).forEach { group ->
                        Row {
                            group.forEach { bot ->
                                BotAvatar(bot.identitySeed, bot.characterState, Modifier.testTag(bot.identitySeed))
                            }
                        }
                    }
                }
            }
        }
        rows.forEach { compose.onNodeWithTag(it.identitySeed).assertIsDisplayed() }
    }

    @Test
    fun removeDraftAttachmentWhileReadingLiveThread() {
        val api = service()
        val bot = runBlocking(Dispatchers.IO) {
            val bots = requireNotNull(api.getBots().body()).bots
            DeskMappers.mapBot(bots.single { it.slug == "preset-0" })
        }
        val thread = runBlocking(Dispatchers.IO) {
            val response = api.getBotMessages(bot.botId)
            assertEquals(200, response.code())
            requireNotNull(response.body())
        }
        val conversation = requireNotNull(thread.conversationId)
        val messages = thread.messages.map { DeskMappers.mapBotChatMessage(it, conversation) }.toPersistentList()
        assertEquals(listOf("이번 주 점검", "다음 주 QA"), messages.map { it.content })
        val file = ChatAttachmentDraft("att-1", "draft-note.txt", "text/plain", "bm90ZQ==", 4L)
        val draft = MutableStateFlow(BotChatComposerReducer.addAttachment(BotChatComposerState(input = "작성 중"), file))
        val removed = mutableListOf<String>()
        compose.setContent {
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
                    onRemoveChatAttachment = { id ->
                        removed.add(id)
                        draft.value = BotChatComposerReducer.removeAttachment(draft.value, id)
                    },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onOpenApproval = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithText("작성 중").assertIsDisplayed()
        val remove = compose.onNodeWithContentDescription("첨부 삭제")
        remove.assertIsDisplayed().assertTouchWidthIsEqualTo(48.dp).assertTouchHeightIsEqualTo(48.dp)
        remove.performTouchInput { click() }
        remove.assertDoesNotExist()
        compose.onNodeWithText("작성 중").assertIsDisplayed()
        compose.onNodeWithText("다음 주 QA").assertIsDisplayed()
        compose.runOnIdle {
            assertEquals(listOf(file.id), removed)
            assertEquals("작성 중", draft.value.input)
            assertEquals(0, draft.value.attachments.size)
        }
    }
}
