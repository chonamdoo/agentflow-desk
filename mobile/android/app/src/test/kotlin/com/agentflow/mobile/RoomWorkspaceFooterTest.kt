package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.RoomMemberDetail
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class RoomWorkspaceFooterTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun roomComposerPreservesReadOnlyAuthorizationWithoutPermanentMentionChips() {
        val roomId = "room-readonly-regression"
        val installedBots = persistentListOf(
            BotSummary(
                botId = "bot-research",
                slug = "researcher",
                displayName = "리서치 봇",
                role = "researcher",
                cardState = CardState.IDLE,
                characterState = BotCharacterState.IDLE,
                hueSlot = BotIdentity.of("bot-research").hue,
                policyEpoch = 1,
                stateRaw = "active",
            ),
        )
        var sendAttempts = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                RoomThreadScreen(
                    state = RoomThreadUiState(
                        roomId = roomId,
                        delivery = RoomDeliveryContext(roomId = roomId, scope = "mobile:readonly", slot = "slot-1"),
                        composerInput = "읽기 전용 확인",
                        room = RoomSummary(
                            roomId = roomId,
                            name = "읽기 전용 방",
                            mode = "coordinator",
                            memberCount = 1,
                            turnSeq = 0,
                            maxHops = 6,
                            chainStatus = "idle",
                            members = listOf("bot-research"),
                            memberDetails = listOf(
                                RoomMemberDetail(botId = "bot-research", ordinal = 0, displayName = "리서치 봇", state = "active"),
                            ),
                        ),
                    ),
                    installedBots = installedBots,
                    scope = "mobile:readonly",
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = 1_700_000_000_000L,
                    onEditInput = {},
                    onInsertMention = {},
                    onSendMessage = { sendAttempts += 1 },
                    onRetryDelivery = {},
                    onDiscardDelivery = {},
                    onUpdateRoom = { _, _, _ -> },
                    onStopRoom = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }

        composeRule.waitForIdle()
        assertEquals(0, composeRule.onAllNodesWithText("@리서치 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithText("멤버 편집", useUnmergedTree = true).fetchSemanticsNodes().size)
        composeRule.onNodeWithTag("composer-primary-action").assertIsNotEnabled()
        assertEquals(0, sendAttempts)
    }
}
