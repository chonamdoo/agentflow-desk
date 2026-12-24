package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.MobileScope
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
class BotComposerReadOnlyNoticeTest {
    @get:Rule
    val compose = createComposeRule()

    private val readOnlyNotice = "보기만 권한에서는 메시지를 보낼 수 없습니다."
    private val calls = mutableListOf<String>()
    private val composer = MutableStateFlow(BotChatComposerState())
    private var bot by mutableStateOf(
        BotSummary(
            botId = "first",
            slug = "first",
            displayName = "작업 봇",
            role = "worker",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
        ),
    )

    private fun show(scope: MobileScope) {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotThreadScreen(
                    bot = bot,
                    live = BotLiveUiState(bot = bot),
                    composerStateFlow = composer,
                    inbox = InboxUiState(),
                    nowMs = 0L,
                    dispatchInbox = {},
                    formStates = persistentMapOf(),
                    onSubmitForm = { _, _ -> },
                    onEditChatInput = { calls += "edit" },
                    onAddChatAttachment = { calls += "attach" },
                    onRemoveChatAttachment = { calls += "remove" },
                    onSendChatMessage = { calls += "send" },
                    onToggleDeepDrill = { calls += "drill" },
                    onToggleBotPaused = { calls += "pause" },
                    onLoadModels = {
                        calls += "models"
                        Result.success(emptyList())
                    },
                    onSelectModel = { calls += "model" },
                    onOpenApproval = {},
                    onBack = {},
                    scope = scope.wire,
                )
            }
        }
    }

    private fun press(description: String) {
        compose.onNodeWithContentDescription(description).assertIsNotEnabled().performTouchInput { click() }
    }

    @Test
    fun readOnlyScopeKeepsEveryControlVisibleButDisabledWithReason() {
        composer.value = BotChatComposerState(input = "남은 초안")
        show(MobileScope.MOBILE_READONLY)
        compose.onNodeWithText(readOnlyNotice).assertIsDisplayed()
        compose.onNodeWithTag("composer-input").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithText("남은 초안").assertIsDisplayed()
        press("보내기")
        press("딥 드릴")
        press("모델 선택, 기본 모델")
        compose.onNodeWithTag("composer-plus-button").performClick()
        compose.onNodeWithText("파일 추가").assertIsNotEnabled()
        compose.onNodeWithTag("composer-voice-mic").assertIsNotEnabled()
        compose.runOnIdle { assertEquals(emptyList<String>(), calls) }
    }

    @Test
    fun readOnlyScopeKeepsStopVisibleButDisabled() {
        bot = bot.copy(cardState = CardState.WORKING, characterState = BotCharacterState.WORKING)
        show(MobileScope.MOBILE_READONLY)
        compose.onNodeWithText(readOnlyNotice).assertIsDisplayed()
        press("멈추기")
        compose.runOnIdle { assertEquals(emptyList<String>(), calls) }
    }

    @Test
    fun ownerScopeKeepsWorkingComposerWithoutNotice() {
        composer.value = BotChatComposerState(input = "보낼 글")
        show(MobileScope.MOBILE_STANDARD)
        compose.onNodeWithText(readOnlyNotice).assertDoesNotExist()
        compose.onNodeWithTag("composer-input").assertIsEnabled()
        compose.onNodeWithContentDescription("딥 드릴").assertIsEnabled().performClick()
        compose.onNodeWithContentDescription("모델 선택, 기본 모델").assertIsEnabled()
        compose.onNodeWithContentDescription("보내기").assertIsEnabled().performClick()
        compose.runOnIdle { assertEquals(listOf("drill", "send"), calls) }
    }
}
