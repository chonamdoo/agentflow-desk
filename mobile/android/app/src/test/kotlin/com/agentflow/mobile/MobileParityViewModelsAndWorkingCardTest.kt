package com.agentflow.mobile

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiEventParser
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.components.WORKING_LATE_THRESHOLD_MS
import com.agentflow.mobile.core.designsystem.components.WorkingStatus
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotExecutionMode
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.RoomMemberDetail
import com.agentflow.mobile.core.model.RoomMessage
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.mvi.HomeReducer
import com.agentflow.mobile.domain.mvi.HomeUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.RoomMemberEdit
import com.agentflow.mobile.domain.mvi.editSource
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.RoomSubmission
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.ui.screens.CANONICAL_ROOM_MODE_OPTIONS
import com.agentflow.mobile.ui.screens.buildBotWorkingCardModel
import com.agentflow.mobile.ui.screens.buildRoomAwaitingWorkingCard
import com.agentflow.mobile.ui.screens.buildRoomProgressWorkingCard
import com.agentflow.mobile.viewmodel.BotCatalogViewModel
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.serialization.json.Json
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class MobileParityViewModelsAndWorkingCardTest {
    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun sampleBot(
        id: String = "bot-deep",
        name: String = "딥 드릴",
        executionMode: BotExecutionMode = BotExecutionMode.REWRITE_AND_EXECUTE,
    ) = BotSummary(
        botId = id,
        slug = id,
        displayName = name,
        role = "worker",
        cardState = CardState.WORKING,
        characterState = BotCharacterState.WORKING,
        hueSlot = AgentHueSlot.SLOT_2,
        policyEpoch = 1,
        activeRunId = "turn-1",
        executionMode = executionMode,
    )

    @Test
    fun workingCardStaysAliveWithLiveHeartbeatLabelAndAvoidsFalseStallBanner() {
        val bot = sampleBot()
        val startedAt = 10_000L
        var stream = AgUiStateReducer.reduce(
            AgUiStreamState(),
            AgUiEvent.RunStarted(threadId = "t1", runId = "turn-1", timestamp = startedAt),
        )
        stream = AgUiStateReducer.reduce(
            stream,
            AgUiEvent.BotChatProgress(
                botId = bot.botId,
                conversationId = "conv-1",
                messageId = "msg-1",
                phase = "tool",
                label = "2단계 심화 계획을 검증하는 중 (115초)",
                heartbeat = true,
                hasOutput = false,
                timestamp = 125_000L,
            ),
        )

        val nowMs = 130_000L
        val card = buildBotWorkingCardModel(
            bot = bot,
            stream = stream,
            nowMs = nowMs,
            runStartedAtMs = startedAt,
        )!!
        assertEquals(WorkingStatus.RUNNING, card.status)
        assertNull(card.note)
        assertTrue(card.showsLiveHeartbeat)
        assertEquals("2단계 심화 계획을 검증하는 중 (115초)", card.resolvedHeartbeatLabel)
        assertEquals(120_000L, card.elapsedMs)

        val stalledCard = buildBotWorkingCardModel(
            bot = bot,
            stream = stream,
            nowMs = 125_000L + WORKING_LATE_THRESHOLD_MS + 3_000L,
            runStartedAtMs = startedAt,
        )!!
        assertEquals(WorkingStatus.LATE, stalledCard.status)
        assertNotNull(stalledCard.note)
    }

    @Test
    fun terminalBotReplyReplacesPendingAndSurvivesDelayedPostAndBotSwitch() = runTest(mainDispatcher) {
        val bot = sampleBot()
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 8)
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 8)
        val refreshing = CompletableDeferred<Unit>()
        val post = CompletableDeferred<BotChatSendResult>()
        val lateHistory = CompletableDeferred<Unit>()
        val initial = BotChatMessage("a", "conv", 2, BotChatRole.ASSISTANT, "대기 중", phase = BotMessagePhase.PENDING, isFinal = false)
        val final = initial.copy(content = "답변을 마쳤습니다", phase = BotMessagePhase.DONE, isFinal = true)
        val failed = initial.copy(messageId = "failure", seq = 3, content = "요청을 실행하지 못했습니다", phase = BotMessagePhase.FAILED, isFinal = true)
        val user = BotChatMessage("u", "conv", 1, BotChatRole.USER, "질문", phase = BotMessagePhase.DONE, isFinal = true)
        val loads = mutableListOf<Pair<String, String?>>()
        val repo = object : BotChatRepository by FakeBotChatRepo {
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(post.await())
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> {
                loads += botId to conversationId
                val rows = when {
                    botId != bot.botId -> emptyList()
                    conversationId == null -> listOf(initial)
                    loads.count { it == botId to conversationId } == 1 -> {
                        refreshing.await()
                        listOf(user, final)
                    }
                    loads.count { it == botId to conversationId } == 2 -> listOf(user, final, failed)
                    else -> {
                        kotlinx.coroutines.withContext(kotlinx.coroutines.NonCancellable) { lateHistory.await() }
                        listOf(final.copy(messageId = "late"))
                    }
                }
                return Result.success(BotChatThread(conversationId ?: "conv", rows))
            }
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(object : BotStreamRepository {
                override fun observeBotStream(botId: String, runId: String?) = signals
            }),
            genUi = FakeGenUiRepo, botChat = repo, botBrowser = FakeBotBrowserRepo, botOperations = FakeBotOpsRepo(),
            deskRealtime = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = events
            },
        )
        vm.attach(bot)
        runCurrent()
        vm.editChatInput(user.content)
        vm.sendChatMessage(bot.botId)
        runCurrent()
        assertEquals(listOf(initial), vm.state.value.chatMessages)
        val event = DeskRealtimeEvent.BotChatMessageTerminal(bot.botId, "conv", "a", BotMessagePhase.DONE, 500L, isFinal = true)
        suspend fun sse(phase: String, messageId: String, botId: String = bot.botId) {
            val frame = """{"type":"CUSTOM","name":"bot.chat.message","seq":9,"value":{"phase":"$phase","botId":"$botId","conversationId":"conv","messageId":"$messageId"}}"""
            signals.emit(AgUiStreamSignal.EventReceived(AgUiEventParser.parse(frame)))
        }
        sse("thinking", "a")
        sse("done", "a", "other")
        runCurrent()
        assertEquals(listOf(bot.botId to null), loads)
        sse("done", "a")
        runCurrent()
        assertEquals(listOf(bot.botId to null, bot.botId to "conv"), loads)
        events.emit(event)
        sse("done", "a")
        runCurrent()
        refreshing.complete(Unit)
        runCurrent()
        assertEquals(listOf(user, final), vm.state.value.chatMessages)
        events.emit(event)
        runCurrent()
        assertEquals(2, loads.size)
        post.complete(BotChatSendResult("conv", user, initial))
        runCurrent()
        assertEquals(listOf(user, final), vm.state.value.chatMessages)
        sse("failed", "failure")
        runCurrent()
        assertEquals(listOf(user, final, failed), vm.state.value.chatMessages)
        signals.emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        runCurrent()
        assertTrue("failure" in vm.state.value.streamState.terminalMessageIds)
        sse("done", "late")
        runCurrent()
        vm.attach(bot.copy(botId = "other"))
        runCurrent()
        lateHistory.complete(Unit)
        events.emit(event)
        runCurrent()
        assertTrue(vm.state.value.chatMessages.isEmpty())
        assertEquals(listOf(bot.botId to null, bot.botId to "conv", bot.botId to "conv", bot.botId to "conv", "other" to null), loads)
    }

    @Test
    fun botLiveViewModelDedupsTerminalRepliesByMessageIdAndContentRevision() = runTest(mainDispatcher) {
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 16)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val bot = sampleBot()
        var activeContent = "초기 응답 v1"
        var activeRevision = 1L
        var loadCalls = 0
        val repo = object : BotChatRepository by FakeBotChatRepo {
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> {
                loadCalls++
                return Result.success(
                    BotChatThread(
                        conversationId = "conv",
                        messages = listOf(
                            BotChatMessage(
                                messageId = "m-rev",
                                conversationId = "conv",
                                seq = 1,
                                role = BotChatRole.ASSISTANT,
                                content = activeContent,
                                contentRevision = activeRevision,
                            ),
                        ),
                    ),
                )
            }
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(object : BotStreamRepository {
                override fun observeBotStream(botId: String, runId: String?) = signals
            }),
            genUi = FakeGenUiRepo,
            botChat = repo,
            botBrowser = FakeBotBrowserRepo,
            botOperations = FakeBotOpsRepo(),
            deskRealtime = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = events
            },
        )
        vm.attach(bot)
        runCurrent()
        assertEquals(1, loadCalls)

        events.emit(DeskRealtimeEvent.BotChatMessageTerminal(bot.botId, "conv", "m-rev", BotMessagePhase.DONE, 100L, contentRevision = 1L, isFinal = true))
        runCurrent()
        assertEquals(2, loadCalls)
        assertEquals("초기 응답 v1", vm.state.value.chatMessages.single().content)

        events.emit(DeskRealtimeEvent.BotChatMessageTerminal(bot.botId, "conv", "m-rev", BotMessagePhase.DONE, 101L, contentRevision = 1L, isFinal = true))
        runCurrent()
        assertEquals(2, loadCalls)

        activeContent = "수정된 응답 v2"
        activeRevision = 2L
        events.emit(DeskRealtimeEvent.BotChatMessageTerminal(bot.botId, "conv", "m-rev", BotMessagePhase.DONE, 102L, contentRevision = 2L, isFinal = true))
        runCurrent()
        assertEquals(3, loadCalls)
        assertEquals("수정된 응답 v2", vm.state.value.chatMessages.single().content)
        assertEquals(2L, vm.state.value.chatMessages.single().contentRevision)
    }

    @Test
    fun botLiveViewModelDiscardsLateLoadHistoryResponseAfterNewerConversationOrLoad() = runTest(mainDispatcher) {
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 16)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val bot = sampleBot()
        val staleInitialLoad = CompletableDeferred<BotChatThread>()
        val convAMsg = BotChatMessage(
            messageId = "m-conv-a",
            conversationId = "conv-a",
            seq = 1,
            role = BotChatRole.ASSISTANT,
            content = "지연 도착한 이전 대화 A 응답",
            createdAtEpochMs = 1_000L,
            contentRevision = 2L,
        )
        val convBUser = BotChatMessage(
            messageId = "m-conv-b-user",
            conversationId = "conv-b",
            seq = 1,
            role = BotChatRole.USER,
            content = "새 대화 B 질문",
            createdAtEpochMs = 5_000L,
            contentRevision = 1L,
        )
        val convBReply = BotChatMessage(
            messageId = "m-conv-b-reply",
            conversationId = "conv-b",
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "새 대화 B 응답",
            createdAtEpochMs = 6_000L,
            contentRevision = 1L,
        )
        var loadCallIndex = 0
        val repo = object : BotChatRepository by FakeBotChatRepo {
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> {
                loadCallIndex++
                return if (loadCallIndex == 1) {
                    Result.success(staleInitialLoad.await())
                } else {
                    Result.success(BotChatThread("conv-b", listOf(convBUser, convBReply)))
                }
            }

            override suspend fun sendMessage(
                botId: String,
                prompt: String,
                conversationId: String?,
                selection: ChatModelOption?,
                attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
                deepDrill: Boolean?,
            ): Result<BotChatSendResult> = Result.success(
                BotChatSendResult(
                    conversationId = "conv-b",
                    userMessage = convBUser,
                    assistantMessage = null,
                ),
            )
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(object : BotStreamRepository {
                override fun observeBotStream(botId: String, runId: String?) = signals
            }),
            genUi = FakeGenUiRepo,
            botChat = repo,
            botBrowser = FakeBotBrowserRepo,
            botOperations = FakeBotOpsRepo(),
            deskRealtime = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = events
            },
        )
        vm.attach(bot)
        runCurrent()
        assertEquals(1, loadCallIndex)

        vm.editChatInput(convBUser.content)
        vm.sendChatMessage(bot.botId)
        runCurrent()
        assertEquals("conv-b", vm.state.value.conversationId)
        assertEquals(listOf("m-conv-b-user"), vm.state.value.chatMessages.map { it.messageId })

        events.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = bot.botId,
                conversationId = "conv-b",
                messageId = "m-conv-b-reply",
                phase = BotMessagePhase.DONE,
                timestampEpochMs = 6_000L,
                contentRevision = 1L,
                isFinal = true,
            ),
        )
        runCurrent()
        assertEquals(2, loadCallIndex)
        assertEquals("conv-b", vm.state.value.conversationId)
        assertEquals(listOf("m-conv-b-user", "m-conv-b-reply"), vm.state.value.chatMessages.map { it.messageId })

        staleInitialLoad.complete(BotChatThread(null, listOf(convAMsg)))
        runCurrent()
        assertEquals("conv-b", vm.state.value.conversationId)
        assertEquals(listOf("m-conv-b-user", "m-conv-b-reply"), vm.state.value.chatMessages.map { it.messageId })
    }

    @Test
    fun botLiveViewModelAppliesWsHeartbeatsAndRejectsLateHeartbeatsAfterCompletion() = runTest(mainDispatcher) {
        val streamSignals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 16)
        val realtimeFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val bot = sampleBot()
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = streamSignals
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = FakeGenUiRepo,
            botChat = FakeBotChatRepo,
            botBrowser = FakeBotBrowserRepo,
            botOperations = FakeBotOpsRepo(),
            deskRealtime = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
            },
        )
        vm.attach(bot)
        runCurrent()

        streamSignals.emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        streamSignals.emit(AgUiStreamSignal.EventReceived(AgUiEvent.RunStarted("t1", "run-agui-1", timestamp = 1_000L)))
        runCurrent()

        realtimeFlow.emit(
            DeskRealtimeEvent.AgentTurnProgress(
                sessionId = "sess-1",
                turnId = "server-turn-99",
                label = "서버 턴 실행 중 (30초)",
                phase = "tool",
                heartbeat = true,
                hasOutput = false,
                timestampEpochMs = 31_000L,
            ),
        )
        runCurrent()
        assertEquals(31_000L, vm.state.value.streamState.lastEventTimestamp)
        assertEquals("서버 턴 실행 중 (30초)", vm.state.value.streamState.liveProgressLabel)

        realtimeFlow.emit(
            DeskRealtimeEvent.BotChatProgress(
                botId = bot.botId,
                conversationId = "c1",
                messageId = "msg-live",
                phase = "thinking",
                label = "문서 근거를 교차 검증하는 중",
                heartbeat = true,
                hasOutput = false,
                timestampEpochMs = 45_000L,
            ),
        )
        runCurrent()
        assertEquals(45_000L, vm.state.value.streamState.lastEventTimestamp)
        assertEquals("문서 근거를 교차 검증하는 중", vm.state.value.streamState.liveProgressLabel)

        realtimeFlow.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = bot.botId,
                conversationId = "c1",
                messageId = "msg-live",
                phase = BotMessagePhase.DONE,
                timestampEpochMs = 50_000L,
                isFinal = true,
            ),
        )
        runCurrent()

        realtimeFlow.emit(
            DeskRealtimeEvent.BotChatProgress(
                botId = bot.botId,
                conversationId = "c1",
                messageId = "msg-live",
                phase = "writing",
                label = "완료 후 늦게 도착한 하트비트",
                heartbeat = true,
                hasOutput = true,
                timestampEpochMs = 80_000L,
            ),
        )
        runCurrent()
        assertEquals(45_000L, vm.state.value.streamState.lastEventTimestamp)
        assertEquals("문서 근거를 교차 검증하는 중", vm.state.value.streamState.liveProgressLabel)

        streamSignals.emit(
            AgUiStreamSignal.EventReceived(
                AgUiEvent.RunFinished(
                    threadId = "t1",
                    runId = "run-agui-1",
                    outcome = com.agentflow.mobile.core.agui.AgUiRunOutcome.SUCCESS,
                    timestamp = 90_000L,
                ),
            ),
        )
        runCurrent()
        assertFalse(vm.state.value.streamState.isRunning)
        assertNull(vm.state.value.streamState.liveProgressLabel)

        realtimeFlow.emit(
            DeskRealtimeEvent.AgentTurnProgress(
                sessionId = "sess-1",
                turnId = "server-turn-distinct-late",
                label = "종료 후 다른 turnId 하트비트",
                phase = "writing",
                heartbeat = true,
                hasOutput = true,
                timestampEpochMs = 120_000L,
            ),
        )
        runCurrent()
        assertEquals(90_000L, vm.state.value.streamState.lastEventTimestamp)
        assertNull(vm.state.value.streamState.liveProgressLabel)
    }

    @Test
    fun roomThreadViewModelSupportsCreateSendFollowUpMentionUpdateStopAndLateProgressGuard() = runTest(mainDispatcher) {
        val realtimeFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        var lastCreatedMembers: List<String> = emptyList()
        var lastUpdatedMembers: List<String>? = null
        var lastSentContent: String? = null
        var stopRequested = false

        val initialRoom = RoomSummary(
            roomId = "room-1",
            name = "릴리스 회의",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 2,
            maxHops = 4,
            chainStatus = "completed",
            state = "COMPLETED",
            activeChainId = "chain-1",
            members = listOf("bot-a", "bot-b"),
            memberDetails = listOf(
                RoomMemberDetail("bot-a", 0, "설계 봇", provider = "claude", model = "claude-sonnet-4"),
                RoomMemberDetail("bot-b", 1, "검증 봇", provider = "codex", model = "gpt-5.1"),
            ),
            messages = listOf(
                RoomMessage(
                    messageId = "m1",
                    roomId = "room-1",
                    senderRole = "assistant",
                    senderBotId = "bot-a",
                    content = "1차 초안 완료",
                    turnSeq = 1,
                    provider = "claude",
                    model = "claude-sonnet-4",
                ),
            ),
        )

        var fetchedRoom = initialRoom
        var nextRead: CompletableDeferred<RoomSummary>? = null
        var updates = 0
        val repo = object : TestRoomRepository {
            override suspend fun listRooms() = Result.success(listOf(initialRoom))
            override suspend fun getRoom(roomId: String): Result<RoomSummary> {
                val gate = nextRead
                nextRead = null
                return Result.success((gate?.await() ?: fetchedRoom).copy(roomId = roomId))
            }
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ): Result<RoomSummary> {
                lastCreatedMembers = botIds
                return Result.success(
                    initialRoom.copy(
                        roomId = "room-created",
                        name = name,
                        mode = mode,
                        state = "IDLE",
                        chainStatus = "idle",
                        members = botIds,
                        memberCount = botIds.size,
                    ),
                )
            }

            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ): Result<RoomSummary> {
                updates++
                lastUpdatedMembers = botIds
                return Result.success(
                    initialRoom.copy(
                        roomId = roomId,
                        turnSeq = turnSeq + 1,
                        name = name ?: initialRoom.name,
                        members = botIds ?: initialRoom.members,
                        memberCount = botIds?.size ?: initialRoom.memberCount,
                    ),
                )
            }

            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> {
                val roomId = context.roomId
                val content = submission.content
                lastSentContent = content
                val msg = RoomMessage(
                    messageId = "m-user-followup",
                    roomId = roomId,
                    senderRole = "user",
                    senderBotId = null,
                    content = content,
                    turnSeq = 3,
                    createdAtEpochMs = 100_000L,
                )
                return Result.success(
                    RoomSendResult(
                        room = initialRoom.copy(
                            roomId = roomId,
                            state = "TURN_ACTIVE",
                            chainStatus = "running",
                            activeChainId = "chain-2",
                            turnSeq = 3,
                        ),
                        message = msg,
                    ),
                )
            }

            override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> {
                stopRequested = true
                return Result.success(
                    initialRoom.copy(
                        roomId = roomId,
                        state = "HALTED",
                        chainStatus = "halted",
                        haltReason = reason ?: "owner_stopped",
                        activeChainId = "chain-2",
                    ),
                )
            }

            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
        }

        val vm = RoomThreadViewModel(repo)
        vm.createRoom(name = "1인 방", botIds = listOf("bot-a"))
        runCurrent()
        assertTrue(lastCreatedMembers.isEmpty())

        val createdIds = mutableListOf<String>()
        val collectCreated = launch { createdIds += vm.roomCreated.first() }
        vm.createRoom(name = "다중 봇 방", botIds = listOf("bot-a", "bot-b"), mode = "pipeline")
        runCurrent()
        collectCreated.cancel()
        assertEquals(listOf("bot-a", "bot-b"), lastCreatedMembers)
        assertEquals(listOf("room-created"), createdIds)

        vm.openRoom("room-1")
        runCurrent()
        assertTrue(vm.state.value.room!!.isCompleted)

        vm.editInput("이어서 @")
        assertEquals("", RoomThreadReducer.extractAtMentionQuery(vm.state.value.composerInput))
        vm.insertMention("bot-b")
        assertEquals("이어서 @bot-b ", vm.state.value.composerInput)

        vm.editInput("이어서 @bot-b 테스트 결과 확인해줘")
        vm.sendMessage()
        runCurrent()
        assertEquals("이어서 @bot-b 테스트 결과 확인해줘", lastSentContent)
        assertEquals("", vm.state.value.composerInput)
        assertTrue(vm.state.value.room!!.isRunning)
        assertEquals("chain-2", vm.state.value.room!!.activeChainId)

        realtimeFlow.emit(
            DeskRealtimeEvent.RoomProgressReceived(
                RoomProgressState(
                    roomId = "room-1",
                    chainId = "chain-2",
                    botId = "bot-b",
                    displayName = "검증 봇",
                    provider = "codex",
                    model = "gpt-5.1",
                    hop = 1,
                    maxHops = 4,
                    phase = "tool",
                    label = "검증 봇이 회귀 테스트를 돌리는 중",
                    heartbeat = true,
                    hasOutput = false,
                    updatedAtEpochMs = 150_000L,
                ),
            ),
        )
        runCurrent()
        val activeProgress = vm.state.value.activeProgress
        assertNotNull(activeProgress)
        val roomCard = buildRoomProgressWorkingCard(activeProgress!!, nowMs = 155_000L, startedAtMs = 100_000L)
        assertEquals(WorkingStatus.RUNNING, roomCard.status)
        assertNull(roomCard.note)
        assertEquals("검증 봇이 회귀 테스트를 돌리는 중", roomCard.resolvedHeartbeatLabel)

        realtimeFlow.emit(
            DeskRealtimeEvent.RoomCompleted(
                roomId = "room-1",
                chainId = "chain-2",
                state = "COMPLETED",
                turnSeq = 4,
                hopCount = 1,
                timestampEpochMs = 160_000L,
            ),
        )
        runCurrent()
        assertNull(vm.state.value.activeProgress)
        assertTrue(vm.state.value.room!!.isCompleted)

        realtimeFlow.emit(
            DeskRealtimeEvent.RoomProgressReceived(
                RoomProgressState(
                    roomId = "room-1",
                    chainId = "chain-2",
                    botId = "bot-b",
                    displayName = "검증 봇",
                    label = "완료 후 늦게 온 room.progress",
                    updatedAtEpochMs = 175_000L,
                ),
            ),
        )
        runCurrent()
        assertNull(vm.state.value.activeProgress)

        val beforeEdit = requireNotNull(vm.state.value.room)
        fetchedRoom = beforeEdit
        vm.editMembers(true)
        runCurrent()
        val request = requireNotNull(vm.state.value.memberRead).request
        val edit = RoomMemberEdit(beforeEdit.editSource(), request, name = "멤버 추가 방", botIds = listOf("bot-a", "bot-b", "bot-c"))
        fetchedRoom = beforeEdit.copy(members = beforeEdit.members + "bot-other", memberCount = 3)
        vm.updateRoom(edit)
        runCurrent()
        assertNull(lastUpdatedMembers)
        assertTrue(requireNotNull(vm.state.value.memberRead).changed)
        assertEquals(fetchedRoom.members, vm.state.value.room?.members)
        fetchedRoom = beforeEdit
        vm.editMembers(true)
        runCurrent()
        vm.updateRoom(edit)
        runCurrent()
        assertNull(lastUpdatedMembers)
        val delayed = CompletableDeferred<RoomSummary>()
        nextRead = delayed
        vm.updateRoom(edit.copy(request = requireNotNull(vm.state.value.memberRead).request))
        runCurrent()
        assertTrue(vm.state.value.isUpdating)
        realtimeFlow.emit(
            DeskRealtimeEvent.RoomUpdated(
                roomId = beforeEdit.roomId,
                members = beforeEdit.members + "bot-other",
                timestampEpochMs = 180_000L,
            ),
        )
        runCurrent()
        assertTrue(requireNotNull(vm.state.value.memberRead).changed)
        vm.editMembers(false)
        delayed.complete(beforeEdit)
        runCurrent()
        assertEquals(0, updates)
        assertFalse(vm.state.value.isUpdating)

        vm.editMembers(true)
        runCurrent()
        val waitingForList = CompletableDeferred<RoomSummary>()
        nextRead = waitingForList
        vm.updateRoom(edit.copy(request = requireNotNull(vm.state.value.memberRead).request))
        runCurrent()
        vm.editMembers(false)
        vm.observeRoomList(listOf(beforeEdit.copy(members = beforeEdit.members + "bot-other", memberCount = 3)), vm.beginRead())
        vm.observeRoomList(listOf(beforeEdit), vm.beginRead())
        waitingForList.complete(beforeEdit)
        runCurrent()
        assertEquals(0, updates)
        assertFalse(vm.state.value.isUpdating)

        vm.editMembers(true)
        runCurrent()
        val previousCheck = CompletableDeferred<RoomSummary>()
        nextRead = previousCheck
        vm.updateRoom(edit.copy(request = requireNotNull(vm.state.value.memberRead).request))
        runCurrent()
        vm.editMembers(false)
        vm.editMembers(true)
        runCurrent()
        assertEquals(beforeEdit, vm.state.value.memberRead?.source)
        previousCheck.complete(beforeEdit.copy(members = beforeEdit.members + "bot-other", memberCount = 3))
        runCurrent()
        assertEquals(0, updates)
        assertFalse(vm.state.value.isUpdating)
        assertTrue(requireNotNull(vm.state.value.memberRead).changed)
        assertNull(vm.state.value.memberSaveError)
        vm.editMembers(true)
        runCurrent()
        val closing = CompletableDeferred<RoomSummary>()
        nextRead = closing
        vm.updateRoom(edit.copy(request = requireNotNull(vm.state.value.memberRead).request))
        runCurrent()
        vm.editMembers(false)
        assertEquals(0, updates)
        vm.observeRoomList(listOf(beforeEdit, beforeEdit.copy(roomId = "unrelated", memberCount = 4)), vm.beginRead())
        closing.complete(beforeEdit)
        runCurrent()
        assertEquals(1, updates)
        assertEquals(listOf("bot-a", "bot-b", "bot-c"), lastUpdatedMembers)
        assertEquals(3, vm.state.value.room!!.members.size)

        assertEquals(StatusTone.DONE, vm.state.value.room!!.stateTone)

        vm.stopRoom("owner_stopped")
        runCurrent()
        assertTrue(stopRequested)
        assertEquals(lastUpdatedMembers, vm.state.value.room!!.members)
        assertEquals(beforeEdit.turnSeq + 1, vm.state.value.room!!.turnSeq)
        assertTrue(vm.state.value.room!!.isHalted)
        assertEquals(StatusTone.FAILED, vm.state.value.room!!.stateTone)
        assertFalse(vm.state.value.room!!.canSendMessage)
    }

    private fun awaitingRoom(state: String = "TURN_ACTIVE", chainStatus: String = "running") = RoomSummary(
        roomId = "room-await",
        name = "대기 방",
        mode = "coordinator",
        memberCount = 2,
        turnSeq = 1,
        maxHops = 4,
        chainStatus = chainStatus,
        state = state,
        activeChainId = "chain-a",
        members = listOf("bot-a", "bot-b"),
    )

    private fun awaitingUserMessage() = RoomMessage(
        messageId = "m-user",
        roomId = "room-await",
        senderRole = "user",
        content = "@bot-a 요약해줘",
        turnSeq = 1,
    )

    private fun sentAwaitingState() = RoomThreadReducer.sendSucceeded(
        state = RoomThreadReducer.loaded(RoomThreadReducer.opening("room-await"), awaitingRoom("IDLE", "idle")),
        updatedRoom = null,
        sentMessage = awaitingUserMessage(),
        nowEpochMs = 1_000L,
    )

    @Test
    fun roomAwaitingReplyIsSetOnSendAndClearedByBotMessageNotUserEcho() {
        val sent = sentAwaitingState()
        assertEquals(1_000L, sent.awaitingReplySinceMs)

        val echoed = RoomThreadReducer.applyRealtime(
            sent,
            DeskRealtimeEvent.RoomMessageReceived(
                roomId = "room-await",
                message = awaitingUserMessage(),
                timestampEpochMs = 1_100L,
            ),
        )
        assertEquals(1_000L, echoed.awaitingReplySinceMs)

        val replied = RoomThreadReducer.applyRealtime(
            echoed,
            DeskRealtimeEvent.RoomMessageReceived(
                roomId = "room-await",
                message = RoomMessage(
                    messageId = "m-bot",
                    roomId = "room-await",
                    senderRole = "assistant",
                    senderBotId = "bot-a",
                    content = "**요약**",
                    turnSeq = 2,
                ),
                timestampEpochMs = 1_200L,
            ),
        )
        assertNull(replied.awaitingReplySinceMs)
    }

    @Test
    fun roomAwaitingReplyIsClearedByProgressTerminalEventsStopAndSendFailure() {
        val sent = sentAwaitingState()
        val progress = RoomProgressState(
            roomId = "room-await",
            chainId = "chain-a",
            botId = "bot-a",
            displayName = "설계 봇",
            label = "생각 중",
            updatedAtEpochMs = 1_500L,
        )
        val withProgress = RoomThreadReducer.applyRealtime(sent, DeskRealtimeEvent.RoomProgressReceived(progress))
        assertNull(withProgress.awaitingReplySinceMs)
        assertNotNull(withProgress.activeProgress)

        val completed = RoomThreadReducer.applyRealtime(
            sent,
            DeskRealtimeEvent.RoomCompleted(roomId = "room-await", chainId = "chain-a", timestampEpochMs = 2_000L),
        )
        assertNull(completed.awaitingReplySinceMs)

        val halted = RoomThreadReducer.applyRealtime(
            sent,
            DeskRealtimeEvent.RoomHalted(roomId = "room-await", chainId = "chain-a", timestampEpochMs = 2_000L),
        )
        assertNull(halted.awaitingReplySinceMs)

        val awaitingOwner = RoomThreadReducer.applyRealtime(
            sent,
            DeskRealtimeEvent.RoomUpdated(roomId = "room-await", state = "AWAITING_OWNER", timestampEpochMs = 2_000L),
        )
        assertNull(awaitingOwner.awaitingReplySinceMs)

        val runningUpdate = RoomThreadReducer.applyRealtime(
            sent,
            DeskRealtimeEvent.RoomUpdated(roomId = "room-await", state = "TURN_ACTIVE", timestampEpochMs = 2_000L),
        )
        assertEquals(1_000L, runningUpdate.awaitingReplySinceMs)

        val stopped = RoomThreadReducer.stopSucceeded(sent, awaitingRoom("HALTED", "halted"))
        assertNull(stopped.awaitingReplySinceMs)

        val failed = RoomThreadReducer.sendFailed(sent, "전송 실패")
        assertNull(failed.awaitingReplySinceMs)

        val haltedOnSend = RoomThreadReducer.sendSucceeded(
            state = sent.copy(awaitingReplySinceMs = null),
            updatedRoom = awaitingRoom("HALTED", "halted"),
            sentMessage = awaitingUserMessage(),
            nowEpochMs = 3_000L,
        )
        assertNull(haltedOnSend.awaitingReplySinceMs)

        val archivedOnSend = RoomThreadReducer.sendSucceeded(
            state = sent.copy(awaitingReplySinceMs = null),
            updatedRoom = awaitingRoom("ARCHIVED", "archived"),
            sentMessage = awaitingUserMessage(),
            nowEpochMs = 3_000L,
        )
        assertNull(archivedOnSend.awaitingReplySinceMs)
    }

    @Test
    fun roomAwaitingReplyIsSetOnSendToCompletedOrIdleRoom() {
        val base = RoomThreadReducer.loaded(
            RoomThreadReducer.opening("room-await"),
            awaitingRoom("COMPLETED", "completed"),
        )
        assertNull(base.awaitingReplySinceMs)
        val toCompleted = RoomThreadReducer.sendSucceeded(
            state = base,
            updatedRoom = awaitingRoom("COMPLETED", "completed"),
            sentMessage = awaitingUserMessage(),
            nowEpochMs = 5_000L,
        )
        assertEquals(5_000L, toCompleted.awaitingReplySinceMs)
        val toIdle = RoomThreadReducer.sendSucceeded(
            state = base,
            updatedRoom = awaitingRoom("IDLE", "idle"),
            sentMessage = awaitingUserMessage(),
            nowEpochMs = 6_000L,
        )
        assertEquals(6_000L, toIdle.awaitingReplySinceMs)
    }

    @Test
    fun roomRefreshKeepsAwaitingWhileRunningAndPostSendRefreshKeepsArrivedProgress() {
        val sent = sentAwaitingState()
        val refreshedRunning = RoomThreadReducer.loaded(sent, awaitingRoom())
        assertEquals(1_000L, refreshedRunning.awaitingReplySinceMs)

        val refreshedCompleted = RoomThreadReducer.loaded(sent, awaitingRoom("COMPLETED", "completed"))
        assertNull(refreshedCompleted.awaitingReplySinceMs)

        val progress = RoomProgressState(
            roomId = "room-await",
            chainId = "chain-a",
            botId = "bot-a",
            displayName = "설계 봇",
            label = "생각 중",
            updatedAtEpochMs = 1_500L,
        )
        val withProgress = RoomThreadReducer.applyRealtime(sent, DeskRealtimeEvent.RoomProgressReceived(progress))
        val staleSnapshot = awaitingRoom("AWAITING_OWNER", "awaiting_owner")
        assertNull(RoomThreadReducer.loaded(withProgress, staleSnapshot).activeProgress)
        assertEquals(progress, RoomThreadReducer.refreshedAfterSend(withProgress, staleSnapshot).activeProgress)
        assertNull(
            RoomThreadReducer.refreshedAfterSend(withProgress, awaitingRoom("COMPLETED", "completed")).activeProgress,
        )
    }

    @Test
    fun roomAwaitingWorkingCardIsRunningWithReplyLabel() {
        val card = buildRoomAwaitingWorkingCard(roomId = "room-await", sinceMs = 1_000L, nowMs = 4_500L)
        assertEquals(WorkingStatus.RUNNING, card.status)
        assertEquals(3_500L, card.elapsedMs)
        assertNull(card.note)
        assertEquals("응답 준비 중…", card.resolvedHeartbeatLabel)
        assertEquals("응답 준비 중…", card.steps.single().label)
    }

    @Test
    fun roomAwaitingWorkingCardTurnsLateAfterThreshold() {
        val card = buildRoomAwaitingWorkingCard(
            roomId = "room-await",
            sinceMs = 1_000L,
            nowMs = 1_000L + WORKING_LATE_THRESHOLD_MS,
        )
        assertEquals(WorkingStatus.LATE, card.status)
        assertNotNull(card.note)
    }

    @Test
    fun roomAwaitingReplyIsClearedAfterHardCap() {
        val sent = sentAwaitingState()
        val beforeCap = RoomThreadReducer.expireAwaitingReply(sent, 1_000L + RoomThreadReducer.AWAITING_REPLY_CAP_MS - 1L)
        assertEquals(1_000L, beforeCap.awaitingReplySinceMs)
        assertFalse(RoomThreadReducer.isAwaitingReplyExpired(1_000L, 1_000L + RoomThreadReducer.AWAITING_REPLY_CAP_MS - 1L))
        val atCap = RoomThreadReducer.expireAwaitingReply(sent, 1_000L + RoomThreadReducer.AWAITING_REPLY_CAP_MS)
        assertNull(atCap.awaitingReplySinceMs)
        assertTrue(RoomThreadReducer.isAwaitingReplyExpired(1_000L, 1_000L + RoomThreadReducer.AWAITING_REPLY_CAP_MS))
    }

    @Test
    fun roomSnapshotWithAssistantReplyAfterLastUserMessageClearsAwaiting() {
        val sent = sentAwaitingState()
        val reply = RoomMessage(
            messageId = "m-bot",
            roomId = "room-await",
            senderRole = "assistant",
            senderBotId = "bot-a",
            content = "완료",
            turnSeq = 2,
        )
        val olderReply = reply.copy(messageId = "m-bot-old", turnSeq = 0)
        val withReply = awaitingRoom().copy(messages = listOf(awaitingUserMessage(), reply))
        assertNull(RoomThreadReducer.loaded(sent, withReply).awaitingReplySinceMs)
        assertNull(RoomThreadReducer.refreshedAfterSend(sent, withReply).awaitingReplySinceMs)

        val onlyOlderReply = awaitingRoom().copy(messages = listOf(olderReply, awaitingUserMessage()))
        assertEquals(1_000L, RoomThreadReducer.loaded(sent, onlyOlderReply).awaitingReplySinceMs)
    }

    @Test
    fun roomAwaitingOwnerSnapshotClearsAwaitingAndIdleOnlyKeptInPostSendRefresh() {
        val sent = sentAwaitingState()
        val awaitingOwner = awaitingRoom("AWAITING_OWNER", "awaiting_owner")
        assertNull(RoomThreadReducer.loaded(sent, awaitingOwner).awaitingReplySinceMs)
        assertNull(RoomThreadReducer.refreshedAfterSend(sent, awaitingOwner).awaitingReplySinceMs)

        val idle = awaitingRoom("IDLE", "idle")
        assertNull(RoomThreadReducer.loaded(sent, idle).awaitingReplySinceMs)
        assertEquals(1_000L, RoomThreadReducer.refreshedAfterSend(sent, idle).awaitingReplySinceMs)
    }

    @Test
    fun deleteBotRemovesBotFromHomeSnapshotCatalogAndActiveBotThread() = runTest(mainDispatcher) {
        val botA = sampleBot(id = "bot-a", name = "봇 A")
        val botB = sampleBot(id = "bot-b", name = "봇 B", executionMode = BotExecutionMode.SINGLE_PASS)
        val approvalA = BotApprovalItem(
            approvalId = "apr-a",
            botId = "bot-a",
            botDisplayName = "봇 A",
            runId = "run-a",
            actionId = "act-a",
            descriptor = ActionDescriptor("send", ActionClass.SEND, "t", "a".repeat(64), 1, true, false),
            botProseNote = "",
            createdAtEpochMs = 1L,
            expiresAtEpochMs = 2L,
        )
        val snapshot = DeskSnapshot(
            serverVersion = "0.2.4",
            generatedAt = "2026-11-30T00:00:00Z",
            estop = EstopState(active = false),
            bots = listOf(botA, botB),
            approvals = listOf(approvalA),
            rooms = emptyList(),
            boardCards = listOf(
                BoardCard("approval:apr-a", "t", "m", CardState.NEEDS_YOU, WaitingKind.HUMAN, approvalId = "apr-a"),
                BoardCard("run:p:r", "r", "m", CardState.WORKING, WaitingKind.NONE, runId = "r"),
            ),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
        )
        val reduced = HomeReducer.reduce(HomeUiState(snapshot = snapshot), HomeUiIntent.BotDeleted("bot-a")).state
        assertEquals(listOf("bot-b"), reduced.snapshot!!.bots.map { it.botId })
        assertTrue(reduced.snapshot!!.approvals.isEmpty())
        assertEquals(1, reduced.snapshot!!.boardCards.size)

        val deletedCalls = mutableListOf<String>()
        val ops = object : FakeBotOpsRepo() {
            override suspend fun deleteBot(botId: String): Result<Unit> {
                deletedCalls += botId
                return Result.success(Unit)
            }
        }
        val catalogVm = BotCatalogViewModel(ops)
        val catalogDeleted = mutableListOf<String>()
        val catJob = launch { catalogDeleted += catalogVm.botDeleted.first() }
        catalogVm.deleteBot("bot-a")
        runCurrent()
        catJob.cancel()
        assertEquals(listOf("bot-a"), deletedCalls)
        assertEquals(listOf("bot-a"), catalogDeleted)

        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> =
                flowOf(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        }
        val liveVm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = FakeGenUiRepo,
            botChat = FakeBotChatRepo,
            botBrowser = FakeBotBrowserRepo,
            botOperations = ops,
            deskRealtime = UnusedDeskRealtimeRepository,
        )
        liveVm.attach(botB)
        runCurrent()
        val liveDeleted = mutableListOf<String>()
        val liveJob = launch { liveDeleted += liveVm.deletedBots.first() }
        liveVm.deleteBot("bot-b")
        runCurrent()
        liveJob.cancel()
        assertNull(liveVm.state.value.bot)
        assertEquals(listOf("bot-b"), liveDeleted)
    }

    @Test
    fun roomThreadDestinationSerializesRoundTripAndCanonicalCopyMatchesSpec() {
        val dest: AppDestination = AppDestination.RoomThread(roomId = "room-abc")
        val encoded = Json.encodeToString(AppDestination.serializer(), dest)
        assertEquals(dest, Json.decodeFromString(AppDestination.serializer(), encoded))

        assertEquals("2단계 심화 자동 실행", BotExecutionMode.REWRITE_AND_EXECUTE.labelKo)
        assertEquals("단일 실행", BotExecutionMode.SINGLE_PASS.labelKo)
        assertTrue(BotExecutionMode.fromWire("rewrite_and_execute").isTwoStageDeepExecution)
        assertFalse(BotExecutionMode.fromWire("single_pass").isTwoStageDeepExecution)
        assertFalse(BotExecutionMode.fromWire(null).isTwoStageDeepExecution)
        assertEquals(
            listOf("coordinator", "pipeline", "standup"),
            CANONICAL_ROOM_MODE_OPTIONS.map { it.first },
        )
    }

    @Test
    fun createRoomDropsStaleResponseAfterResetConnection() = runTest {
        val pendingCreate = CompletableDeferred<Result<RoomSummary>>()
        val createdRoom = RoomSummary(
            roomId = "room-stale",
            name = "늦은 응답 방",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 0,
            maxHops = 4,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-a", "bot-b"),
        )
        val repo = object : TestRoomRepository {
            override suspend fun listRooms() = Result.success(emptyList<RoomSummary>())
            override suspend fun getRoom(roomId: String) = Result.failure<RoomSummary>(UnsupportedOperationException())
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ) = pendingCreate.await()
            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ) = Result.failure<RoomSummary>(UnsupportedOperationException())
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission) =
                Result.failure<RoomSendResult>(UnsupportedOperationException())
            override suspend fun stopRoom(roomId: String, reason: String?) =
                Result.failure<RoomSummary>(UnsupportedOperationException())
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = flowOf()
        }

        val vm = RoomThreadViewModel(repo)
        val createdIds = mutableListOf<String>()
        val mutatedIds = mutableListOf<String>()
        val createdJob = launch { vm.roomCreated.collect { createdIds += it } }
        val mutatedJob = launch { vm.roomMutated.collect { mutatedIds += it } }

        vm.createRoom(name = "늦은 응답 방", botIds = listOf("bot-a", "bot-b"))
        runCurrent()
        assertTrue(vm.state.value.isCreating)

        vm.resetConnection()
        assertFalse(vm.state.value.isCreating)

        pendingCreate.complete(Result.success(createdRoom))
        runCurrent()

        assertTrue(createdIds.isEmpty())
        assertTrue(mutatedIds.isEmpty())
        assertNull(vm.state.value.roomId)
        createdJob.cancel()
        mutatedJob.cancel()
    }

    private object FakeGenUiRepo : GenUiRepository {
        override suspend fun submit(botId: String, blockId: String, values: Map<String, String>) =
            Result.failure<GenUiSubmission>(UnsupportedOperationException())
    }

    private object FakeBotChatRepo : TestBotChatRepository {
        override suspend fun loadMessages(botId: String, conversationId: String?) =
            Result.success(com.agentflow.mobile.core.model.BotChatThread())
        override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
            Result.failure<com.agentflow.mobile.core.model.BotChatSendResult>(UnsupportedOperationException())
    }

    private object FakeBotBrowserRepo : BotBrowserRepository {
        override suspend fun loadScreenshot(botId: String, artifactId: String) =
            Result.failure<ByteArray>(UnsupportedOperationException())
        override suspend fun resolveWall(botId: String, action: String, runId: String?) =
            Result.success(Unit)
    }

    private open class FakeBotOpsRepo : TestBotOperationsRepository {
        override suspend fun loadBotDetail(botId: String) =
            Result.failure<BotDetailSummary>(UnsupportedOperationException())
        override suspend fun toggleBotPaused(botId: String, paused: Boolean) =
            Result.failure<BotSummary>(UnsupportedOperationException())
        override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) =
            Result.failure<BotRoutineSummary>(UnsupportedOperationException())
        override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) =
            Result.failure<WorkflowRunSummary>(UnsupportedOperationException())
        override suspend fun loadTemplates() =
            Result.failure<Pair<List<BotTemplateCategory>, List<BotTemplateSummary>>>(UnsupportedOperationException())
        override suspend fun loadConnectors() =
            Result.failure<List<ConnectorHealthSummary>>(UnsupportedOperationException())
    }
}
