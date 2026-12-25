package com.agentflow.mobile

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotAutomationSummary
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotIntegrationSummary
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.IntegrationAuthKind
import com.agentflow.mobile.core.model.McpPreviewServer
import com.agentflow.mobile.core.model.McpPreviewStatus
import com.agentflow.mobile.core.model.ResumableSession
import com.agentflow.mobile.core.model.ResumeRecoveryResult
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.SessionRecoveryRepository
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.SessionRecoveryViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class WaveBViewModelsAndUiHelpersTest {
    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun sessionRecoveryViewModelLoadsAndResumesSessions() = runTest(mainDispatcher) {
        val session = ResumableSession(id = "s-1", projectId = "p-1", title = "작업 이어하기", status = "interrupted")
        val repo = object : SessionRecoveryRepository {
            override suspend fun loadResumableSessions() = Result.success(listOf(session))
            override suspend fun resumeSession(sessionId: String) =
                Result.success(ResumeRecoveryResult(ok = true, sessionId = sessionId, alreadyQueued = false, turnId = "t-1"))
        }
        val vm = SessionRecoveryViewModel(repo)
        vm.load()
        runCurrent()
        assertEquals(1, vm.state.value.sessions.size)

        vm.resume("s-1")
        runCurrent()
        assertTrue(vm.state.value.sessions.isEmpty())
        assertEquals("중단된 대화를 다시 시작했습니다", vm.messages.first())
    }

    @Test
    fun botLiveViewModelLoadsMcpPreviewIntegrationsAndAutomations() = runTest(mainDispatcher) {
        val bot = BotSummary(
            botId = "bot-1",
            slug = "bot-1",
            displayName = "개발 봇",
            role = "worker",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
        )
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) =
                Result.success(BotChatThread())
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
            override suspend fun loadMcpPreview(projectId: String?, botId: String?) =
                Result.success(
                    listOf(
                        McpPreviewServer(
                            id = "mcp-1",
                            name = "GitHub",
                            transport = "streamable-http",
                            status = McpPreviewStatus.CONNECT_ON_SEND,
                        ),
                    ),
                )
        }
        val detail = BotDetailSummary(
            bot = bot,
            integrations = persistentListOf(
                BotIntegrationSummary(
                    id = "mcp-linear",
                    displayName = "Linear MCP",
                    kind = "mcp",
                    authKind = IntegrationAuthKind.HEADER_OR_KEY,
                    transportLabel = "streamable-http",
                    state = ExternalConnectorState.CONNECTED,
                    isMcp = true,
                ),
            ),
            automations = persistentListOf(
                BotAutomationSummary(
                    id = "auto-1",
                    name = "일일 보고",
                    enabled = true,
                    triggerSummary = "0 9 * * *",
                    botId = "bot-1",
                ),
            ),
        )
        val opsRepo = object : TestBotOperationsRepository {
            override suspend fun loadBotDetail(botId: String) = Result.success(detail)
            override suspend fun toggleBotPaused(botId: String, paused: Boolean) = Result.success(bot)
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) =
                Result.failure<BotRoutineSummary>(UnsupportedOperationException())
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) =
                Result.failure<WorkflowRunSummary>(UnsupportedOperationException())
            override suspend fun loadTemplates() =
                Result.success(emptyList<BotTemplateCategory>() to emptyList<BotTemplateSummary>())
            override suspend fun loadConnectors() = Result.success(emptyList<ConnectorHealthSummary>())
        }
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> =
                flowOf(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        }
        val genUiRepo = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>) =
                Result.failure<GenUiSubmission>(UnsupportedOperationException())
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
            botChat = chatRepo,
            botBrowser = object : com.agentflow.mobile.domain.repository.BotBrowserRepository {
                override suspend fun loadScreenshot(botId: String, artifactId: String) =
                    Result.failure<ByteArray>(UnsupportedOperationException())
                override suspend fun resolveWall(botId: String, action: String, runId: String?) =
                    Result.failure<Unit>(UnsupportedOperationException())
            },
            botOperations = opsRepo,
            deskRealtime = UnusedDeskRealtimeRepository,
        )

        vm.attach(bot)
        runCurrent()

        assertEquals(1, vm.state.value.mcpPreviewServers.size)
        assertEquals("전송 시 연결", vm.state.value.mcpPreviewServers[0].status.labelKo)
        assertEquals(1, vm.state.value.integrations.size)
        assertEquals(IntegrationAuthKind.HEADER_OR_KEY, vm.state.value.integrations[0].authKind)
        assertEquals(1, vm.state.value.automations.size)
        assertEquals("auto-1", vm.state.value.automations[0].id)
    }
}
