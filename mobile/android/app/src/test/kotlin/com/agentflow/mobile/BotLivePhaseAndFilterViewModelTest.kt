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
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.test.StandardTestDispatcher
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
        botOperations = object : BotOperationsRepository {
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
        val repo = object : BotChatRepository {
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
}
