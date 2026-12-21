package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.RoomMemberDetail
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.ui.screens.RoomWorkspaceFooter
import com.agentflow.mobile.ui.screens.resolveUserFacingRoomWorkspaceLabel
import kotlin.math.abs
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
    fun resolverSuppressesInternalRoomIdsUuidsAndSanitizedSegmentsAndPreservesReadableLabels() {
        val sampleRoomId = "room_67259066-b818-45cf-9899-a0091ee6cd84"
        assertNull(resolveUserFacingRoomWorkspaceLabel(null, sampleRoomId))
        assertNull(resolveUserFacingRoomWorkspaceLabel("   ", sampleRoomId))
        assertNull(resolveUserFacingRoomWorkspaceLabel(sampleRoomId, sampleRoomId))
        assertNull(resolveUserFacingRoomWorkspaceLabel(sampleRoomId.uppercase(), sampleRoomId))
        assertNull(resolveUserFacingRoomWorkspaceLabel("room_cd9f9d34-98f3-41b5-bf1c-340b022e74ba", null))
        assertNull(resolveUserFacingRoomWorkspaceLabel("room-cd9f9d34-98f3-41b5-bf1c-340b022e74ba", null))
        assertNull(resolveUserFacingRoomWorkspaceLabel("cd9f9d34-98f3-41b5-bf1c-340b022e74ba", null))
        assertNull(resolveUserFacingRoomWorkspaceLabel("room_0123456789abcdef0123", null))
        assertNull(resolveUserFacingRoomWorkspaceLabel("room-0123456789abcdef0123", null))
        assertNull(resolveUserFacingRoomWorkspaceLabel("custom-room-key", "custom-room-key"))
        assertNull(resolveUserFacingRoomWorkspaceLabel("roomalphabeta-a1b2c3d4", "room:alpha/beta"))
        assertNull(resolveUserFacingRoomWorkspaceLabel("default", "그룹/테스트"))
        val overlongRoomId = "room_" + "a".repeat(60)
        val overlongSanitized = overlongRoomId.take(48) + "-deadbeef"
        assertNull(resolveUserFacingRoomWorkspaceLabel(overlongSanitized, overlongRoomId))

        assertEquals("agentflow-desk", resolveUserFacingRoomWorkspaceLabel("  agentflow-desk  ", sampleRoomId))
        assertEquals("room-p2", resolveUserFacingRoomWorkspaceLabel("room-p2", sampleRoomId))
        assertEquals("agentflow-room-1", resolveUserFacingRoomWorkspaceLabel("agentflow-room-1", sampleRoomId))
        assertEquals("default", resolveUserFacingRoomWorkspaceLabel("default", sampleRoomId))
    }

    @Test
    fun roomWorkspaceFooterRendersVectorIconAccessibilityContextAndLongLabelWithinWidthBounds() {
        var darkTheme by mutableStateOf(true)
        val longLabel = "agentflow-desk-mobile-android-very-long-workspace-directory-name-exceeding-eighty-characters-for-ellipsis-check"
        var label by mutableStateOf("agentflow-desk")
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                RoomWorkspaceFooter(
                    workspaceLabel = label,
                    modifier = Modifier.testTag("room-workspace-footer"),
                )
            }
        }

        listOf(true, false).forEach { isDark ->
            darkTheme = isDark
            label = "agentflow-desk"
            composeRule.waitForIdle()
            composeRule.onNodeWithText("agentflow-desk", useUnmergedTree = true).assertIsDisplayed()
            composeRule.onNodeWithContentDescription("작업 공간: agentflow-desk").assertIsDisplayed()
            assertEquals(
                0,
                composeRule.onAllNodesWithText("📁", substring = true, useUnmergedTree = true).fetchSemanticsNodes().size,
            )
            val footerBounds = composeRule.onNodeWithTag("room-workspace-footer").getUnclippedBoundsInRoot()
            val textBounds = composeRule.onNodeWithText("agentflow-desk", useUnmergedTree = true).getUnclippedBoundsInRoot()
            assertTrue(textBounds.left >= footerBounds.left + AgentFlowSpacing.s2u)
            assertTrue(textBounds.right <= footerBounds.right - AgentFlowSpacing.s2u + 1.dp)

            label = longLabel
            composeRule.waitForIdle()
            composeRule.onNodeWithContentDescription("작업 공간: $longLabel").assertIsDisplayed()
            val longFooterBounds = composeRule.onNodeWithTag("room-workspace-footer").getUnclippedBoundsInRoot()
            val longTextBounds = composeRule.onNodeWithText(longLabel, useUnmergedTree = true).getUnclippedBoundsInRoot()
            assertTrue(longFooterBounds.right <= 360.dp + 1.dp)
            assertTrue(longTextBounds.right <= longFooterBounds.right - AgentFlowSpacing.s2u + 1.dp)
            assertTrue((longTextBounds.bottom - longTextBounds.top) <= 24.dp)
        }
    }

    @Test
    fun roomThreadScreenHidesNullBlankAndInternalRoomUuidFooterAndShowsHumanWorkspaceLabel() {
        val rawRoomId = "room_67259066-b818-45cf-9899-a0091ee6cd84"
        var workspaceLabel by mutableStateOf<String?>(null)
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

        listOf(null, "   ", rawRoomId, "room-0123456789abcdef0123").forEach { hidden ->
            workspaceLabel = hidden
            composeRule.waitForIdle()
            assertEquals(
                0,
                composeRule.onAllNodesWithContentDescription("작업 공간:", substring = true).fetchSemanticsNodes().size,
            )
            assertEquals(
                0,
                composeRule.onAllNodesWithText("room_67259066", substring = true, useUnmergedTree = true).fetchSemanticsNodes().size,
            )
            assertEquals(
                0,
                composeRule.onAllNodesWithText("📁", substring = true, useUnmergedTree = true).fetchSemanticsNodes().size,
            )
        }

        workspaceLabel = "agentflow-desk"
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("room-workspace-footer").assertIsDisplayed()
        composeRule.onNodeWithContentDescription("작업 공간: agentflow-desk").assertIsDisplayed()
        composeRule.onNodeWithText("agentflow-desk", useUnmergedTree = true).assertIsDisplayed()
        assertEquals(
            0,
            composeRule.onAllNodesWithText("📁", substring = true, useUnmergedTree = true).fetchSemanticsNodes().size,
        )

        val longLabel = "agentflow-desk-mobile-android-very-long-workspace-directory-name-exceeding-eighty-characters-for-ellipsis-check"
        workspaceLabel = longLabel
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("room-workspace-footer").assertIsDisplayed()
        composeRule.onNodeWithContentDescription("작업 공간: $longLabel").assertIsDisplayed()
        composeRule.onNodeWithText(longLabel, useUnmergedTree = true).assertIsDisplayed()
        val longFooterBounds = composeRule.onNodeWithTag("room-workspace-footer").getUnclippedBoundsInRoot()
        val longTextBounds = composeRule.onNodeWithText(longLabel, useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue(longFooterBounds.right <= 360.dp + 1.dp)
        assertTrue(longFooterBounds.bottom <= 740.dp - AgentFlowSpacing.s1u)
        assertTrue(longTextBounds.right <= longFooterBounds.right - AgentFlowSpacing.s2u + 1.dp)
        assertTrue((longTextBounds.bottom - longTextBounds.top) <= 24.dp)
        assertEquals(
            0,
            composeRule.onAllNodesWithText("📁", substring = true, useUnmergedTree = true).fetchSemanticsNodes().size,
        )
    }

    @Test
    fun roomComposerHidesPermanentMentionChipsShowsOnAtQueryFiltersAndDismissesAfterSelection() {
        val roomId = "room-mention-regression"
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
            BotSummary(
                botId = "bot-dev",
                slug = "developer",
                displayName = "개발 봇",
                role = "developer",
                cardState = CardState.IDLE,
                characterState = BotCharacterState.IDLE,
                hueSlot = BotIdentity.of("bot-dev").hue,
                policyEpoch = 1,
                stateRaw = "active",
            ),
            BotSummary(
                botId = "bot-paused",
                slug = "paused-bot",
                displayName = "휴식 봇",
                role = "reviewer",
                cardState = CardState.PAUSED,
                characterState = BotCharacterState.PAUSED,
                hueSlot = BotIdentity.of("bot-paused").hue,
                policyEpoch = 1,
                stateRaw = "paused",
            ),
        )
        val initialAttachment = ChatAttachmentDraft(
            id = "att-1",
            name = "spec.md",
            mimeType = "text/markdown",
            dataBase64 = "aGVsbG8=",
            sizeBytes = 5L,
        )
        var state by mutableStateOf(
            RoomThreadUiState(
                roomId = roomId,
                delivery = RoomDeliveryContext(roomId = roomId, scope = "mobile:standard", slot = "slot-1"),
                room = RoomSummary(
                    roomId = roomId,
                    name = "릴리즈 점검 방",
                    mode = "coordinator",
                    memberCount = 3,
                    turnSeq = 0,
                    maxHops = 6,
                    chainStatus = "idle",
                    members = listOf("bot-research", "bot-dev", "bot-paused"),
                    memberDetails = listOf(
                        RoomMemberDetail(botId = "bot-research", ordinal = 0, displayName = "리서치 봇", state = "active"),
                        RoomMemberDetail(botId = "bot-dev", ordinal = 1, displayName = "개발 봇", state = "active"),
                        RoomMemberDetail(botId = "bot-paused", ordinal = 2, displayName = "휴식 봇", state = "paused"),
                    ),
                    workspaceLabel = "agentflow-desk",
                ),
                attachments = persistentListOf(initialAttachment),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                RoomThreadScreen(
                    state = state,
                    installedBots = installedBots,
                    scope = "mobile:standard",
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = 1_700_000_000_000L,
                    onEditInput = { text -> state = RoomThreadReducer.editInput(state, text) },
                    onRemoveAttachment = { id -> state = RoomThreadReducer.removeAttachment(state, id) },
                    onInsertMention = { handle ->
                        val updated = RoomThreadReducer.applyAtMention(state.composerInput, handle)
                        state = RoomThreadReducer.editInput(state, updated)
                    },
                    onSendMessage = {},
                    onRetryDelivery = {},
                    onDiscardDelivery = {},
                    onSelectSendMode = { mode -> state = RoomThreadReducer.selectSendMode(state, mode) },
                    onSelectReplyTarget = { target -> state = RoomThreadReducer.selectReplyTarget(state, target) },
                    onToggleDeepDrill = { state = state.copy(deepDrill = !state.deepDrill) },
                    onUpdateRoom = { _, _, _ -> },
                    onStopRoom = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }

        composeRule.waitForIdle()
        assertEquals(0, composeRule.onAllNodesWithText("@리서치 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithText("@개발 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithText("@휴식 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
        composeRule.onNodeWithText("딥 드릴", useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithContentDescription("답장 대상 선택, 답장: 자동").assertIsDisplayed()
        composeRule.onNodeWithTag("composer-plus-button").assertIsDisplayed()
        composeRule.onNodeWithTag("composer-attachment-att-1").assertIsDisplayed()

        composeRule.onNodeWithContentDescription("첨부 삭제").performClick()
        composeRule.waitForIdle()
        assertTrue(state.attachments.isEmpty())
        val idleDeepDrillBounds = composeRule.onNodeWithText("딥 드릴", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val idleComposerBounds = composeRule.onNodeWithTag("composer-container").getUnclippedBoundsInRoot()
        val idleGap = idleComposerBounds.top - idleDeepDrillBounds.bottom
        assertTrue(idleGap >= 0.dp)

        composeRule.onNodeWithTag("composer-input").performTextReplacement("@")
        composeRule.waitForIdle()
        composeRule.onNodeWithText("@리서치 봇", useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithText("@개발 봇", useUnmergedTree = true).assertIsDisplayed()
        assertEquals(0, composeRule.onAllNodesWithText("@휴식 봇", useUnmergedTree = true).fetchSemanticsNodes().size)

        listOf("user@example.com", "foo@", "일반 메시지").forEach { nonQuery ->
            composeRule.onNodeWithTag("composer-input").performTextReplacement(nonQuery)
            composeRule.waitForIdle()
            assertEquals(0, composeRule.onAllNodesWithText("@리서치 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
            assertEquals(0, composeRule.onAllNodesWithText("@개발 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
        }

        composeRule.onNodeWithTag("composer-input").performTextReplacement("안녕 @")
        composeRule.waitForIdle()
        composeRule.onNodeWithText("@리서치 봇", useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithText("@개발 봇", useUnmergedTree = true).assertIsDisplayed()

        composeRule.onNodeWithTag("composer-input").performTextReplacement("안녕 @dev")
        composeRule.waitForIdle()
        assertEquals(0, composeRule.onAllNodesWithText("@리서치 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
        composeRule.onNodeWithText("@개발 봇", useUnmergedTree = true).assertIsDisplayed()

        composeRule.onNodeWithTag("composer-input").performTextReplacement("안녕 @리서치봇")
        composeRule.waitForIdle()
        composeRule.onNodeWithText("@리서치 봇", useUnmergedTree = true).assertIsDisplayed()
        assertEquals(0, composeRule.onAllNodesWithText("@개발 봇", useUnmergedTree = true).fetchSemanticsNodes().size)

        composeRule.onNodeWithTag("composer-input").performTextReplacement("안녕 @zzz")
        composeRule.waitForIdle()
        assertEquals(0, composeRule.onAllNodesWithText("@리서치 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithText("@개발 봇", useUnmergedTree = true).fetchSemanticsNodes().size)

        composeRule.onNodeWithTag("composer-input").performTextReplacement("안녕 @리서")
        composeRule.waitForIdle()
        composeRule.onNodeWithText("@리서치 봇", useUnmergedTree = true).assertIsDisplayed()
        assertEquals(0, composeRule.onAllNodesWithText("@개발 봇", useUnmergedTree = true).fetchSemanticsNodes().size)

        composeRule.onNodeWithText("@리서치 봇", useUnmergedTree = true).performClick()
        composeRule.waitForIdle()
        assertEquals("안녕 @researcher ", state.composerInput)
        assertEquals(0, composeRule.onAllNodesWithText("@리서치 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithText("@개발 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
        val dismissedDeepDrillBounds = composeRule.onNodeWithText("딥 드릴", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val dismissedComposerBounds = composeRule.onNodeWithTag("composer-container").getUnclippedBoundsInRoot()
        val dismissedGap = dismissedComposerBounds.top - dismissedDeepDrillBounds.bottom
        assertTrue(abs((dismissedGap - idleGap).value) <= 1f)

        composeRule.onNodeWithText("딥 드릴", useUnmergedTree = true).performClick()
        composeRule.waitForIdle()
        assertTrue(state.deepDrill)
        composeRule.onNodeWithText("딥 드릴 ON", useUnmergedTree = true).assertIsDisplayed()

        composeRule.onNodeWithContentDescription("답장 대상 선택, 답장: 자동").performClick()
        composeRule.waitForIdle()
        composeRule.onNode(hasText("개발 봇") and hasClickAction()).performClick()
        composeRule.waitForIdle()
        assertEquals(RoomReplyTarget.Bot(botId = "bot-dev", botName = "개발 봇"), state.replyTarget)
        composeRule.onNodeWithContentDescription("답장 대상 선택, 답장: 개발 봇").assertIsDisplayed()

        state = state.copy(room = state.room?.copy(chainStatus = "running"))
        composeRule.waitForIdle()
        RoomSendMode.entries.forEach { mode ->
            composeRule.onNodeWithText(mode.labelKo, useUnmergedTree = true).performScrollTo().assertIsDisplayed()
        }
        composeRule.onNodeWithText(RoomSendMode.QUEUE.labelKo, useUnmergedTree = true).performScrollTo().performClick()
        composeRule.waitForIdle()
        assertEquals(RoomSendMode.QUEUE, state.selectedSendMode)
        assertEquals(0, composeRule.onAllNodesWithText("@리서치 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithText("@개발 봇", useUnmergedTree = true).fetchSemanticsNodes().size)
    }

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
