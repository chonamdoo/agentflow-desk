package com.agentflow.mobile

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RoomOwnerCard
import com.agentflow.mobile.core.model.RoomOwnerCardKind
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.domain.repository.RoomSubmission
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class RoomStopTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val room = RoomSummary(
        roomId = "room-1",
        name = "점검 방",
        mode = "coordinator",
        memberCount = 2,
        turnSeq = 1,
        maxHops = 4,
        chainStatus = "running",
        state = "TURN_ACTIVE",
        activeChainId = "chain-1",
        members = listOf("bot-a", "bot-b"),
    )
    private val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 4)
    private var stops = 0
    private var sends = 0
    private var stopResult: Result<RoomSummary> = Result.success(room.copy(state = "HALTED", chainStatus = "halted"))

    private val repository = object : TestRoomRepository {
        override suspend fun listRooms() = Result.success(listOf(room))
        override suspend fun getRoom(roomId: String) = Result.success(room)
        override suspend fun createRoom(
            name: String,
            botIds: List<String>,
            mode: String,
            maxHops: Int?,
            coordinatorBotId: String?,
            starterPrompt: String?,
        ) = Result.success(room)
        override suspend fun updateRoom(
            roomId: String,
            name: String?,
            botIds: List<String>?,
            mode: String?,
            maxHops: Int?,
            coordinatorBotId: String?,
        ) = Result.success(room)
        override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> =
            error("Unexpected submit")
        override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> {
            stops += 1
            return stopResult
        }
        override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = events
    }
    private var scope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
    private var darkTheme by mutableStateOf(true)
    private val botName = "이름이 아주 긴 검증 담당 봇 ".repeat(4).trim()
    private lateinit var vm: RoomThreadViewModel

    private fun show() {
        vm = RoomThreadViewModel(repository)
        composeRule.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme(darkTheme = darkTheme) {
                RoomThreadScreen(
                    state = state,
                    installedBots = persistentListOf(),
                    scope = scope,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = System.currentTimeMillis(),
                    onEditInput = {},
                    onInsertMention = {},
                    onSendMessage = { sends += 1 },
                    onRetryDelivery = {},
                    onDiscardDelivery = {},
                    onUpdateRoom = { _, _, _ -> },
                    onStopRoom = { vm.stopRoom() },
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        composeRule.runOnIdle { vm.openRoom("room-1", room) }
        composeRule.waitForIdle()
        respond("bot-b", botName, hop = 1)
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(botName))
    }

    private fun respond(botId: String, displayName: String, hop: Int) {
        composeRule.runOnIdle {
            assertTrue(
                events.tryEmit(
                    DeskRealtimeEvent.RoomProgressReceived(
                        RoomProgressState(
                            roomId = "room-1",
                            chainId = "chain-1",
                            botId = botId,
                            displayName = displayName,
                            provider = "unseen-provider",
                            model = "unseen-model-1",
                            hop = hop,
                            updatedAtEpochMs = System.currentTimeMillis(),
                        ),
                    ),
                ),
            )
        }
        composeRule.waitForIdle()
    }

    private fun primaryAction() = composeRule.onNodeWithTag("composer-primary-action")

    private fun assertOnlyTheComposerStops() {
        composeRule.onAllNodesWithText("멈추기", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(1)
        composeRule.onNode(hasTestTag("composer-primary-action") and hasContentDescription("멈추기")).assertIsDisplayed()
    }

    @Test
    fun theComposerIsTheOnlyPlaceToStopARunningRoom() {
        show()
        listOf(true, false).forEach { dark ->
            darkTheme = dark
            composeRule.waitForIdle()
            assertOnlyTheComposerStops()
        }
        primaryAction().performClick()
        composeRule.waitForIdle()
        assertEquals(1, stops)
        assertTrue(vm.state.value.room!!.isHalted)
    }

    @Test
    fun aDraftTurnsTheStopIntoSendUntilItIsCleared() {
        show()
        composeRule.runOnIdle { vm.editInput("이어서 볼 내용") }
        composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(0)
        primaryAction().performClick()
        composeRule.waitForIdle()
        assertEquals(1, sends)
        assertEquals(0, stops)
        composeRule.runOnIdle { vm.editInput("") }
        composeRule.waitForIdle()
        assertOnlyTheComposerStops()
    }

    @Test
    fun refusedStopKeepsTheRunningBotAndCanBeRetried() {
        stopResult = Result.failure(IllegalStateException("지금은 멈출 수 없습니다."))
        show()
        primaryAction().performClick()
        composeRule.waitForIdle()
        assertEquals("지금은 멈출 수 없습니다.", vm.state.value.errorMessage)
        assertEquals("bot-b", vm.state.value.activeProgress?.botId)
        primaryAction().performClick()
        composeRule.waitForIdle()
        assertEquals(2, stops)
    }

    @Test
    fun readonlyConnectionCannotStop() {
        show()
        scope = MobileScope.MOBILE_READONLY.wire
        composeRule.waitForIdle()
        primaryAction().assertIsNotEnabled().performClick()
        composeRule.waitForIdle()
        assertEquals(0, stops)
    }

    @Test
    fun aBotFromAnUnknownProviderShowsItsModelAndCanBeStopped() {
        show()
        assertEquals("unseen-provider · unseen-model-1", vm.state.value.activeProgress?.providerModelBadge)
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("unseen-model-1", substring = true))
        composeRule.onNodeWithText("unseen-model-1", substring = true).assertIsDisplayed()
        primaryAction().performClick()
        composeRule.waitForIdle()
        assertEquals(1, stops)
    }

    @Test
    fun aReadonlyDeviceSeesWhyItCannotSendAndHasNoSendControls() {
        show()
        composeRule.onNodeWithText(RoomSendMode.STOP_AND_SEND.labelKo).assertExists()
        composeRule.onAllNodes(hasSetTextAction()).assertCountEquals(1)
        composeRule.onNodeWithTag("room-composer-locked").assertDoesNotExist()
        scope = MobileScope.MOBILE_READONLY.wire
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("room-composer-locked").assertIsDisplayed()
        RoomSendMode.entries.forEach { composeRule.onAllNodesWithText(it.labelKo).assertCountEquals(0) }
        composeRule.onAllNodesWithText("딥 드릴").assertCountEquals(0)
        composeRule.onAllNodes(hasSetTextAction()).assertCountEquals(0)
    }

    @Test
    fun aManualStopIsNamedAsOne() {
        stopResult = Result.success(
            room.copy(
                state = "HALTED_LOOP",
                chainStatus = "halted",
                haltReason = "manual_halt",
                ownerCards = persistentListOf(
                    RoomOwnerCard("card-1", RoomOwnerCardKind.HALTED_LOOP, roomId = "room-1", reason = "manual_halt"),
                ),
            ),
        )
        show()
        primaryAction().performClick()
        composeRule.waitForIdle()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("사용자가 직접 멈췄습니다."))
        composeRule.onAllNodesWithText("사용자가 직접 멈췄습니다.").assertCountEquals(1)
        composeRule.onAllNodesWithText("manual_halt", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("반복 중단", substring = true).assertCountEquals(0)
    }
}
