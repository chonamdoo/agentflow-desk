package com.agentflow.mobile

import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiRole
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.mvi.BotStopPhase
import com.agentflow.mobile.domain.mvi.BotStopTarget
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class BotLivePhaseAndFilterViewModelTest {

    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun sampleBot(botId: String = "bot-phase"): BotSummary = BotSummary(
        botId = botId,
        slug = botId,
        displayName = "단계 검증 봇",
        role = "개발",
        cardState = CardState.WORKING,
        characterState = BotCharacterState.WORKING,
        hueSlot = AgentHueSlot.SLOT_2,
        policyEpoch = 1,
        activeRunId = "run-1",
    )

    private fun createViewModel(
        repo: BotChatRepository,
        signals: MutableSharedFlow<AgUiStreamSignal>,
        events: MutableSharedFlow<DeskRealtimeEvent>,
    ): BotLiveViewModel = BotLiveViewModel(
        observeBotLiveRun = ObserveBotLiveRunUseCase(object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = signals
        }),
        genUi = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>) =
                Result.failure<GenUiSubmission>(UnsupportedOperationException())
        },
        botChat = repo,
        botBrowser = object : BotBrowserRepository {
            override suspend fun loadScreenshot(botId: String, artifactId: String) =
                Result.failure<ByteArray>(UnsupportedOperationException())
            override suspend fun resolveWall(botId: String, action: String, runId: String?) = Result.success(Unit)
        },
        botOperations = object : TestBotOperationsRepository {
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
        },
        deskRealtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = events
        },
    )

    @Test
    fun wsUserInsertDoesNotSpinRefreshWhilePass1Pass2MergeWithoutReleasingStreamUntilDone() = runTest(mainDispatcher) {
        val bot = sampleBot()
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 32)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        var loadCalls = 0
        var serverMessage = BotChatMessage(
            messageId = "m-asst",
            conversationId = "conv-1",
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "생각 중…",
            contentRevision = 0L,
            phase = BotMessagePhase.PENDING,
            isFinal = false,
        )
        val repo = object : TestBotChatRepository {
            override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> {
                loadCalls++
                return Result.success(
                    BotChatThread(
                        conversationId = "conv-1",
                        messages = listOf(serverMessage),
                    ),
                )
            }
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
            override suspend fun loadMcpInstalls() = Result.success(emptyList<com.agentflow.mobile.core.model.McpInstallSummary>())
            override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
                Result.success(emptyList<com.agentflow.mobile.core.model.McpPreviewServer>())
            override suspend fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) =
                Result.failure<com.agentflow.mobile.core.model.McpInstallSummary>(UnsupportedOperationException())
        }

        val vm = createViewModel(repo, signals, events)
        vm.attach(bot)
        runCurrent()
        assertEquals(1, loadCalls)
        assertEquals("conv-1", vm.state.value.conversationId)

        signals.emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        signals.emit(AgUiStreamSignal.EventReceived(AgUiEvent.RunStarted("conv-1", "run-1", timestamp = 1_000L)))
        signals.emit(AgUiStreamSignal.EventReceived(AgUiEvent.TextMessageStart("m-asst", AgUiRole.ASSISTANT, timestamp = 1_001L)))
        signals.emit(AgUiStreamSignal.EventReceived(AgUiEvent.TextMessageContent("m-asst", "초안", timestamp = 1_002L)))
        runCurrent()

        events.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = bot.botId,
                conversationId = "conv-1",
                messageId = "m-user",
                phase = BotMessagePhase.UNKNOWN,
                timestampEpochMs = 1_005L,
                contentRevision = null,
                isFinal = null,
            ),
        )
        runCurrent()
        assertEquals(1, loadCalls)
        assertFalse("m-user" in vm.state.value.streamState.terminalMessageIds)

        events.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = bot.botId,
                conversationId = "",
                messageId = "m-asst",
                phase = BotMessagePhase.DONE,
                timestampEpochMs = 1_006L,
                contentRevision = 99L,
                isFinal = true,
            ),
        )
        events.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = bot.botId,
                conversationId = "conv-other",
                messageId = "m-asst",
                phase = BotMessagePhase.DONE,
                timestampEpochMs = 1_007L,
                contentRevision = 99L,
                isFinal = true,
            ),
        )
        events.emit(
            DeskRealtimeEvent.BotChatProgress(
                botId = bot.botId,
                conversationId = "",
                messageId = "m-asst",
                phase = "tool",
                label = "빈 대화 진행 무시",
                heartbeat = true,
                hasOutput = false,
                timestampEpochMs = 1_008L,
            ),
        )
        events.emit(
            DeskRealtimeEvent.BotChatProgress(
                botId = bot.botId,
                conversationId = "conv-other",
                messageId = "m-asst",
                phase = "tool",
                label = "다른 대화 진행 무시",
                heartbeat = true,
                hasOutput = false,
                timestampEpochMs = 1_009L,
            ),
        )
        runCurrent()
        assertEquals(1, loadCalls)
        assertFalse("m-asst" in vm.state.value.streamState.terminalMessageIds)
        assertEquals(null, vm.state.value.streamState.liveProgressLabel)

        serverMessage = serverMessage.copy(
            content = "1단계 아주 긴 프롬프트 재작성 결과입니다.",
            contentRevision = 1L,
            phase = BotMessagePhase.PASS1,
            isFinal = false,
        )
        events.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = bot.botId,
                conversationId = "conv-1",
                messageId = "m-asst",
                phase = BotMessagePhase.PASS1,
                timestampEpochMs = 1_010L,
                contentRevision = 1L,
                isFinal = false,
            ),
        )
        runCurrent()
        assertEquals(2, loadCalls)
        assertEquals(BotMessagePhase.PASS1, vm.state.value.chatMessages.single().phase)
        assertFalse("m-asst" in vm.state.value.streamState.terminalMessageIds)
        assertFalse(vm.state.value.streamState.messages.single().completed)

        serverMessage = serverMessage.copy(
            content = "2단계 진행 중",
            contentRevision = 3L,
            phase = BotMessagePhase.PASS2,
            isFinal = false,
        )
        events.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = bot.botId,
                conversationId = "conv-1",
                messageId = "m-asst",
                phase = BotMessagePhase.PASS2,
                timestampEpochMs = 1_020L,
                contentRevision = 3L,
                isFinal = false,
            ),
        )
        runCurrent()
        assertEquals(3, loadCalls)
        assertEquals("2단계 진행 중", vm.state.value.chatMessages.single().content)
        assertEquals(BotMessagePhase.PASS2, vm.state.value.chatMessages.single().phase)
        assertFalse("m-asst" in vm.state.value.streamState.terminalMessageIds)
        assertFalse(vm.state.value.streamState.messages.single().completed)

        serverMessage = serverMessage.copy(
            content = "최종 답변: 작업 실행 중…",
            contentRevision = 4L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        events.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = bot.botId,
                conversationId = "conv-1",
                messageId = "m-asst",
                phase = BotMessagePhase.DONE,
                timestampEpochMs = 1_030L,
                contentRevision = 4L,
                isFinal = true,
            ),
        )
        runCurrent()
        assertEquals(4, loadCalls)
        assertEquals("최종 답변: 작업 실행 중…", vm.state.value.chatMessages.single().content)
        assertEquals(BotMessagePhase.DONE, vm.state.value.chatMessages.single().phase)
        assertTrue(vm.state.value.chatMessages.single().isFinalPhase)
        assertTrue("m-asst" in vm.state.value.streamState.terminalMessageIds)
        assertTrue(vm.state.value.streamState.messages.single().completed)
    }

    @Test
    fun sendTwoOverlappingMessagesKeepBothVisibleAndPollUntilBothBecomeFinalWithoutWs() = runTest(mainDispatcher) {
        val bot = sampleBot("b01a7f01-0003-4000-8000-af0000000003")
        val convId = "conv-${bot.botId}"
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 32)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        val serverMessages = mutableListOf<BotChatMessage>()
        var loadCalls = 0
        var sendIndex = 0
        val repo = object : TestBotChatRepository {
            override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> {
                loadCalls++
                return Result.success(BotChatThread(conversationId = convId, messages = serverMessages.toList()))
            }

            override suspend fun sendMessage(
                botId: String,
                prompt: String,
                conversationId: String?,
                selection: ChatModelOption?,
            ): Result<BotChatSendResult> {
                sendIndex++
                val userSeq = if (sendIndex == 1) 5 else 7
                val asstSeq = userSeq + 1
                val userMsg = BotChatMessage(
                    messageId = "u-$userSeq",
                    conversationId = convId,
                    seq = userSeq,
                    role = BotChatRole.USER,
                    content = prompt,
                    contentRevision = 1L,
                    phase = BotMessagePhase.DONE,
                    isFinal = true,
                )
                val asstMsg = BotChatMessage(
                    messageId = "a-$asstSeq",
                    conversationId = convId,
                    seq = asstSeq,
                    role = BotChatRole.ASSISTANT,
                    content = "생각 중...",
                    contentRevision = 0L,
                    phase = BotMessagePhase.PENDING,
                    isFinal = false,
                )
                serverMessages += userMsg
                serverMessages += asstMsg
                return Result.success(
                    BotChatSendResult(
                        conversationId = convId,
                        userMessage = userMsg,
                        assistantMessage = asstMsg,
                    ),
                )
            }

            override suspend fun loadMcpInstalls() = Result.success(emptyList<com.agentflow.mobile.core.model.McpInstallSummary>())
            override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
                Result.success(emptyList<com.agentflow.mobile.core.model.McpPreviewServer>())
            override suspend fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) =
                Result.failure<com.agentflow.mobile.core.model.McpInstallSummary>(UnsupportedOperationException())
        }

        val vm = createViewModel(repo, signals, events)
        vm.attach(bot)
        runCurrent()
        assertEquals(1, loadCalls)

        vm.editChatInput("조사해")
        vm.sendChatMessage(bot.botId)
        runCurrent()
        assertEquals(listOf("u-5", "a-6"), vm.state.value.chatMessages.map { it.messageId })
        assertEquals(BotMessagePhase.PENDING, vm.state.value.chatMessages[1].phase)

        vm.editChatInput("너 스케줄 돌고 있어?")
        vm.sendChatMessage(bot.botId)
        runCurrent()
        assertEquals(listOf("u-5", "a-6", "u-7", "a-8"), vm.state.value.chatMessages.map { it.messageId })

        val longReport = "경쟁 레포 분석 결과 ".repeat(600)
        serverMessages[1] = serverMessages[1].copy(
            content = longReport,
            contentRevision = 1L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        advanceTimeBy(2_500L)
        runCurrent()
        assertEquals(BotMessagePhase.DONE, vm.state.value.chatMessages[1].phase)
        assertEquals(longReport, vm.state.value.chatMessages[1].content)
        assertEquals(BotMessagePhase.PENDING, vm.state.value.chatMessages[3].phase)

        serverMessages[3] = serverMessages[3].copy(
            content = "현재 일일 감시 스케줄이 매일 오전 9시에 실행되도록 켜져 있습니다.",
            contentRevision = 1L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        advanceTimeBy(2_500L)
        runCurrent()
        assertEquals(BotMessagePhase.DONE, vm.state.value.chatMessages[3].phase)
        assertTrue(vm.state.value.chatMessages[3].content.contains("일일 감시 스케줄"))

        val loadCallsAfterAllFinal = loadCalls
        advanceTimeBy(15_000L)
        runCurrent()
        assertEquals(loadCallsAfterAllFinal, loadCalls)
    }

    @Test
    fun wsReconnectAndReconnectIfDisconnectedResyncMissedCompletedReplies() = runTest(mainDispatcher) {
        val bot = sampleBot("bot-resync")
        val convId = "conv-resync"
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 32)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        var serverReply = BotChatMessage(
            messageId = "a-6",
            conversationId = convId,
            seq = 6,
            role = BotChatRole.ASSISTANT,
            content = "요청을 정리하고 있습니다...",
            contentRevision = 0L,
            phase = BotMessagePhase.PENDING,
            isFinal = false,
        )
        var loadCalls = 0
        val repo = object : TestBotChatRepository {
            override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> {
                loadCalls++
                return Result.success(BotChatThread(conversationId = convId, messages = listOf(serverReply)))
            }
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
            override suspend fun loadMcpInstalls() = Result.success(emptyList<com.agentflow.mobile.core.model.McpInstallSummary>())
            override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
                Result.success(emptyList<com.agentflow.mobile.core.model.McpPreviewServer>())
            override suspend fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) =
                Result.failure<com.agentflow.mobile.core.model.McpInstallSummary>(UnsupportedOperationException())
        }

        val vm = createViewModel(repo, signals, events)
        vm.attach(bot)
        runCurrent()
        assertEquals(BotMessagePhase.PENDING, vm.state.value.chatMessages.single().phase)

        serverReply = serverReply.copy(
            content = "연결 복구 후 불러온 최종 응답입니다.",
            contentRevision = 1L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        events.emit(DeskRealtimeEvent.Reconnected(reason = "ws_reconnected", timestampEpochMs = 2_000L))
        runCurrent()
        assertEquals(2, loadCalls)
        assertEquals(BotMessagePhase.DONE, vm.state.value.chatMessages.single().phase)
        assertEquals("연결 복구 후 불러온 최종 응답입니다.", vm.state.value.chatMessages.single().content)

        serverReply = serverReply.copy(
            content = "포그라운드 복귀 시 동기화된 수정 응답입니다.",
            contentRevision = 2L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        vm.reconnectIfDisconnected()
        runCurrent()
        assertEquals(3, loadCalls)
        assertEquals("포그라운드 복귀 시 동기화된 수정 응답입니다.", vm.state.value.chatMessages.single().content)
    }

    @Test
    fun staleHistoryDuringRefreshReplyDoesNotPoisonCacheAndComposerPreservesConcurrentEdits() = runTest(mainDispatcher) {
        val bot = sampleBot("bot-stale")
        val convId = "conv-stale"
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 32)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        val sendGate = CompletableDeferred<BotChatSendResult>()
        var loadIndex = 0
        val pendingRow = BotChatMessage(
            messageId = "a-1",
            conversationId = convId,
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "생각 중...",
            contentRevision = 0L,
            phase = BotMessagePhase.PENDING,
            isFinal = false,
        )
        val doneRow = pendingRow.copy(
            content = "최종 완료 응답",
            contentRevision = 1L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        val repo = object : TestBotChatRepository {
            override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> {
                loadIndex++
                val msg = if (loadIndex <= 2) pendingRow else doneRow
                return Result.success(BotChatThread(conversationId = convId, messages = listOf(msg)))
            }
            override suspend fun sendMessage(
                botId: String,
                prompt: String,
                conversationId: String?,
                selection: ChatModelOption?,
            ): Result<BotChatSendResult> = Result.success(sendGate.await())
            override suspend fun loadMcpInstalls() = Result.success(emptyList<com.agentflow.mobile.core.model.McpInstallSummary>())
            override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
                Result.success(emptyList<com.agentflow.mobile.core.model.McpPreviewServer>())
            override suspend fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) =
                Result.failure<com.agentflow.mobile.core.model.McpInstallSummary>(UnsupportedOperationException())
        }

        val vm = createViewModel(repo, signals, events)
        vm.attach(bot)
        runCurrent()
        assertEquals(1, loadIndex)

        events.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = bot.botId,
                conversationId = convId,
                messageId = "a-1",
                phase = BotMessagePhase.DONE,
                timestampEpochMs = 1_000L,
                contentRevision = 1L,
                isFinal = true,
            ),
        )
        runCurrent()
        assertEquals(2, loadIndex)
        assertEquals(BotMessagePhase.PENDING, vm.state.value.chatMessages.single().phase)

        events.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = bot.botId,
                conversationId = convId,
                messageId = "a-1",
                phase = BotMessagePhase.DONE,
                timestampEpochMs = 1_500L,
                contentRevision = 1L,
                isFinal = true,
            ),
        )
        runCurrent()
        assertEquals(3, loadIndex)
        assertEquals(BotMessagePhase.DONE, vm.state.value.chatMessages.single().phase)
        assertEquals("최종 완료 응답", vm.state.value.chatMessages.single().content)

        vm.editChatInput("첫 질문")
        vm.sendChatMessage(bot.botId)
        runCurrent()
        vm.editChatInput("전송 중 작성한 두 번째 질문")
        runCurrent()
        sendGate.complete(
            BotChatSendResult(
                conversationId = convId,
                userMessage = BotChatMessage(
                    messageId = "u-3",
                    conversationId = convId,
                    seq = 3,
                    role = BotChatRole.USER,
                    content = "첫 질문",
                    contentRevision = 1L,
                    phase = BotMessagePhase.DONE,
                    isFinal = true,
                ),
            ),
        )
        runCurrent()
        assertFalse(vm.composerState.value.isSending)
        assertEquals("전송 중 작성한 두 번째 질문", vm.composerState.value.input)
    }

    @Test
    fun setVisiblePausesPollingWhenHiddenAndResyncsHistoryOnForegroundReturnOrSameBotReentry() = runTest(mainDispatcher) {
        val bot = sampleBot("bot-lifecycle")
        val convId = "conv-lifecycle"
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 32)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        var serverReply = BotChatMessage(
            messageId = "a-life",
            conversationId = convId,
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "생각 중...",
            contentRevision = 0L,
            phase = BotMessagePhase.PENDING,
            isFinal = false,
        )
        var loadCalls = 0
        val repo = object : TestBotChatRepository {
            override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> {
                loadCalls++
                return Result.success(BotChatThread(conversationId = convId, messages = listOf(serverReply)))
            }
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
            override suspend fun loadMcpInstalls() = Result.success(emptyList<com.agentflow.mobile.core.model.McpInstallSummary>())
            override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
                Result.success(emptyList<com.agentflow.mobile.core.model.McpPreviewServer>())
            override suspend fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) =
                Result.failure<com.agentflow.mobile.core.model.McpInstallSummary>(UnsupportedOperationException())
        }

        val vm = createViewModel(repo, signals, events)
        vm.attach(bot)
        runCurrent()
        assertEquals(1, loadCalls)

        vm.setVisible(bot.botId, false)
        runCurrent()
        advanceTimeBy(10_000L)
        runCurrent()
        assertEquals(1, loadCalls)

        serverReply = serverReply.copy(
            content = "화면 복귀 후 받아온 완료 응답입니다.",
            contentRevision = 1L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        vm.setVisible(bot.botId, true)
        runCurrent()
        assertEquals(2, loadCalls)
        assertEquals(BotMessagePhase.DONE, vm.state.value.chatMessages.single().phase)
        assertEquals("화면 복귀 후 받아온 완료 응답입니다.", vm.state.value.chatMessages.single().content)

        advanceTimeBy(10_000L)
        runCurrent()
        assertEquals(2, loadCalls)
    }

    @Test
    fun fallbackPollingBacksOffSilentlyOnTransientFailureAndSendFailurePreservesConcurrentDraft() = runTest(mainDispatcher) {
        val bot = sampleBot("bot-backoff")
        val convId = "conv-backoff"
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 32)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        val sendFailureGate = CompletableDeferred<Result<BotChatSendResult>>()
        val pendingReply = BotChatMessage(
            messageId = "a-bo",
            conversationId = convId,
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "생각 중...",
            contentRevision = 0L,
            phase = BotMessagePhase.PENDING,
            isFinal = false,
        )
        val doneReply = pendingReply.copy(
            content = "백오프 후 복구된 완료 응답",
            contentRevision = 1L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        var loadCalls = 0
        val repo = object : TestBotChatRepository {
            override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> {
                loadCalls++
                return when (loadCalls) {
                    1 -> Result.success(BotChatThread(conversationId = convId, messages = listOf(pendingReply)))
                    2 -> Result.failure(IllegalStateException("일시적인 네트워크 끊김"))
                    else -> Result.success(BotChatThread(conversationId = convId, messages = listOf(doneReply)))
                }
            }
            override suspend fun sendMessage(
                botId: String,
                prompt: String,
                conversationId: String?,
                selection: ChatModelOption?,
            ): Result<BotChatSendResult> = sendFailureGate.await()
            override suspend fun loadMcpInstalls() = Result.success(emptyList<com.agentflow.mobile.core.model.McpInstallSummary>())
            override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
                Result.success(emptyList<com.agentflow.mobile.core.model.McpPreviewServer>())
            override suspend fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) =
                Result.failure<com.agentflow.mobile.core.model.McpInstallSummary>(UnsupportedOperationException())
        }

        val vm = createViewModel(repo, signals, events)
        vm.attach(bot)
        runCurrent()
        assertEquals(1, loadCalls)

        advanceTimeBy(2_500L)
        runCurrent()
        assertEquals(2, loadCalls)
        assertEquals(null, vm.state.value.historyError)

        advanceTimeBy(2_500L)
        runCurrent()
        assertEquals(2, loadCalls)

        advanceTimeBy(2_500L)
        runCurrent()
        assertEquals(3, loadCalls)
        assertEquals(BotMessagePhase.DONE, vm.state.value.chatMessages.single().phase)
        assertEquals("백오프 후 복구된 완료 응답", vm.state.value.chatMessages.single().content)

        vm.editChatInput("실패할 메시지")
        vm.sendChatMessage(bot.botId)
        runCurrent()
        vm.editChatInput("실패 중 새로 적은 초안")
        runCurrent()
        sendFailureGate.complete(Result.failure(IllegalStateException("전송 오류")))
        runCurrent()
        assertFalse(vm.composerState.value.isSending)
        assertEquals("실패 중 새로 적은 초안", vm.composerState.value.input)
        assertEquals("전송 오류", vm.composerState.value.errorMessage)
    }

    @Test
    fun loadMcpInstallsFailureSurfacesMcpErrorInBotLiveState() = runTest(mainDispatcher) {
        val bot = sampleBot()
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 8)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 8)
        val repo = object : TestBotChatRepository {
            override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> =
                Result.success(BotChatThread(conversationId = "conv-1", messages = emptyList()))
            override suspend fun sendMessage(
                botId: String,
                prompt: String,
                conversationId: String?,
                selection: ChatModelOption?,
            ) = Result.failure<BotChatSendResult>(UnsupportedOperationException())
            override suspend fun loadMcpInstalls() =
                Result.failure<List<com.agentflow.mobile.core.model.McpInstallSummary>>(
                    IllegalStateException("HTTP 503"),
                )
            override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
                Result.success(emptyList<com.agentflow.mobile.core.model.McpPreviewServer>())
            override suspend fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) =
                Result.failure<com.agentflow.mobile.core.model.McpInstallSummary>(UnsupportedOperationException())
        }

        val vm = createViewModel(repo, signals, events)
        vm.attach(bot)
        runCurrent()

        assertEquals("MCP 연결 목록을 불러오지 못했습니다: HTTP 503", vm.state.value.mcpError)
        assertEquals(
            com.agentflow.mobile.domain.mvi.McpFailureSource.LOAD,
            vm.state.value.mcpErrorSource,
        )
    }

    @Test
    fun toggleMcpInstallFailureSurfacesToggleFailureSource() = runTest(mainDispatcher) {
        val bot = sampleBot()
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 8)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 8)
        val install = com.agentflow.mobile.core.model.McpInstallSummary(
            installId = "github",
            titleKo = "GitHub",
            transport = "streamable-http",
            riskTier = "read_only",
            pinnedVersion = "1.0.0",
            enabled = true,
            targetBotIds = listOf(bot.botId),
            lastTestOk = true,
            lastToolCount = 2,
        )
        val repo = object : TestBotChatRepository {
            override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> =
                Result.success(BotChatThread(conversationId = "conv-1", messages = emptyList()))
            override suspend fun sendMessage(
                botId: String,
                prompt: String,
                conversationId: String?,
                selection: ChatModelOption?,
            ) = Result.failure<BotChatSendResult>(UnsupportedOperationException())
            override suspend fun loadMcpInstalls() = Result.success(listOf(install))
            override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
                Result.success(emptyList<com.agentflow.mobile.core.model.McpPreviewServer>())
            override suspend fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) =
                Result.failure<com.agentflow.mobile.core.model.McpInstallSummary>(
                    IllegalStateException("HTTP 403"),
                )
        }

        val vm = createViewModel(repo, signals, events)
        vm.attach(bot)
        runCurrent()
        vm.toggleBotMcpInstall("github", bot.botId, false)
        runCurrent()

        assertEquals("HTTP 403", vm.state.value.mcpError)
        assertEquals(
            com.agentflow.mobile.domain.mvi.McpFailureSource.TOGGLE,
            vm.state.value.mcpErrorSource,
        )
    }

    private class GatedSendRepository : TestBotChatRepository {
        val gate = CompletableDeferred<Result<BotChatSendResult>>()
        val sentBotIds = mutableListOf<String>()

        override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
        override suspend fun loadMessages(botId: String, conversationId: String?) =
            Result.success(BotChatThread(conversationId = "conv-$botId", messages = emptyList()))
        override suspend fun sendMessage(
            botId: String,
            prompt: String,
            conversationId: String?,
            selection: ChatModelOption?,
        ): Result<BotChatSendResult> {
            sentBotIds += botId
            return gate.await()
        }
        override suspend fun loadMcpInstalls() = Result.success(emptyList<com.agentflow.mobile.core.model.McpInstallSummary>())
        override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
            Result.success(emptyList<com.agentflow.mobile.core.model.McpPreviewServer>())
        override suspend fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) =
            Result.failure<com.agentflow.mobile.core.model.McpInstallSummary>(UnsupportedOperationException())
    }

    private fun gatedViewModel(repo: GatedSendRepository) = createViewModel(
        repo,
        MutableSharedFlow(extraBufferCapacity = 32),
        MutableSharedFlow(extraBufferCapacity = 32),
    )

    private fun delivered(botId: String) = Result.success(
        BotChatSendResult(
            conversationId = "conv-$botId",
            userMessage = BotChatMessage(
                messageId = "u-$botId",
                conversationId = "conv-$botId",
                seq = 1,
                role = BotChatRole.USER,
                content = "한 번만 보낼 말",
                contentRevision = 1L,
                phase = BotMessagePhase.DONE,
                isFinal = true,
            ),
            assistantMessage = null,
        ),
    )

    @Test
    fun messageDeliveredWhileAnotherBotIsOpenDoesNotReturnAsDraft() = runTest(mainDispatcher) {
        val repo = GatedSendRepository()
        val vm = gatedViewModel(repo)
        vm.attach(sampleBot("bot-a"))
        runCurrent()
        vm.editChatInput("한 번만 보낼 말")
        vm.sendChatMessage("bot-a")
        runCurrent()
        vm.attach(sampleBot("bot-b"))
        vm.editChatInput("다른 봇 초안")
        runCurrent()
        repo.gate.complete(delivered("bot-a"))
        runCurrent()
        assertEquals("다른 봇 초안", vm.composerState.value.input)

        vm.attach(sampleBot("bot-a"))
        runCurrent()
        assertEquals("", vm.composerState.value.input)
        assertFalse(vm.composerState.value.isSending)
        vm.sendChatMessage("bot-a")
        runCurrent()
        assertEquals(listOf("bot-a"), repo.sentBotIds)
        vm.resetConnection()
    }

    @Test
    fun returningToBotDuringDeliveryBlocksSecondSendUntilItSettles() = runTest(mainDispatcher) {
        val repo = GatedSendRepository()
        val vm = gatedViewModel(repo)
        vm.attach(sampleBot("bot-a"))
        runCurrent()
        vm.editChatInput("한 번만 보낼 말")
        vm.sendChatMessage("bot-a")
        runCurrent()
        vm.attach(sampleBot("bot-b"))
        runCurrent()
        assertFalse(vm.composerState.value.isSending)
        vm.attach(sampleBot("bot-a"))
        runCurrent()
        assertTrue(vm.composerState.value.isSending)
        vm.sendChatMessage("bot-a")
        runCurrent()
        assertEquals(listOf("bot-a"), repo.sentBotIds)

        repo.gate.complete(delivered("bot-a"))
        runCurrent()
        assertFalse(vm.composerState.value.isSending)
        assertEquals("", vm.composerState.value.input)
        vm.resetConnection()
    }

    @Test
    fun failedDeliveryWhileAnotherBotIsOpenKeepsDraftForRetry() = runTest(mainDispatcher) {
        val repo = GatedSendRepository()
        val vm = gatedViewModel(repo)
        vm.attach(sampleBot("bot-a"))
        runCurrent()
        vm.editChatInput("한 번만 보낼 말")
        vm.sendChatMessage("bot-a")
        runCurrent()
        vm.attach(sampleBot("bot-b"))
        runCurrent()
        repo.gate.complete(Result.failure(IllegalStateException("전송 오류")))
        runCurrent()
        assertEquals("", vm.composerState.value.input)
        assertEquals(null, vm.composerState.value.errorMessage)

        vm.attach(sampleBot("bot-a"))
        runCurrent()
        assertEquals("한 번만 보낼 말", vm.composerState.value.input)
        assertFalse(vm.composerState.value.isSending)
        vm.resetConnection()
    }

    private fun textAttachment(id: String) = ChatAttachmentDraft(
        id = id,
        name = "$id.txt",
        mimeType = "text/plain",
        dataBase64 = "YQ==",
        sizeBytes = 1L,
    )

    @Test
    fun deliveryWhileAnotherBotIsOpenKeepsTextAndAttachmentAddedAfterSending() = runTest(mainDispatcher) {
        val repo = GatedSendRepository()
        val vm = gatedViewModel(repo)
        vm.attach(sampleBot("bot-a"))
        runCurrent()
        vm.editChatInput("한 번만 보낼 말")
        vm.addChatAttachment(textAttachment("sent"))
        vm.sendChatMessage("bot-a")
        runCurrent()
        vm.editChatInput("이어서 쓴 말")
        vm.addChatAttachment(textAttachment("added"))
        vm.attach(sampleBot("bot-b"))
        runCurrent()
        repo.gate.complete(delivered("bot-a"))
        runCurrent()

        vm.attach(sampleBot("bot-a"))
        runCurrent()
        assertEquals("이어서 쓴 말", vm.composerState.value.input)
        assertEquals(listOf("added"), vm.composerState.value.attachments.map { it.id })
        assertFalse(vm.composerState.value.isSending)
        assertEquals(listOf("bot-a"), repo.sentBotIds)
        vm.resetConnection()
    }

    @Test
    fun attachmentErrorDuringDeliveryDoesNotAllowSecondSend() = runTest(mainDispatcher) {
        val repo = GatedSendRepository()
        val vm = gatedViewModel(repo)
        vm.attach(sampleBot("bot-a"))
        runCurrent()
        vm.editChatInput("한 번만 보낼 말")
        vm.sendChatMessage("bot-a")
        runCurrent()
        vm.reportChatAttachmentError("첨부 오류")
        assertEquals("첨부 오류", vm.composerState.value.errorMessage)
        assertTrue(vm.composerState.value.isSending)
        vm.sendChatMessage("bot-a")
        runCurrent()
        assertEquals(listOf("bot-a"), repo.sentBotIds)
        repo.gate.complete(delivered("bot-a"))
        runCurrent()
        assertFalse(vm.composerState.value.isSending)
        assertEquals("", vm.composerState.value.input)
        vm.resetConnection()
    }

    private class GatedStopRepository(
        private val pendingMessagesByBot: MutableMap<String, List<BotChatMessage>>,
    ) : TestBotChatRepository {
        val stopGates = mutableListOf<CompletableDeferred<Result<Unit>>>()
        val stopCalls = mutableListOf<Pair<String, String>>()

        override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
        override suspend fun loadMessages(botId: String, conversationId: String?) = Result.success(
            BotChatThread(
                conversationId = "conv-$botId",
                messages = pendingMessagesByBot[botId].orEmpty(),
            ),
        )
        override suspend fun sendMessage(
            botId: String,
            prompt: String,
            conversationId: String?,
            selection: ChatModelOption?,
        ) = Result.failure<BotChatSendResult>(UnsupportedOperationException())
        override suspend fun stopConversation(botId: String, conversationId: String): Result<Unit> {
            stopCalls += botId to conversationId
            val gate = CompletableDeferred<Result<Unit>>()
            stopGates += gate
            return gate.await()
        }
    }

    private fun pendingAssistant(botId: String, messageId: String, seq: Int = 2) = BotChatMessage(
        messageId = messageId,
        conversationId = "conv-$botId",
        seq = seq,
        role = BotChatRole.ASSISTANT,
        content = "진행 중",
        contentRevision = 1L,
        phase = BotMessagePhase.PENDING,
        isFinal = false,
    )

    @Test
    fun conversationStopLockSurvivesABAReturnAndDelayedResponseWithoutBotPause() = runTest(mainDispatcher) {
        val messagesByBot = mutableMapOf(
            "bot-a" to listOf(pendingAssistant("bot-a", "m-a-1")),
            "bot-b" to emptyList(),
        )
        val repo = GatedStopRepository(messagesByBot)
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 32)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        var pauseCalls = 0
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(object : BotStreamRepository {
                override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = signals
            }),
            genUi = object : GenUiRepository {
                override suspend fun submit(botId: String, blockId: String, values: Map<String, String>) =
                    Result.failure<GenUiSubmission>(UnsupportedOperationException())
            },
            botChat = repo,
            botBrowser = object : BotBrowserRepository {
                override suspend fun loadScreenshot(botId: String, artifactId: String) =
                    Result.failure<ByteArray>(UnsupportedOperationException())
                override suspend fun resolveWall(botId: String, action: String, runId: String?) = Result.success(Unit)
            },
            botOperations = object : TestBotOperationsRepository {
                override suspend fun loadBotDetail(botId: String) =
                    Result.failure<BotDetailSummary>(UnsupportedOperationException())
                override suspend fun toggleBotPaused(botId: String, paused: Boolean): Result<BotSummary> {
                    pauseCalls += 1
                    return Result.failure(UnsupportedOperationException())
                }
                override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) =
                    Result.failure<BotRoutineSummary>(UnsupportedOperationException())
                override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) =
                    Result.failure<WorkflowRunSummary>(UnsupportedOperationException())
                override suspend fun loadTemplates() =
                    Result.failure<Pair<List<BotTemplateCategory>, List<BotTemplateSummary>>>(UnsupportedOperationException())
                override suspend fun loadConnectors() =
                    Result.failure<List<ConnectorHealthSummary>>(UnsupportedOperationException())
            },
            deskRealtime = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = events
            },
        )

        vm.attach(sampleBot("bot-a"))
        runCurrent()
        val targetA1 = BotStopTarget(botId = "bot-a", conversationId = "conv-bot-a", messageId = "m-a-1")
        assertEquals(targetA1, vm.state.value.activeStopTarget)

        vm.stopConversation(targetA1)
        vm.stopConversation(targetA1)
        runCurrent()
        assertEquals(listOf("bot-a" to "conv-bot-a"), repo.stopCalls)
        assertEquals(BotStopPhase.IN_FLIGHT, vm.state.value.conversationStop?.phase)

        vm.attach(sampleBot("bot-b"))
        runCurrent()
        assertEquals(null, vm.state.value.conversationStop)

        repo.stopGates[0].complete(Result.success(Unit))
        runCurrent()
        assertEquals(null, vm.state.value.conversationStop)

        vm.attach(sampleBot("bot-a"))
        runCurrent()
        assertEquals(targetA1, vm.state.value.activeStopTarget)
        assertEquals(BotStopPhase.REQUESTED, vm.state.value.conversationStop?.phase)

        vm.stopConversation(targetA1)
        runCurrent()
        assertEquals(1, repo.stopCalls.size)

        events.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = "bot-a",
                conversationId = "conv-bot-a",
                messageId = "m-a-1",
                phase = BotMessagePhase.PENDING,
                timestampEpochMs = 10_000L,
                contentRevision = 2L,
                isFinal = true,
            ),
        )
        runCurrent()
        assertEquals(null, vm.state.value.conversationStop)

        messagesByBot["bot-a"] = listOf(
            pendingAssistant("bot-a", "m-a-1").copy(phase = BotMessagePhase.DONE, isFinal = true),
            pendingAssistant("bot-a", "m-a-2", seq = 4),
        )
        vm.refreshHistory("bot-a")
        runCurrent()
        val targetA2 = BotStopTarget(botId = "bot-a", conversationId = "conv-bot-a", messageId = "m-a-2")
        assertEquals(targetA2, vm.state.value.activeStopTarget)
        vm.stopConversation(targetA2)
        runCurrent()
        assertEquals(2, repo.stopCalls.size)
        assertEquals(0, pauseCalls)
        vm.resetConnection()
    }

    @Test
    fun conversationStopFailureAllowsRetryAndResetConnectionIgnoresLateResponse() = runTest(mainDispatcher) {
        val messagesByBot = mutableMapOf(
            "bot-a" to listOf(pendingAssistant("bot-a", "m-a-err")),
        )
        val repo = GatedStopRepository(messagesByBot)
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 32)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        val vm = createViewModel(repo, signals, events)

        vm.attach(sampleBot("bot-a"))
        runCurrent()
        val target = BotStopTarget(botId = "bot-a", conversationId = "conv-bot-a", messageId = "m-a-err")
        vm.stopConversation(target)
        runCurrent()
        assertTrue(BotStopPhase.IN_FLIGHT.isInProgress)
        assertTrue(BotStopPhase.REQUESTED.isInProgress)
        assertFalse(BotStopPhase.UNCONFIRMED.isInProgress)
        repo.stopGates[0].complete(Result.failure(IllegalStateException("중지 실패")))
        runCurrent()

        assertEquals(BotStopPhase.UNCONFIRMED, vm.state.value.conversationStop?.phase)
        assertEquals("중지 실패", vm.state.value.conversationStop?.error)
        vm.stopConversation(target)
        runCurrent()
        assertEquals(2, repo.stopCalls.size)
        assertEquals(BotStopPhase.IN_FLIGHT, vm.state.value.conversationStop?.phase)
        repo.stopGates[1].complete(Result.success(Unit))
        runCurrent()
        assertEquals(BotStopPhase.REQUESTED, vm.state.value.conversationStop?.phase)

        vm.resetConnection()
        vm.attach(sampleBot("bot-a"))
        runCurrent()
        assertEquals(null, vm.state.value.conversationStop)
        vm.stopConversation(target)
        runCurrent()
        assertEquals(3, repo.stopCalls.size)
        vm.resetConnection()
        repo.stopGates[2].complete(Result.failure(IllegalStateException("이전 응답")))
        runCurrent()
        assertEquals(null, vm.state.value.conversationStop)
    }

    @Test
    fun terminalPendingMessageAndUnscopedStreamDoNotArmStopTarget() = runTest(mainDispatcher) {
        val messagesByBot = mutableMapOf(
            "bot-a" to listOf(
                pendingAssistant("bot-a", "m-final-pending").copy(
                    phase = BotMessagePhase.PENDING,
                    isFinal = true,
                ),
            ),
            "bot-b" to emptyList(),
        )
        val repo = GatedStopRepository(messagesByBot)
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 32)
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        val vm = createViewModel(repo, signals, events)

        vm.attach(sampleBot("bot-a"))
        runCurrent()
        assertEquals(null, vm.state.value.activeStopTarget)

        signals.emit(
            AgUiStreamSignal.EventReceived(
                AgUiEvent.TextMessageStart(
                    messageId = "unscoped-stream-msg",
                    role = AgUiRole.ASSISTANT,
                    timestamp = 1_000L,
                ),
            ),
        )
        events.emit(
            DeskRealtimeEvent.BotChatProgress(
                botId = "",
                conversationId = "conv-bot-a",
                messageId = "empty-bot-progress",
                phase = "pass1",
                label = "진행 중",
                heartbeat = false,
                hasOutput = false,
                timestampEpochMs = 2_000L,
            ),
        )
        runCurrent()
        assertEquals(null, vm.state.value.activeStopTarget)

        vm.attach(sampleBot("bot-b"))
        runCurrent()
        vm.attach(sampleBot("bot-a"))
        runCurrent()
        assertEquals(null, vm.state.value.activeStopTarget)
        assertEquals(0, repo.stopCalls.size)
        vm.resetConnection()
    }

    @Test
    fun botLiveUsesPersonalEventsSilencesPostDisconnectPollResetsSameBotFlagAndSilencesStoppedReply() = runTest(mainDispatcher) {
        val messagesByBot = mutableMapOf(
            "bot-a" to listOf(
                BotChatMessage(
                    messageId = "m0",
                    conversationId = "conv-bot-a",
                    seq = 1,
                    role = BotChatRole.ASSISTANT,
                    content = "기존 답",
                    phase = BotMessagePhase.DONE,
                    isFinal = true,
                ),
            ),
        )
        var loadCalls = 0
        var gateNextLoad: CompletableDeferred<Unit>? = null
        val stopGate = CompletableDeferred<Result<Unit>>()
        val repo = object : TestBotChatRepository {
            override suspend fun loadModels(botId: String) = Result.success(emptyList<ChatModelOption>())
            override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> {
                loadCalls += 1
                gateNextLoad?.await()
                return Result.success(
                    BotChatThread(
                        conversationId = "conv-bot-a",
                        messages = messagesByBot[botId].orEmpty(),
                    ),
                )
            }
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
            override suspend fun stopConversation(botId: String, conversationId: String): Result<Unit> = stopGate.await()
            override suspend fun loadMcpInstalls() = Result.success(emptyList<com.agentflow.mobile.core.model.McpInstallSummary>())
            override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
                Result.success(emptyList<com.agentflow.mobile.core.model.McpPreviewServer>())
            override suspend fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) =
                Result.failure<com.agentflow.mobile.core.model.McpInstallSummary>(UnsupportedOperationException())
        }
        val signals = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 32)
        val personalEvents = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        var plainEventsSubscribed = false
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(object : BotStreamRepository {
                override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = signals
            }),
            genUi = object : GenUiRepository {
                override suspend fun submit(botId: String, blockId: String, values: Map<String, String>) =
                    Result.failure<GenUiSubmission>(UnsupportedOperationException())
            },
            botChat = repo,
            botBrowser = object : BotBrowserRepository {
                override suspend fun loadScreenshot(botId: String, artifactId: String) =
                    Result.failure<ByteArray>(UnsupportedOperationException())
                override suspend fun resolveWall(botId: String, action: String, runId: String?) = Result.success(Unit)
            },
            botOperations = object : TestBotOperationsRepository {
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
            },
            deskRealtime = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> {
                    plainEventsSubscribed = true
                    return kotlinx.coroutines.flow.emptyFlow()
                }
                override fun observePersonalEvents(): Flow<DeskRealtimeEvent> = personalEvents
            },
        )
        val reader = com.agentflow.mobile.ui.FinishedAnswers()
        fun feed() = vm.state.value.let {
            reader.next(
                loaded = it.bot?.botId == "bot-a" && !it.isLoadingHistory,
                loadEpoch = it.historyEpoch,
                stopped = it.conversationStop?.phase?.isInProgress == true,
                answers = com.agentflow.mobile.ui.botAnswers(it.chatMessages),
            )
        }

        assertEquals(emptyList<Any>(), feed())
        vm.attach(sampleBot("bot-a"))
        runCurrent()
        assertFalse(plainEventsSubscribed)
        assertEquals(1, loadCalls)
        assertEquals(emptyList<Any>(), feed())

        val initialEpoch = vm.state.value.historyEpoch
        personalEvents.emit(DeskRealtimeEvent.Reconnected("ws_connected", 1_000L))
        runCurrent()
        assertEquals(1, loadCalls)
        assertEquals(initialEpoch, vm.state.value.historyEpoch)

        personalEvents.emit(DeskRealtimeEvent.Disconnected("ws_closed", 2_000L))
        runCurrent()
        messagesByBot["bot-a"] = messagesByBot["bot-a"].orEmpty() + BotChatMessage(
            messageId = "m-offline",
            conversationId = "conv-bot-a",
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "단절 중 폴링 답",
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        vm.refreshHistory("bot-a")
        runCurrent()
        assertEquals(initialEpoch + 1, vm.state.value.historyEpoch)
        assertEquals(emptyList<Any>(), feed())

        vm.setVisible("bot-a", false)
        vm.setVisible("bot-a", true)
        runCurrent()
        val afterReenterEpoch = vm.state.value.historyEpoch
        assertEquals(emptyList<Any>(), feed())
        personalEvents.emit(DeskRealtimeEvent.Reconnected("ws_connected", 3_000L))
        runCurrent()
        assertEquals(afterReenterEpoch, vm.state.value.historyEpoch)

        val pendingStopMsg = pendingAssistant("bot-a", "m-stop", seq = 3)
        messagesByBot["bot-a"] = messagesByBot["bot-a"].orEmpty() + pendingStopMsg
        vm.refreshHistory("bot-a")
        runCurrent()
        val target = BotStopTarget("bot-a", "conv-bot-a", "m-stop")
        vm.stopConversation(target)
        runCurrent()
        assertEquals(emptyList<Any>(), feed())

        val delayedReply = CompletableDeferred<Unit>()
        gateNextLoad = delayedReply
        messagesByBot["bot-a"] = messagesByBot["bot-a"].orEmpty().dropLast(1) + pendingStopMsg.copy(
            content = "중지된 봇 답",
            phase = BotMessagePhase.DONE,
            isFinal = true,
            contentRevision = 2L,
        )
        personalEvents.emit(
            DeskRealtimeEvent.BotChatMessageTerminal(
                botId = "bot-a",
                conversationId = "conv-bot-a",
                messageId = "m-stop",
                phase = BotMessagePhase.DONE,
                timestampEpochMs = 4_000L,
                contentRevision = 2L,
                isFinal = true,
            ),
        )
        runCurrent()
        assertEquals(null, vm.state.value.conversationStop)
        assertEquals(emptyList<Any>(), feed())

        gateNextLoad = null
        delayedReply.complete(Unit)
        runCurrent()
        assertEquals(emptyList<Any>(), feed())

        messagesByBot["bot-a"] = messagesByBot["bot-a"].orEmpty() + BotChatMessage(
            messageId = "m-next",
            conversationId = "conv-bot-a",
            seq = 4,
            role = BotChatRole.ASSISTANT,
            content = "다음 봇 답",
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        vm.refreshHistory("bot-a")
        runCurrent()
        assertEquals(listOf("다음 봇 답"), feed().map { it.markdown })
        stopGate.complete(Result.success(Unit))
        vm.resetConnection()
    }
}
