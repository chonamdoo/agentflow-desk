package com.agentflow.mobile

import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextReplacement
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.BotThreadScreen
import kotlinx.collections.immutable.persistentListOf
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
class BotThreadSearchTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun searchesOnlyLoadedMessagesAndResetsOnCloseConversationAndBotChange() {
        var bot by mutableStateOf(
            BotSummary(
                botId = "first", slug = "first", displayName = "딥 드릴", role = "worker",
                cardState = CardState.IDLE, characterState = BotCharacterState.IDLE,
                hueSlot = AgentHueSlot.SLOT_1, policyEpoch = 1,
            ),
        )
        var conversation by mutableStateOf("one")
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
                        chatMessages = persistentListOf(
                            BotChatMessage("m1", conversation, 1, BotChatRole.USER, "이번 주 점검"),
                            BotChatMessage("m2", conversation, 2, BotChatRole.USER, "다음 주 QA"),
                        ),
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
        open()
        find("점검")
        compose.runOnIdle { back.onBackPressed() }
        compose.onNodeWithContentDescription("대화에서 찾기").assertDoesNotExist()
        open()
        find(" 점검 ")
        compose.onNodeWithText("1건").assertIsDisplayed()
        compose.onNodeWithText("이번 주 점검").assertIsDisplayed()
        compose.onNodeWithText("다음 주 QA").assertDoesNotExist()
        find("qa")
        compose.onNodeWithText("다음 주 QA").assertIsDisplayed()
        find("없는 내용")
        compose.onNodeWithText("0건").assertIsDisplayed()
        compose.onNodeWithContentDescription("대화 검색 닫기").performClick()
        compose.onNodeWithText("이번 주 점검").assertIsDisplayed()
        open()
        find("점검")
        compose.runOnIdle { conversation = "two" }
        compose.onNodeWithContentDescription("대화에서 찾기").assertDoesNotExist()
        open()
        find("점검")
        compose.runOnIdle { bot = bot.copy(botId = "second") }
        compose.onNodeWithContentDescription("대화에서 찾기").assertDoesNotExist()
        compose.runOnIdle { assertEquals("작성 중", draft.value.input) }
    }
}
