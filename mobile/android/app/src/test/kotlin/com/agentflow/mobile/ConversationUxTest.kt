package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyListItemInfo
import androidx.compose.foundation.lazy.LazyListLayoutInfo
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotBrowserActivityState
import com.agentflow.mobile.core.model.BotBrowserWallAlert
import com.agentflow.mobile.core.model.BotBrowserWallKind
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.ui.components.ChatScreenList
import com.agentflow.mobile.ui.components.DistanceFromEnd
import com.agentflow.mobile.ui.components.ScrollToEndTracker
import com.agentflow.mobile.ui.components.hidesScrollToEnd
import com.agentflow.mobile.ui.screens.BotBrowserActivityCard
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h640dp-xhdpi")
class ConversationUxTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun thePillAppearsPast160AndLeavesWithin48OrOverADecision() {
        val tracker = ScrollToEndTracker(160f, 48f, 160f, 48f)
        tracker.setEnabled(true)
        tracker.viewportMoved(Rect(0f, 0f, 320f, 400f))
        tracker.scrolled(159f)
        assertFalse(tracker.isShown)
        tracker.scrolled(160f)
        assertTrue(tracker.isShown)
        tracker.scrolled(49f)
        assertTrue(tracker.isShown)
        tracker.scrolled(48f)
        assertFalse(tracker.isShown)
        tracker.scrolled(160f)
        tracker.decisionMoved("card", Rect(0f, 300f, 320f, 360f))
        assertFalse(tracker.isShown)
        tracker.decisionMoved("card", Rect(0f, 200f, 320f, 352f))
        assertTrue(tracker.isShown)
    }

    @Test
    fun tappingThePillReturnsToTheLastMessage() {
        compose.setContent {
            AgentFlowTheme {
                ChatScreenList(conversationKey = "s1", hasMessages = true) {
                    items((0 until 40).toList(), key = { it }) {
                        Box(
                            Modifier
                                .fillMaxWidth()
                                .height(80.dp)
                                .hidesScrollToEnd(it in 0..9)
                                .testTag("row-$it"),
                        )
                    }
                }
            }
        }
        compose.onNodeWithTag("row-39").assertIsDisplayed()
        compose.onNodeWithTag("scroll-to-end").assertDoesNotExist()
        val list = compose.onNode(hasScrollToIndexAction())
        list.performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, -2_000f) }
        compose.waitForIdle()
        val pill = compose.onNodeWithTag("scroll-to-end").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("$pill", pill.bottom - pill.top >= 48.dp && pill.right - pill.left >= 48.dp)
        list.performSemanticsAction(SemanticsActions.ScrollToIndex) { it(0) }
        compose.waitForIdle()
        compose.onNodeWithTag("scroll-to-end").assertDoesNotExist()
        list.performSemanticsAction(SemanticsActions.ScrollToIndex) { it(20) }
        compose.waitForIdle()
        compose.onNodeWithTag("scroll-to-end").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("row-39").assertIsDisplayed()
        compose.onNodeWithTag("scroll-to-end").assertDoesNotExist()
    }

    @Test
    fun losingTheConnectionKeepsTheDraftAndFocusButBlocksSending() {
        var state by mutableStateOf(
            ProjectSessionUiState(
                sessionId = "s1",
                session = ProjectSessionSummary(sessionId = "s1", projectId = "p1", title = "대화", status = "idle"),
            ),
        )
        var scope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
        var sent = 0
        var retried = 0
        compose.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
                    scope = scope,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = { state = state.copy(inputText = it) },
                    onSendMessage = { sent += 1 },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = { retried += 1 },
                    onBack = {},
                )
            }
        }
        val input = compose.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("쓰던 글")
        compose.runOnIdle {
            scope = MobileScope.MOBILE_READONLY.wire
            state = state.copy(isConnectionLost = true)
        }
        input.assertIsDisplayed().assertIsFocused().assertTextContains("쓰던 글")
        compose.onAllNodesWithTag("host-connection-line").assertCountEquals(1)
        compose.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()
        compose.onNodeWithTag("composer-offline-draft-hint").assertIsDisplayed()
        compose.onNodeWithText("글은 남겨 두고, 이어지면 보낼 수 있어요").assertIsDisplayed()
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        assertEquals(1, retried)
        compose.runOnIdle { state = state.copy(isReconnecting = true) }
        compose.onAllNodesWithTag("host-connection-line").assertCountEquals(1)
        compose.onNodeWithText("컴퓨터에 다시 연결하는 중").assertIsDisplayed()
        compose.runOnIdle {
            scope = MobileScope.MOBILE_STANDARD.wire
            state = state.copy(isReconnecting = false, isConnectionLost = false)
        }
        input.assertIsFocused().assertTextContains("쓰던 글")
        assertEquals(0, sent)
        compose.runOnIdle { scope = MobileScope.MOBILE_READONLY.wire }
        input.assertDoesNotExist()
    }

    @Test
    fun botThreadDisconnectAndReconnectKeepDraftOpenAndBlockSendAndIme() {
        val bot = BotSummary(
            botId = "bot-1",
            slug = "bot-1",
            displayName = "알파",
            role = "assistant",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = BotIdentity.of("bot-1").hue,
            policyEpoch = 1,
            stateRaw = "active",
        )
        var status by mutableStateOf(AgUiConnectionStatus.FAILED)
        var attached by mutableStateOf(true)
        val composerFlow = MutableStateFlow(BotChatComposerState())
        var sent = 0
        var reconnected = 0
        compose.setContent {
            AgentFlowTheme {
                BotThreadScreen(
                    bot = bot,
                    live = BotLiveUiState(
                        bot = bot,
                        conversationId = "conv-1",
                        streamState = AgUiStreamState(connectionStatus = status),
                        isLiveAttached = attached,
                    ),
                    composerStateFlow = composerFlow,
                    inbox = InboxUiState(),
                    nowMs = 1_000L,
                    dispatchInbox = {},
                    formStates = persistentMapOf(),
                    onSubmitForm = { _, _ -> },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onOpenApproval = {},
                    onBack = {},
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    onEditChatInput = { composerFlow.value = composerFlow.value.copy(input = it) },
                    onSendChatMessage = { sent += 1 },
                    onReconnect = { reconnected += 1 },
                )
            }
        }
        val input = compose.onNodeWithTag("composer-input")
        input.assertIsDisplayed()
        input.performClick()
        input.performTextInput("오프라인 초안")
        compose.waitForIdle()
        input.assertTextContains("오프라인 초안")
        compose.onNodeWithTag("conversation-disconnected-note").assertIsDisplayed()
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        input.performImeAction()
        compose.waitForIdle()
        assertEquals(0, sent)
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        assertEquals(1, reconnected)

        compose.runOnIdle {
            status = AgUiConnectionStatus.IDLE
            attached = true
        }
        compose.waitForIdle()
        input.assertTextContains("오프라인 초안")
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        input.performImeAction()
        compose.waitForIdle()
        assertEquals(0, sent)

        compose.runOnIdle { status = AgUiConnectionStatus.CONNECTING }
        compose.waitForIdle()
        input.assertTextContains("오프라인 초안")
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        input.performImeAction()
        compose.waitForIdle()
        assertEquals(0, sent)

        compose.runOnIdle { status = AgUiConnectionStatus.RECONNECTING }
        compose.waitForIdle()
        input.assertTextContains("오프라인 초안")
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        input.performImeAction()
        compose.waitForIdle()
        assertEquals(0, sent)

        compose.runOnIdle { status = AgUiConnectionStatus.LIVE }
        compose.waitForIdle()
        compose.onNodeWithContentDescription("보내기").assertIsEnabled().performClick()
        assertEquals(1, sent)
    }

    @Test
    fun botThreadManualReconnectViaViewModelBlocksSendAcrossEntireTransition() {
        val bot = BotSummary(
            botId = "bot-reconnect",
            slug = "bot-reconnect",
            displayName = "재연결 봇",
            role = "assistant",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = BotIdentity.of("bot-reconnect").hue,
            policyEpoch = 1,
            stateRaw = "active",
        )
        val streams = mutableListOf<MutableSharedFlow<AgUiStreamSignal>>()
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> {
                val flow = MutableSharedFlow<AgUiStreamSignal>(replay = 4)
                streams += flow
                return flow
            }
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> =
                Result.success(BotChatThread(conversationId = "conv-reconnect"))

            override suspend fun sendMessage(
                botId: String,
                prompt: String,
                conversationId: String?,
                selection: ChatModelOption?,
            ): Result<BotChatSendResult> = Result.success(BotChatSendResult(conversationId = "conv-reconnect"))
        }
        val genUiRepo = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> =
                Result.failure(UnsupportedOperationException())
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
            botChat = chatRepo,
            botBrowser = UnusedBotBrowserRepository,
            botOperations = UnusedBotOperationsRepository,
            deskRealtime = UnusedDeskRealtimeRepository,
        )
        var sent = 0
        vm.attach(bot)
        compose.setContent {
            val live by vm.state.collectAsState()
            AgentFlowTheme {
                BotThreadScreen(
                    bot = bot,
                    live = live,
                    composerStateFlow = vm.composerState,
                    inbox = InboxUiState(),
                    nowMs = 1_000L,
                    dispatchInbox = {},
                    formStates = persistentMapOf(),
                    onSubmitForm = { _, _ -> },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onOpenApproval = {},
                    onBack = {},
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    onEditChatInput = vm::editChatInput,
                    onSendChatMessage = { sent += 1 },
                    onReconnect = vm::reconnectIfDisconnected,
                )
            }
        }
        compose.waitForIdle()
        streams.first().tryEmit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
        compose.waitForIdle()

        val input = compose.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("수동 재연결 초안")
        compose.waitForIdle()
        compose.onNodeWithTag("conversation-disconnected-note").assertIsDisplayed()
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        input.performImeAction()
        compose.waitForIdle()
        assertEquals(0, sent)

        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        compose.waitForIdle()
        assertEquals(2, streams.size)
        assertEquals(AgUiConnectionStatus.RECONNECTING, vm.state.value.streamState.connectionStatus)
        input.assertTextContains("수동 재연결 초안")
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        input.performImeAction()
        compose.waitForIdle()
        assertEquals(0, sent)

        streams.last().tryEmit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.CONNECTING))
        compose.waitForIdle()
        assertEquals(AgUiConnectionStatus.CONNECTING, vm.state.value.streamState.connectionStatus)
        input.assertTextContains("수동 재연결 초안")
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        input.performImeAction()
        compose.waitForIdle()
        assertEquals(0, sent)

        streams.last().tryEmit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        compose.waitForIdle()
        assertEquals(AgUiConnectionStatus.LIVE, vm.state.value.streamState.connectionStatus)
        input.assertTextContains("수동 재연결 초안")
        compose.onNodeWithContentDescription("보내기").assertIsEnabled().performClick()
        assertEquals(1, sent)
    }

    @Test
    fun roomThreadConnectionLostSurvivesTypingAndBlocksSendingUntilReload() {
        val roomId = "room-offline"
        val room = RoomSummary(
            roomId = roomId,
            name = "오프라인 테스트 방",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-a", "bot-b"),
        )
        val delivery = RoomDeliveryContext(roomId = roomId, scope = MobileScope.MOBILE_STANDARD.wire, slot = "slot-1")
        var state by mutableStateOf(
            RoomThreadReducer.loadFailed(
                state = RoomThreadUiState(
                    roomId = roomId,
                    room = room,
                    delivery = delivery,
                ),
                message = "호스트에 연결할 수 없습니다. 데스크톱 상태를 확인한 뒤 다시 시도해 주세요.",
                roomId = roomId,
                isConnectionLost = true,
            ),
        )
        var sent = 0
        compose.setContent {
            AgentFlowTheme {
                RoomThreadScreen(
                    state = state,
                    installedBots = persistentListOf(),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = 1_000L,
                    onEditInput = { state = RoomThreadReducer.editInput(state, it) },
                    onInsertMention = {},
                    onSendMessage = { sent += 1 },
                    onRetryDelivery = {},
                    onDiscardDelivery = {},
                    onUpdateRoom = { _, _, _ -> },
                    onStopRoom = {},
                    onRetry = { state = state.copy(isLoading = true) },
                    onBack = {},
                )
            }
        }
        val input = compose.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("끊긴 동안 초안")
        compose.waitForIdle()
        assertTrue(state.isConnectionLost)
        assertEquals(null, state.errorMessage)
        input.assertTextContains("끊긴 동안 초안")
        compose.onNodeWithTag("conversation-disconnected-note").assertIsDisplayed()
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        input.performImeAction()
        compose.waitForIdle()
        assertEquals(0, sent)

        compose.runOnIdle { state = state.copy(isConnectionLost = false, isLoading = true) }
        compose.waitForIdle()
        compose.onNodeWithContentDescription("보내기").assertIsNotEnabled()
        input.performImeAction()
        compose.waitForIdle()
        assertEquals(0, sent)

        compose.runOnIdle { state = RoomThreadReducer.loaded(state, room) }
        compose.waitForIdle()
        assertFalse(state.isConnectionLost)
        compose.onNodeWithContentDescription("보내기").assertIsEnabled().performClick()
        assertEquals(1, sent)
    }

    @Test
    fun cachedEmptyRoomShowsSkeletonWhileLoadingThenEmptyNotice() {
        val roomId = "room-cached-empty"
        val cachedRoom = RoomSummary(
            roomId = roomId,
            name = "캐시 방",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 0,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-a", "bot-b"),
            messages = emptyList(),
        )
        var state by mutableStateOf(RoomThreadReducer.opening(roomId, cached = cachedRoom))
        compose.setContent {
            AgentFlowTheme {
                RoomThreadScreen(
                    state = state,
                    installedBots = persistentListOf(),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = 1_000L,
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
        compose.onNodeWithTag("conversation-loading").assertIsDisplayed()
        compose.onNodeWithText("그룹 대화를 시작해 보세요").assertDoesNotExist()

        compose.runOnIdle { state = RoomThreadReducer.loaded(state, cachedRoom) }
        compose.waitForIdle()
        compose.onNodeWithTag("conversation-loading").assertDoesNotExist()
        compose.onNodeWithText("그룹 대화를 시작해 보세요").assertIsDisplayed()
    }

    @Test
    fun loadedHostBriefingShowsLoadingStateWhileMessagesAreLoading() {
        val host = HostProfile(
            id = "h-loaded",
            displayName = "Desk",
            baseUrl = "http://127.0.0.1:4141",
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = 1L,
        )
        val snapshot = DeskSnapshot(
            serverVersion = "1.0.0",
            generatedAt = "2026-01-01T00:00:00Z",
            estop = EstopState(active = false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = "sess-pm",
        )
        var state by mutableStateOf(BriefingUiState(sessionId = "sess-pm", isLoading = true))
        compose.setContent {
            AgentFlowTheme {
                BriefingScreen(
                    home = HomeUiState(activeHost = host, snapshot = snapshot),
                    state = state,
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = false,
                    nowMs = 1_765_000_000_000L,
                    onEdit = {},
                    onSend = {},
                    onRetry = {},
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenPairing = {},
                    onOpenApprovals = {},
                    activeScope = MobileScope.MOBILE_STANDARD.wire,
                )
            }
        }
        compose.onNodeWithTag("home-loading-state").assertIsDisplayed()
        compose.onNodeWithTag("conversation-loading").assertIsDisplayed()

        compose.runOnIdle { state = state.copy(isLoading = false) }
        compose.waitForIdle()
        compose.onNodeWithTag("home-loading-state").assertDoesNotExist()
    }

    @Test
    fun browserWallCardHidesScrollToEndUntilPostponed() {
        val wall = BotBrowserWallAlert(
            botId = "bot-1",
            runId = "run-1",
            wallKind = BotBrowserWallKind.CAPTCHA,
            url = "https://example.com/check",
            origin = "https://example.com",
            siteEtld1 = "example.com",
            signal = "captcha",
            message = "보안 확인",
        )
        val activity = BotBrowserActivityState(
            botId = "bot-1",
            runId = "run-1",
            activeWall = wall,
        )
        val screenshots = MutableStateFlow(persistentMapOf<String, EvidenceViewModel.ImageState>())
        compose.setContent {
            AgentFlowTheme {
                ChatScreenList(conversationKey = "bot-wall", hasMessages = true) {
                    item(key = "wall-top-spacer") {
                        Box(Modifier.fillMaxWidth().height(240.dp))
                    }
                    item(key = "browser-activity") {
                        BotBrowserActivityCard(
                            botId = "bot-1",
                            activity = activity,
                            dismissedWallKeys = persistentSetOf(),
                            screenshotsFlow = screenshots,
                            scope = MobileScope.MOBILE_STANDARD.wire,
                            estopActive = false,
                            hostMode = HostMode.NORMAL,
                            isResolvingWall = false,
                            onLoadScreenshot = { _, _ -> },
                            onResolveWall = { _, _, _ -> },
                        )
                    }
                    items((0 until 30).toList(), key = { "row-$it" }) {
                        Box(Modifier.fillMaxWidth().height(80.dp).testTag("wall-row-$it"))
                    }
                }
            }
        }
        val list = compose.onNode(hasScrollToIndexAction())
        list.performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, -2_000f) }
        compose.waitForIdle()
        compose.onNodeWithTag("scroll-to-end").assertIsDisplayed()

        list.performSemanticsAction(SemanticsActions.ScrollToIndex) { it(0) }
        compose.waitForIdle()
        compose.onNodeWithTag("scroll-to-end").assertDoesNotExist()

        compose.onNodeWithText(BotBrowserWallAlert.LATER_LABEL_KO).performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("scroll-to-end").assertIsDisplayed()
    }

    @Test
    fun distanceFromEndEstimatesUnmeasuredItemsByAverageHeight() {
        val tracker = ScrollToEndTracker(160f, 48f, 160f, 48f)
        tracker.setEnabled(true)
        tracker.viewportMoved(Rect(0f, 0f, 320f, 400f))
        val distance = DistanceFromEnd()

        val oneShortUnmeasured = fakeLayoutInfo(
            visible = listOf(
                fakeItem(0, "k0", offset = 280, size = 60),
                fakeItem(1, "k1", offset = 340, size = 60),
            ),
            totalItemsCount = 3,
            viewportEndOffset = 400,
            mainAxisItemSpacing = 8,
        )
        val estimatedOne = distance.measure(oneShortUnmeasured)
        assertEquals(68f, estimatedOne, 0.01f)
        tracker.scrolled(estimatedOne)
        assertFalse(tracker.isShown)

        val threeUnmeasured = fakeLayoutInfo(
            visible = listOf(
                fakeItem(0, "k0", offset = 280, size = 60),
                fakeItem(1, "k1", offset = 340, size = 60),
            ),
            totalItemsCount = 5,
            viewportEndOffset = 400,
            mainAxisItemSpacing = 8,
        )
        val estimatedThree = distance.measure(threeUnmeasured)
        assertEquals(204f, estimatedThree, 0.01f)
        tracker.scrolled(estimatedThree)
        assertTrue(tracker.isShown)

        distance.measure(
            fakeLayoutInfo(
                visible = listOf(fakeItem(2, "k2", offset = 280, size = 120)),
                totalItemsCount = 4,
                viewportEndOffset = 400,
                mainAxisItemSpacing = 8,
            ),
        )
        val mixedMeasuredAndUnmeasured = fakeLayoutInfo(
            visible = listOf(
                fakeItem(0, "k0", offset = 280, size = 60),
                fakeItem(1, "k1", offset = 340, size = 60),
            ),
            totalItemsCount = 4,
            viewportEndOffset = 400,
            mainAxisItemSpacing = 8,
        )
        assertEquals(196f, distance.measure(mixedMeasuredAndUnmeasured), 0.01f)
    }

    private fun fakeItem(index: Int, key: Any, offset: Int, size: Int): LazyListItemInfo =
        object : LazyListItemInfo {
            override val index: Int = index
            override val key: Any = key
            override val offset: Int = offset
            override val size: Int = size
        }

    private fun fakeLayoutInfo(
        visible: List<LazyListItemInfo>,
        totalItemsCount: Int,
        viewportEndOffset: Int,
        mainAxisItemSpacing: Int = 0,
        afterContentPadding: Int = 0,
    ): LazyListLayoutInfo = object : LazyListLayoutInfo {
        override val visibleItemsInfo: List<LazyListItemInfo> = visible
        override val viewportStartOffset: Int = 0
        override val viewportEndOffset: Int = viewportEndOffset
        override val totalItemsCount: Int = totalItemsCount
        override val mainAxisItemSpacing: Int = mainAxisItemSpacing
        override val afterContentPadding: Int = afterContentPadding
    }
}
