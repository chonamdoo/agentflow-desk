package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.BotCatalogScreen
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.viewmodel.BotCatalogUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class BotPauseConfirmationTest {
    @get:Rule
    val compose = createComposeRule()

    private val first = BotSummary(
        botId = "first",
        slug = "first",
        displayName = "작업 봇",
        role = "worker",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
    )

    @Test
    fun threadDiscardsPendingPauseWhenBotChangesAndResumesWithoutConfirmation() {
        var bot by mutableStateOf(first)
        val calls = mutableListOf<Pair<String, Boolean>>()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotThreadScreen(
                    bot = bot,
                    live = BotLiveUiState(bot = bot),
                    inbox = InboxUiState(),
                    nowMs = 0L,
                    dispatchInbox = {},
                    formStates = persistentMapOf(),
                    onSubmitForm = { _, _ -> },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onOpenApproval = {},
                    onBack = {},
                    onToggleBotPaused = { calls.add(bot.botId to it) },
                )
            }
        }
        compose.onNodeWithText("이 봇 멈추기").performClick()
        compose.runOnIdle { assertEquals(0, calls.size) }
        compose.onNodeWithText("작업 봇에만 적용합니다. 다른 봇과 예약 설정은 그대로 유지됩니다.").assertIsDisplayed()
        compose.onNodeWithText("취소").performClick()
        compose.runOnIdle { assertEquals(0, calls.size) }
        compose.onNodeWithText("이 봇 멈추기").performClick()
        compose.onNodeWithText("멈추기").assertIsDisplayed()
        compose.runOnIdle { bot = first.copy(botId = "second") }
        compose.onNodeWithText("멈추기").assertDoesNotExist()
        compose.onNodeWithText("이 봇 멈추기").performClick()
        compose.onNodeWithText("멈추기").performClick()
        compose.runOnIdle {
            assertEquals(listOf("second" to true), calls)
            bot = bot.copy(cardState = CardState.PAUSED)
        }
        compose.onNodeWithText("다시 켜기").performClick()
        compose.runOnIdle { assertEquals(listOf("second" to true, "second" to false), calls) }
    }

    @Test
    fun catalogRequiresConfirmationAndDiscardsItDuringEmergencyStop() {
        var stopped by mutableStateOf(false)
        val calls = mutableListOf<Pair<String, Boolean>>()
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                BotCatalogScreen(
                    state = BotCatalogUiState(),
                    installedBots = persistentListOf(first),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = stopped,
                    hostMode = HostMode.NORMAL,
                    onSelectCategory = {},
                    onRetry = {},
                    onToggleBotPaused = { target, pause -> calls.add(target to pause) },
                    onOpenBot = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithText("이 봇 멈추기").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(0, calls.size) }
        compose.onNodeWithText("멈추기").assertIsDisplayed()
        compose.runOnIdle { stopped = true }
        compose.onNodeWithText("멈추기").assertDoesNotExist()
        compose.onNodeWithText("이 봇 멈추기").assertIsNotEnabled()
        compose.runOnIdle { stopped = false }
        compose.onNodeWithText("이 봇 멈추기").performScrollTo().performClick()
        compose.onNodeWithText("멈추기").performClick()
        compose.runOnIdle { assertEquals(listOf("first" to true), calls) }
    }
}
