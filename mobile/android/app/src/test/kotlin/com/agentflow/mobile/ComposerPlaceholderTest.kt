package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ComposerPlaceholderTest {
    @get:Rule
    val compose = createComposeRule()

    private val bot = BotSummary(
        botId = "bot-1",
        slug = "alpha",
        displayName = "Alpha",
        role = "worker",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
        stateRaw = "active",
        hasServerSlug = true,
    )

    @Test
    fun eachChatSaysWhatToTypeInIt() {
        var surface by mutableStateOf("project")
        val composer = MutableStateFlow(BotChatComposerState())
        compose.setContent {
            AgentFlowTheme {
                when (surface) {
                    "project" -> ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            projectName = "독서 모임",
                            sessionId = "s",
                            session = ProjectSessionSummary(sessionId = "s", projectId = "p", title = "모집", status = "idle"),
                        ),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                    )
                    "bot" -> BotThreadScreen(
                        bot = bot,
                        live = BotLiveUiState(bot = bot),
                        composerStateFlow = composer,
                        inbox = InboxUiState(),
                        nowMs = 1_733_700_000_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> },
                        onEditChatInput = {},
                        onSendChatMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                    )
                    else -> RoomThreadScreen(
                        state = RoomThreadUiState(
                            roomId = "r",
                            room = RoomSummary(
                                roomId = "r",
                                name = "점검실",
                                mode = "coordinator",
                                memberCount = 1,
                                turnSeq = 1,
                                state = "IDLE",
                                chainStatus = "idle",
                                hopCount = 0,
                                maxHops = 5,
                                members = listOf("bot-1"),
                            ),
                        ),
                        installedBots = persistentListOf(bot),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        nowMs = 1_733_700_000_000L,
                        onEditInput = {},
                        onInsertMention = {},
                        onSendMessage = {},
                        onRetryDelivery = {},
                        onDiscardDelivery = {},
                        onUpdateRoom = { _, _, _ -> },
                        onStopRoom = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }
        compose.onNodeWithText("메시지 또는 작업을 입력하세요…").assertIsDisplayed()

        surface = "bot"
        compose.waitForIdle()
        compose.onNodeWithText("Alpha에게 메시지 입력…").assertIsDisplayed()

        surface = "room"
        compose.waitForIdle()
        compose.onNodeWithText("그룹에 할 말을 입력하세요…").assertIsDisplayed()
    }
}
