package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import com.agentflow.mobile.ui.screens.BotThreadScreen
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class BotComposedCardReplyTest {
    @get:Rule
    val compose = createComposeRule()

    private val replies = mutableListOf<Pair<String, String>>()
    private var scope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)

    @Test
    fun aBotCardSendsItsAnswerOnlyForTheOwner() {
        val block = Json.parseToJsonElement(
            """{"blockId":"pick","catalogId":"agentflow.a2ui.v1","components":[""" +
                """{"id":"root","component":"Card","child":"go"},""" +
                """{"id":"go","component":"Button","text":"보내기","action":{"event":{"name":"card.reply"}}}]}""",
        ).jsonObject
        val cards = GenUiActivityMapper.evaluateStoredBlocks("작업 봇", listOf(block)).toImmutableList()
        val bot = BotSummary(
            botId = "first",
            slug = "first",
            displayName = "작업 봇",
            role = "worker",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotThreadScreen(
                    bot = bot,
                    live = BotLiveUiState(bot = bot, genUiBlocks = cards),
                    inbox = InboxUiState(),
                    nowMs = 0L,
                    dispatchInbox = {},
                    formStates = persistentMapOf(),
                    onSubmitForm = { _, _ -> },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onOpenApproval = {},
                    onBack = {},
                    scope = scope,
                    grantedScope = scope,
                    onCardReply = { card, reply -> replies += card to reply },
                )
            }
        }
        compose.onNodeWithTag("composed_button_go").assertIsEnabled().performClick()
        compose.runOnIdle {
            assertEquals(listOf("genui:pick" to "보내기"), replies)
            scope = MobileScope.MOBILE_READONLY.wire
        }
        compose.onNodeWithTag("composed_button_go").assertIsNotEnabled()
    }
}
