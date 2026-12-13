package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.ui.screens.RoomWorkspaceFooter
import com.agentflow.mobile.ui.screens.resolveUserFacingRoomWorkspaceLabel
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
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
    fun resolverSuppressesInternalRoomIdsAndUuidsAndPreservesReadableLabels() {
        val sampleRoomId = "room_67259066-b818-45cf-9899-a0091ee6cd84"
        assertNull(resolveUserFacingRoomWorkspaceLabel(null, sampleRoomId))
        assertNull(resolveUserFacingRoomWorkspaceLabel("   ", sampleRoomId))
        assertNull(resolveUserFacingRoomWorkspaceLabel(sampleRoomId, sampleRoomId))
        assertNull(resolveUserFacingRoomWorkspaceLabel(sampleRoomId.uppercase(), sampleRoomId))
        assertNull(resolveUserFacingRoomWorkspaceLabel("room_cd9f9d34-98f3-41b5-bf1c-340b022e74ba", null))
        assertNull(resolveUserFacingRoomWorkspaceLabel("room-cd9f9d34-98f3-41b5-bf1c-340b022e74ba", null))
        assertNull(resolveUserFacingRoomWorkspaceLabel("cd9f9d34-98f3-41b5-bf1c-340b022e74ba", null))
        assertNull(resolveUserFacingRoomWorkspaceLabel("room_0123456789abcdef0123", null))
        assertNull(resolveUserFacingRoomWorkspaceLabel("custom-room-key", "custom-room-key"))

        assertEquals("agentflow-desk", resolveUserFacingRoomWorkspaceLabel("  agentflow-desk  ", sampleRoomId))
        assertEquals("room-p2", resolveUserFacingRoomWorkspaceLabel("room-p2", sampleRoomId))
        assertEquals("agentflow-room-1", resolveUserFacingRoomWorkspaceLabel("agentflow-room-1", sampleRoomId))
    }

    @Test
    fun roomWorkspaceFooterRendersVectorIconWithoutEmojiInDarkAndLight() {
        var darkTheme by mutableStateOf(true)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                RoomWorkspaceFooter(
                    workspaceLabel = "agentflow-desk",
                    modifier = Modifier.testTag("room-workspace-footer"),
                )
            }
        }

        listOf(true, false).forEach { isDark ->
            darkTheme = isDark
            composeRule.waitForIdle()
            composeRule.onNodeWithText("agentflow-desk").assertIsDisplayed()
            assertEquals(
                0,
                composeRule.onAllNodesWithText("📁", substring = true).fetchSemanticsNodes().size,
            )
            val footerBounds = composeRule.onNodeWithTag("room-workspace-footer").getUnclippedBoundsInRoot()
            val textBounds = composeRule.onNodeWithText("agentflow-desk").getUnclippedBoundsInRoot()
            assertTrue(textBounds.left >= footerBounds.left + AgentFlowSpacing.s2u)
            assertTrue(textBounds.right <= footerBounds.right - AgentFlowSpacing.s2u + 1.dp)
        }
    }

    @Test
    fun roomThreadScreenHidesInternalRoomUuidFooterAndShowsHumanWorkspaceLabel() {
        val rawRoomId = "room_67259066-b818-45cf-9899-a0091ee6cd84"
        var workspaceLabel by mutableStateOf<String?>(rawRoomId)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                RoomThreadScreen(
                    state = RoomThreadUiState(
                        roomId = rawRoomId,
                        room = RoomSummary(
                            roomId = rawRoomId,
                            name = "릴리즈 점검 방",
                            mode = "coordinator",
                            memberCount = 2,
                            turnSeq = 0,
                            maxHops = 6,
                            chainStatus = "idle",
                            workspaceLabel = workspaceLabel,
                        ),
                    ),
                    installedBots = persistentListOf(),
                    scope = "mobile:standard",
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = 1_700_000_000_000L,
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

        composeRule.waitForIdle()
        assertEquals(
            0,
            composeRule.onAllNodesWithText("room_67259066", substring = true).fetchSemanticsNodes().size,
        )
        assertEquals(
            0,
            composeRule.onAllNodesWithText("📁", substring = true).fetchSemanticsNodes().size,
        )

        workspaceLabel = "agentflow-desk"
        composeRule.waitForIdle()
        composeRule.onNodeWithText("agentflow-desk").assertIsDisplayed()
        assertEquals(
            0,
            composeRule.onAllNodesWithText("📁", substring = true).fetchSemanticsNodes().size,
        )
    }
}
