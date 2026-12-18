package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.BotThreadScreen
import kotlinx.collections.immutable.persistentMapOf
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

    private val bot = BotSummary(
        botId = "first",
        slug = "first",
        displayName = "작업 봇",
        role = "worker",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
    )

    private val notice = "보기만 권한에서는 메시지를 보낼 수 없습니다."

    private fun show(scope: MobileScope) {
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
                    scope = scope.wire,
                )
            }
        }
    }

    @Test
    fun readOnlyScopeShowsReasonInsteadOfComposer() {
        show(MobileScope.MOBILE_READONLY)
        compose.onNodeWithText(notice).assertIsDisplayed()
        compose.onNodeWithTag("composer-input").assertDoesNotExist()
    }

    @Test
    fun ownerScopeKeepsComposerWithoutNotice() {
        show(MobileScope.MOBILE_STANDARD)
        compose.onNodeWithTag("composer-input").assertIsDisplayed()
        compose.onNodeWithText(notice).assertDoesNotExist()
    }
}
