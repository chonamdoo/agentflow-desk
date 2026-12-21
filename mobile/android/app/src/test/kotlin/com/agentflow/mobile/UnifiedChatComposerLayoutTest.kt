package com.agentflow.mobile

import android.view.View
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.BotStopPhase
import com.agentflow.mobile.domain.mvi.BotStopState
import com.agentflow.mobile.domain.mvi.BotStopTarget
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlin.math.roundToInt
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class UnifiedChatComposerLayoutTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun sampleBot(
        id: String = "bot-1",
        name: String = "Alpha",
        cardState: CardState = CardState.WORKING,
    ) = BotSummary(
        botId = id,
        slug = id,
        displayName = name,
        role = "worker",
        cardState = cardState,
        characterState = BotCharacterState.WORKING,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
        activeRunId = "run-1",
        stateRaw = "active",
    )

    private fun pumpFrames() {
        composeRule.mainClock.advanceTimeBy(120L)
        composeRule.waitForIdle()
    }

    private fun assertPickerLayout(vararg labels: String) {
        val arrows = composeRule.onAllNodesWithTag("composer-picker-arrow", useUnmergedTree = true)
        val pills = composeRule.onAllNodesWithTag("composer-picker-pill", useUnmergedTree = true)
        var previousRight = 0.dp
        labels.forEachIndexed { index, label ->
            val chip = composeRule.onNodeWithText(label).assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("$label height=${chip.bottom - chip.top}", chip.bottom - chip.top >= AgentFlowComponentSize.controlMd)
            assertTrue("$label width=${chip.right - chip.left}", chip.right - chip.left >= AgentFlowComponentSize.controlMd)
            assertTrue(chip.left >= previousRight)
            previousRight = chip.right
            val icon = arrows[index].assertIsDisplayed().fetchSemanticsNode()
            val visible = icon.boundsInRoot
            val text = composeRule.onNodeWithText(label, useUnmergedTree = true)
                .assertIsDisplayed().fetchSemanticsNode().boundsInRoot
            assertTrue("$label icon clipped horizontally", visible.width + 0.5f >= icon.size.width)
            assertTrue("$label icon clipped vertically", visible.height + 0.5f >= icon.size.height)
            assertTrue("$label text and icon overlap", text.right <= visible.left)
            val arrow = arrows[index].getUnclippedBoundsInRoot()
            val pill = pills[index].assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("$label icon outside pill", arrow.top >= pill.top && arrow.bottom <= pill.bottom)
            val inset = pill.right - arrow.right
            assertEquals(AgentFlowSpacing.s1_5u, inset)
            assertEquals(AgentFlowComponentSize.iconMd, arrow.right - arrow.left)
        }
        arrows.assertCountEquals(labels.size)
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun longModelAndEffortHaveEqualArrowInsetsAndSeparateTouchTargetsAt320dp() {
        lateinit var root: View
        lateinit var inputModes: InputModeManager
        val model = ChatModelOption(
            accountId = "account",
            provider = "provider",
            model = "model",
            label = "아주 긴 모델 이름을 선택해도 오른쪽의 화살표가 보여야 합니다",
            efforts = listOf("medium", "xhigh"),
            effort = "xhigh",
        )
        var selected by mutableStateOf<ChatModelOption?>(model)
        var darkTheme by mutableStateOf(true)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                root = LocalView.current
                inputModes = LocalInputModeManager.current
                Box(Modifier.width(320.dp)) {
                    UnifiedChatComposer(
                        value = "",
                        placeholder = "메시지 보내기",
                        canSend = false,
                        isSending = false,
                        onEdit = {},
                        onSend = {},
                        modelTargetId = "thread",
                        selectedModel = selected,
                        onLoadModels = { Result.success(listOf(model)) },
                        onSelectModel = { selected = it },
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("composer-model-picker").assertCountEquals(1)
            composeRule.onAllNodesWithTag("composer-picker-pill", useUnmergedTree = true).assertCountEquals(1)
            composeRule.onAllNodesWithText("매우 높음").assertCountEquals(0)
            composeRule.onAllNodesWithContentDescription("음성 입력 시작").assertCountEquals(1)
            composeRule.onAllNodesWithContentDescription("보내기, 입력 필요").assertCountEquals(1)
            assertPickerLayout(model.label)

            val modelBounds = composeRule.onNodeWithText(model.label).assertIsDisplayed().getUnclippedBoundsInRoot()
            val micBounds = composeRule.onNodeWithTag("composer-voice-trigger").assertIsDisplayed().getUnclippedBoundsInRoot()
            val sendBounds = composeRule.onNodeWithTag("composer-primary-action").assertIsDisplayed().getUnclippedBoundsInRoot()
            assertEquals(AgentFlowComponentSize.controlMd, micBounds.right - micBounds.left)
            assertEquals(AgentFlowComponentSize.controlMd, micBounds.bottom - micBounds.top)
            assertEquals(AgentFlowComponentSize.controlMd, sendBounds.right - sendBounds.left)
            assertEquals(AgentFlowComponentSize.controlMd, sendBounds.bottom - sendBounds.top)
            assertTrue(modelBounds.left >= 0.dp)
            assertTrue(modelBounds.right <= micBounds.left)
            assertTrue(micBounds.right <= sendBounds.left)
            assertTrue(sendBounds.right <= 320.dp)
            assertEquals(modelBounds.top, micBounds.top)
            assertEquals(modelBounds.bottom, micBounds.bottom)
            assertEquals(micBounds.top, sendBounds.top)
            assertEquals(micBounds.bottom, sendBounds.bottom)

            val colors = if (isDark) AgentFlowDarkColors else AgentFlowLightColors
            fun assertModelFocus(focused: Boolean) {
                pumpFrames()
                val bounds = composeRule.onAllNodesWithTag("composer-picker-pill", useUnmergedTree = true)[0]
                    .fetchSemanticsNode().boundsInRoot
                val image = composeRule.runOnIdle { root.drawToBitmap() }
                val width = bounds.width.roundToInt()
                val height = bounds.height.roundToInt()
                val pixels = IntArray(width * height)
                image.getPixels(pixels, 0, width, bounds.left.roundToInt(), bounds.top.roundToInt(), width, height)
                assertEquals("model ring dark=$isDark", focused, pixels.any { it == colors.ring.toArgb() })
            }

            composeRule.runOnIdle { inputModes.requestInputMode(InputMode.Keyboard) }
            assertModelFocus(false)
            composeRule.onNodeWithText(model.label)
                .performSemanticsAction(SemanticsActions.RequestFocus)
                .assertIsFocused()
            assertModelFocus(true)
            assertPickerLayout(model.label)
            composeRule.onNodeWithTag("composer-voice-trigger")
                .performSemanticsAction(SemanticsActions.RequestFocus)
                .assertIsFocused()
            composeRule.onNodeWithText(model.label).assertIsNotFocused()
            assertModelFocus(false)
        }

        composeRule.onNodeWithText(model.label).performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("모델 선택").assertIsDisplayed()
        composeRule.onNodeWithText("추론 강도").assertIsDisplayed()
        composeRule.onNodeWithText("매우 높음").assertIsDisplayed().assertIsSelected()
        composeRule.onNodeWithText("보통").assertIsDisplayed().assertIsNotSelected().performClick()
        composeRule.waitForIdle()
        assertEquals(model.withEffort("medium"), selected)
        composeRule.onNodeWithText("보통").assertIsSelected()
        composeRule.onNodeWithText("매우 높음").assertIsNotSelected()
        composeRule.onNodeWithContentDescription("닫기").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithContentDescription("모델 및 추론 강도 선택, 보통, ${model.label}").assertIsDisplayed()
    }

    @Test
    fun composerRunningStopBoundsPassInDarkAndLightAt360dp() {
        var darkTheme by mutableStateOf(true)
        var stopClicks = 0
        var sendClicks = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.width(360.dp)) {
                    UnifiedChatComposer(
                        value = "",
                        placeholder = "메시지 보내기",
                        canSend = false,
                        isSending = false,
                        onEdit = {},
                        onSend = { sendClicks += 1 },
                        isRunning = true,
                        onStop = { stopClicks += 1 },
                        onOpenPlus = {},
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(1)
            composeRule.onAllNodesWithContentDescription("보내기").assertCountEquals(0)
            val stopNode = composeRule.onNodeWithContentDescription("멈추기")
            stopNode.assertIsDisplayed()
            val stopBounds = stopNode.getUnclippedBoundsInRoot()
            val stopWidthDp = (stopBounds.right - stopBounds.left).value
            val stopHeightDp = (stopBounds.bottom - stopBounds.top).value
            println("LAYOUT_MEASURE composer_stop dark=$isDark left=${stopBounds.left.value} right=${stopBounds.right.value} width=$stopWidthDp height=$stopHeightDp")
            assertTrue("stop width >= 36dp (actual=$stopWidthDp)", stopWidthDp >= 36f)
            assertTrue("stop height >= 36dp (actual=$stopHeightDp)", stopHeightDp >= 36f)
            assertTrue("stop left >= 0dp (actual=${stopBounds.left.value})", stopBounds.left.value >= 0f)
            assertTrue("stop right <= 360dp (actual=${stopBounds.right.value})", stopBounds.right.value <= 360.5f)
            stopNode.performClick()
        }
        assertEquals(2, stopClicks)
        assertEquals(0, sendClicks)
    }

    @Test
    fun composerTypingOrAttachmentReplacesStopWithSendAt360dp() {
        var draft by mutableStateOf("방향 수정")
        var attachments by mutableStateOf(emptyList<ChatAttachmentDraft>())
        var stopClicks = 0
        var sendClicks = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp)) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지 보내기",
                        canSend = draft.isNotBlank() || attachments.isNotEmpty(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = { sendClicks += 1 },
                        isRunning = true,
                        onStop = { stopClicks += 1 },
                        onOpenPlus = {},
                        attachments = attachments,
                    )
                }
            }
        }

        composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(0)
        val sendNode = composeRule.onNodeWithContentDescription("보내기")
        sendNode.assertIsDisplayed()
        val sendBounds = sendNode.getUnclippedBoundsInRoot()
        println("LAYOUT_MEASURE composer_typed_send left=${sendBounds.left.value} right=${sendBounds.right.value} width=${(sendBounds.right - sendBounds.left).value} height=${(sendBounds.bottom - sendBounds.top).value}")
        assertTrue(sendBounds.right.value <= 360.5f)
        sendNode.performClick()
        assertEquals(1, sendClicks)
        assertEquals(0, stopClicks)

        draft = ""
        attachments = listOf(
            ChatAttachmentDraft(
                id = "att-1",
                name = "spec.png",
                mimeType = "image/png",
                dataBase64 = "AA==",
                sizeBytes = 1024L,
            ),
        )
        composeRule.waitForIdle()
        composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(0)
        composeRule.onNodeWithContentDescription("보내기").assertIsDisplayed().performClick()
        assertEquals(2, sendClicks)
        assertEquals(0, stopClicks)
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun roomThreadRunningHasSingleStopButtonStrictlyInComposerAt360dp() {
        checkRoomComposer(360, RoomReplyTarget.Auto)
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun longKoreanReplyTargetKeepsArrowAndStopSeparateAt320dp() {
        checkRoomComposer(320, RoomReplyTarget.Bot("bot-b", "신규 프로젝트 디자인 검수와 사용성 검증을 담당하는 봇"))
    }

    private fun checkRoomComposer(width: Int, target: RoomReplyTarget) {
        composeRule.mainClock.autoAdvance = false
        val botA = sampleBot("bot-a", "Alpha")
        val botB = sampleBot("bot-b", (target as? RoomReplyTarget.Bot)?.botName ?: "Beta")
        val room = RoomSummary(
            roomId = "room-1",
            name = "출시 점검실",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            state = "TURN_ACTIVE",
            chainStatus = "running",
            turnOwner = "bot-a",
            hopCount = 1,
            maxHops = 5,
            members = listOf("bot-a", "bot-b"),
        )
        val roomState = RoomThreadUiState(
            roomId = "room-1",
            room = room,
            replyTarget = target,
            activeProgress = RoomProgressState(
                roomId = "room-1",
                botId = "bot-a",
                displayName = "Alpha",
                phase = "thinking",
                label = "검토 중",
                hop = 1,
                maxHops = 5,
                updatedAtEpochMs = 10_000L,
            ),
        )
        var darkTheme by mutableStateOf(true)
        var stopRoomClicks = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.width(width.dp).height(760.dp)) {
                    RoomThreadScreen(
                        state = roomState,
                        installedBots = persistentListOf(botA, botB),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        nowMs = 12_000L,
                        onEditInput = {},
                        onInsertMention = {},
                        onSendMessage = {},
                        onRetryDelivery = { error("No pending delivery") },
                        onDiscardDelivery = { error("No pending delivery") },
                        onUpdateRoom = { _, _, _ -> },
                        onStopRoom = { stopRoomClicks += 1 },
                        onRetry = {},
                        onBack = {},
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            pumpFrames()
            assertPickerLayout(target.chipLabelKo)
            composeRule.onAllNodesWithText("멈추기").assertCountEquals(0)
            composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(1)
            val stopNode = composeRule.onNodeWithContentDescription("멈추기")
            stopNode.assertIsDisplayed()
            val bounds = stopNode.getUnclippedBoundsInRoot()
            println("LAYOUT_MEASURE room_composer_stop dark=$isDark left=${bounds.left.value} right=${bounds.right.value} top=${bounds.top.value} bottom=${bounds.bottom.value} width=${(bounds.right - bounds.left).value} height=${(bounds.bottom - bounds.top).value}")
            assertTrue(bounds.left.value >= 0f)
            val reply = composeRule.onNodeWithText(target.chipLabelKo).getUnclippedBoundsInRoot()
            assertTrue(reply.left >= 0.dp && reply.right <= bounds.left)
            assertTrue(bounds.right <= width.dp)
            assertTrue((bounds.right - bounds.left).value >= 36f)
            assertTrue((bounds.bottom - bounds.top).value >= 36f)
            assertTrue("stop button must sit inside bottom composer (top=${bounds.top.value})", bounds.top.value > 500f)
            stopNode.performClick()
            pumpFrames()
        }
        assertEquals(2, stopRoomClicks)
    }

    @Test
    fun botThreadRunningHasSingleStopButtonStrictlyInComposerAt360dp() {
        composeRule.mainClock.autoAdvance = false
        val bot = sampleBot("bot-1", "Alpha", CardState.WORKING)
        val target = BotStopTarget(botId = "bot-1", conversationId = "conv-1", messageId = "m-1")
        val live = BotLiveUiState(
            bot = bot,
            conversationId = "conv-1",
            activeStopTarget = target,
            streamState = AgUiStreamState(
                connectionStatus = AgUiConnectionStatus.LIVE,
                isRunning = true,
                activeRunId = "run-1",
                lastEventTimestamp = 10_000L,
                liveProgressLabel = "분석 중",
            ),
        )
        val composerFlow = MutableStateFlow(BotChatComposerState())
        var darkTheme by mutableStateOf(true)
        var pausedClicks = 0
        val stopTargets = mutableListOf<BotStopTarget>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.width(360.dp).height(760.dp)) {
                    BotThreadScreen(
                        bot = bot,
                        live = live,
                        composerStateFlow = composerFlow,
                        inbox = InboxUiState(),
                        nowMs = 12_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        onToggleBotPaused = { paused -> if (paused) pausedClicks += 1 },
                        onStopConversation = { stopTargets += it },
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            pumpFrames()
            composeRule.onAllNodesWithText("멈추기").assertCountEquals(0)
            composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(1)
            val stopNode = composeRule.onNodeWithContentDescription("멈추기")
            stopNode.assertIsDisplayed()
            val bounds = stopNode.getUnclippedBoundsInRoot()
            println("LAYOUT_MEASURE bot_composer_stop dark=$isDark left=${bounds.left.value} right=${bounds.right.value} top=${bounds.top.value} bottom=${bounds.bottom.value} width=${(bounds.right - bounds.left).value} height=${(bounds.bottom - bounds.top).value}")
            assertTrue(bounds.left.value >= 0f)
            assertTrue(bounds.right.value <= 360.5f)
            assertTrue((bounds.right - bounds.left).value >= 36f)
            assertTrue((bounds.bottom - bounds.top).value >= 36f)
            assertTrue("stop button must sit inside bottom composer (top=${bounds.top.value})", bounds.top.value > 500f)
            stopNode.performClick()
            pumpFrames()
        }
        assertEquals(0, pausedClicks)
        assertEquals(listOf(target, target), stopTargets)
    }

    @Test
    fun botThreadComposerDisablesStopWhenLockedOrMissingConversationAndShowsUnconfirmedError() {
        composeRule.mainClock.autoAdvance = false
        val bot = sampleBot("bot-1", "Alpha", CardState.WORKING)
        val target = BotStopTarget(botId = "bot-1", conversationId = "conv-1", messageId = "m-1")
        var live by mutableStateOf(
            BotLiveUiState(
                bot = bot,
                streamState = AgUiStreamState(
                    connectionStatus = AgUiConnectionStatus.LIVE,
                    isRunning = true,
                    activeRunId = "run-1",
                ),
            ),
        )
        var pausedClicks = 0
        var stopClicks = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(modifier = Modifier.width(360.dp).height(760.dp)) {
                    BotThreadScreen(
                        bot = bot,
                        live = live,
                        composerStateFlow = MutableStateFlow(BotChatComposerState()),
                        inbox = InboxUiState(),
                        nowMs = 12_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        onToggleBotPaused = { paused -> if (paused) pausedClicks += 1 },
                        onStopConversation = { stopClicks += 1 },
                    )
                }
            }
        }

        pumpFrames()
        composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(0)
        composeRule.onNodeWithContentDescription("보내기, 입력 필요").assertIsNotEnabled()

        live = live.copy(
            conversationId = "conv-1",
            activeStopTarget = target,
            conversationStop = BotStopState(
                target = target,
                phase = BotStopPhase.UNCONFIRMED,
                error = "서버가 응답하지 않았습니다",
            ),
        )
        pumpFrames()
        composeRule.onNodeWithText("답변 중지 확인 실패").assertIsDisplayed()
        composeRule.onNodeWithText("서버가 응답하지 않았습니다").assertIsDisplayed()
        composeRule.onAllNodesWithContentDescription("멈추는 중…").assertCountEquals(0)
        composeRule.onNodeWithContentDescription("멈추기").assertIsEnabled().performClick()
        pumpFrames()
        assertEquals(0, pausedClicks)
        assertEquals(1, stopClicks)

        live = live.copy(
            conversationStop = BotStopState(
                target = target,
                phase = BotStopPhase.IN_FLIGHT,
            ),
        )
        pumpFrames()
        composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(0)
        composeRule.onNodeWithContentDescription("멈추는 중…").assertIsDisplayed()
        assertEquals(0, pausedClicks)
        assertEquals(1, stopClicks)
    }

    @Test
    fun projectSessionActiveTurnHasSingleStopButtonStrictlyInComposerAt360dp() {
        composeRule.mainClock.autoAdvance = false
        var state by mutableStateOf(ProjectSessionUiState(
            projectName = "AgentFlow",
            sessionId = "sess-1",
            session = ProjectSessionSummary(
                sessionId = "sess-1",
                projectId = "proj-1",
                title = "세션",
                status = "running",
            ),
            liveProgressLabel = "작업 중",
        ))
        var darkTheme by mutableStateOf(true)
        var interruptClicks = 0
        var sends = 0
        var offline by mutableStateOf(false)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.width(360.dp).height(760.dp)) {
                    ProjectSessionScreen(
                        state = state,
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        isOffline = offline,
                        onSendMessage = { sends += 1 },
                        onInterrupt = { interruptClicks += 1 },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            pumpFrames()
            composeRule.onAllNodesWithText("실행 중단").assertCountEquals(0)
            composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(1)
            val stopNode = composeRule.onNodeWithContentDescription("멈추기")
            stopNode.assertIsDisplayed()
            val bounds = stopNode.getUnclippedBoundsInRoot()
            println("LAYOUT_MEASURE project_composer_stop dark=$isDark left=${bounds.left.value} right=${bounds.right.value} top=${bounds.top.value} bottom=${bounds.bottom.value} width=${(bounds.right - bounds.left).value} height=${(bounds.bottom - bounds.top).value}")
            assertTrue(bounds.left.value >= 0f)
            assertTrue(bounds.right.value <= 360.5f)
            assertTrue((bounds.right - bounds.left).value >= 36f)
            assertTrue((bounds.bottom - bounds.top).value >= 36f)
            assertTrue("stop button must sit inside bottom composer (top=${bounds.top.value})", bounds.top.value > 500f)
            val before = interruptClicks
            stopNode.performClick()
            pumpFrames()
            composeRule.onNodeWithText("이 대화의 작업을 모두 중단할까요?").assertIsDisplayed()
            composeRule.onNodeWithText("대기 중인 요청과 하위 작업", substring = true).assertIsDisplayed()
            composeRule.onNodeWithText("취소").performClick()
            pumpFrames()
            assertEquals(before, interruptClicks)
            assertEquals(0, sends)
            stopNode.performClick()
            pumpFrames()
            composeRule.onNodeWithText("이 대화 작업 중단").performClick()
            pumpFrames()
            assertEquals(before + 1, interruptClicks)
        }
        composeRule.onNodeWithContentDescription("멈추기").performClick()
        pumpFrames()
        state = state.copy(sessionId = "sess-2", session = state.session?.copy(sessionId = "sess-2"))
        pumpFrames()
        composeRule.onNodeWithText("이 대화 작업 중단").assertDoesNotExist()
        composeRule.onNodeWithContentDescription("멈추기").performClick()
        pumpFrames()
        offline = true
        pumpFrames()
        composeRule.onNodeWithText("이 대화 작업 중단").assertDoesNotExist()
        offline = false
        pumpFrames()
        composeRule.onNodeWithText("이 대화 작업 중단").assertDoesNotExist()
        assertEquals(0, sends)
        assertEquals(2, interruptClicks)
    }

    @Test
    fun roomThreadProgressOnlyAndAwaitingStillShowComposerStopAt360dp() {
        composeRule.mainClock.autoAdvance = false
        val botA = sampleBot("bot-a", "Alpha")
        val botB = sampleBot("bot-b", "Beta")
        val staleIdleRoom = RoomSummary(
            roomId = "room-stale",
            name = "실시간 점검실",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            state = "IDLE",
            chainStatus = "idle",
            hopCount = 0,
            maxHops = 5,
            members = listOf("bot-a", "bot-b"),
        )
        val progressState = RoomThreadUiState(
            roomId = "room-stale",
            room = staleIdleRoom,
            activeProgress = RoomProgressState(
                roomId = "room-stale",
                botId = "bot-a",
                displayName = "Alpha",
                phase = "thinking",
                label = "분석 중",
                hop = 1,
                maxHops = 5,
                updatedAtEpochMs = 10_000L,
            ),
        )
        val awaitingState = RoomThreadUiState(
            roomId = "room-stale",
            room = staleIdleRoom,
            awaitingReplySinceMs = System.currentTimeMillis(),
        )
        var currentState by mutableStateOf(progressState)
        var stopRoomClicks = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(760.dp)) {
                    RoomThreadScreen(
                        state = currentState,
                        installedBots = persistentListOf(botA, botB),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        nowMs = System.currentTimeMillis(),
                        onEditInput = {},
                        onInsertMention = {},
                        onSendMessage = {},
                        onRetryDelivery = { error("No pending delivery") },
                        onDiscardDelivery = { error("No pending delivery") },
                        onUpdateRoom = { _, _, _ -> },
                        onStopRoom = { stopRoomClicks += 1 },
                        onRetry = {},
                        onBack = {},
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }

        for ((label, nextState) in listOf("progress_only" to progressState, "awaiting_reply" to awaitingState)) {
            currentState = nextState
            pumpFrames()
            composeRule.onAllNodesWithText("멈추기").assertCountEquals(0)
            composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(1)
            val stopNode = composeRule.onNodeWithContentDescription("멈추기")
            stopNode.assertIsDisplayed()
            val bounds = stopNode.getUnclippedBoundsInRoot()
            println("LAYOUT_MEASURE room_stale_$label left=${bounds.left.value} right=${bounds.right.value} top=${bounds.top.value} bottom=${bounds.bottom.value} width=${(bounds.right - bounds.left).value} height=${(bounds.bottom - bounds.top).value}")
            assertTrue(bounds.left.value >= 0f)
            assertTrue(bounds.right.value <= 360.5f)
            assertEquals(48f, (bounds.right - bounds.left).value, 0.5f)
            assertEquals(48f, (bounds.bottom - bounds.top).value, 0.5f)
            assertTrue(bounds.top.value > 500f)
            stopNode.performClick()
            pumpFrames()
        }
        assertEquals(2, stopRoomClicks)
    }

    @Test
    fun roomStoppingShowsStoppingIndicatorInsteadOfSendOrStopAt360dp() {
        composeRule.mainClock.autoAdvance = false
        val botA = sampleBot("bot-a", "Alpha")
        val botB = sampleBot("bot-b", "Beta")
        val room = RoomSummary(
            roomId = "room-stopping",
            name = "중단 점검실",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            state = "TURN_ACTIVE",
            chainStatus = "running",
            turnOwner = "bot-a",
            hopCount = 1,
            maxHops = 5,
            members = listOf("bot-a", "bot-b"),
        )
        val stoppingState = RoomThreadUiState(
            roomId = "room-stopping",
            room = room,
            isStopping = true,
        )
        var darkTheme by mutableStateOf(true)
        var stopRoomClicks = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.width(360.dp).height(760.dp)) {
                    RoomThreadScreen(
                        state = stoppingState,
                        installedBots = persistentListOf(botA, botB),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        nowMs = 12_000L,
                        onEditInput = {},
                        onInsertMention = {},
                        onSendMessage = {},
                        onRetryDelivery = { error("No pending delivery") },
                        onDiscardDelivery = { error("No pending delivery") },
                        onUpdateRoom = { _, _, _ -> },
                        onStopRoom = { stopRoomClicks += 1 },
                        onRetry = {},
                        onBack = {},
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            pumpFrames()
            composeRule.onAllNodesWithContentDescription("보내기").assertCountEquals(0)
            composeRule.onAllNodesWithContentDescription("멈추기").assertCountEquals(0)
            composeRule.onAllNodesWithContentDescription("멈추는 중…").assertCountEquals(1)
            val stoppingNode = composeRule.onNodeWithContentDescription("멈추는 중…")
            stoppingNode.assertIsDisplayed()
            val bounds = stoppingNode.getUnclippedBoundsInRoot()
            println("LAYOUT_MEASURE room_composer_stopping dark=$isDark left=${bounds.left.value} right=${bounds.right.value} top=${bounds.top.value} bottom=${bounds.bottom.value} width=${(bounds.right - bounds.left).value} height=${(bounds.bottom - bounds.top).value}")
            assertTrue(bounds.left.value >= 0f)
            assertTrue(bounds.right.value <= 360.5f)
            assertEquals(48f, (bounds.right - bounds.left).value, 0.5f)
            assertEquals(48f, (bounds.bottom - bounds.top).value, 0.5f)
            assertTrue(bounds.top.value > 500f)
            stoppingNode.performClick()
            pumpFrames()
        }
        assertEquals(0, stopRoomClicks)
    }
}
