package com.agentflow.mobile

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotBrowserCapabilityState
import com.agentflow.mobile.core.model.BotBrowserWallAlert
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.WorkflowHandoffSummary
import com.agentflow.mobile.core.model.WorkflowRunStatus
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.viewmodel.BotCatalogViewModel
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.ConnectorsViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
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
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class BotParityViewModelsAndContractTest {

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
    fun botCatalogDestinationSerializesAndCatalogFiltersByCategory() = runTest(mainDispatcher) {
        val encoded = Json.encodeToString(AppDestination.serializer(), AppDestination.BotCatalog)
        assertEquals(AppDestination.BotCatalog, Json.decodeFromString(AppDestination.serializer(), encoded))

        val templates = (1..35).map { idx ->
            BotTemplateSummary(
                templateId = "tpl-$idx",
                packId = "pack-$idx",
                packVersion = 1,
                galleryCategory = if (idx <= 20) "coding" else "personal_assistant",
                titleKo = "템플릿 $idx",
                summaryKo = "요약 $idx",
                source = "builtin",
            )
        }
        val categories = listOf(
            BotTemplateCategory("all", "전체"),
            BotTemplateCategory("coding", "개발·코드"),
            BotTemplateCategory("personal_assistant", "개인 비서·채널"),
        )
        val ops = object : FakeBotOperationsRepo() {
            override suspend fun loadTemplates(): Result<Pair<List<BotTemplateCategory>, List<BotTemplateSummary>>> =
                Result.success(categories to templates)
        }

        val vm = BotCatalogViewModel(ops)
        vm.load()
        runCurrent()
        assertEquals(35, vm.state.value.templates.size)
        assertEquals(35, vm.state.value.filteredTemplates.size)

        vm.selectCategory("personal_assistant")
        assertEquals(15, vm.state.value.filteredTemplates.size)
        assertTrue(vm.state.value.filteredTemplates.all { it.galleryCategory == "personal_assistant" })
    }

    @Test
    fun botLiveViewModelHandlesRoutineWorkflowHandoffBotPauseAndBrowserWall() = runTest(mainDispatcher) {
        val bot = BotSummary(
            botId = "bot-1",
            slug = "bot-1",
            displayName = "업무 봇",
            role = "worker",
            cardState = CardState.WORKING,
            characterState = BotCharacterState.WORKING,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
            activeRunId = "run-1",
        )
        val detail = BotDetailSummary(
            bot = bot,
            browserCapability = BotBrowserCapabilityState(readEnabled = true, interactEnabled = false),
            routines = persistentListOf(
                BotRoutineSummary(routineId = "rt-1", botId = "bot-1", title = "아침 요약", paused = false),
            ),
            workflows = persistentListOf(
                WorkflowRunSummary(
                    workflowRunId = "wfr-1",
                    workflowId = "wf-1",
                    botId = "bot-1",
                    name = "보고서 작성",
                    status = WorkflowRunStatus.WAITING_HANDOFF,
                    stepCount = 3,
                    completedSteps = 1,
                    currentStepIndex = 1,
                    pendingHandoff = WorkflowHandoffSummary(
                        handoffId = "ho-1",
                        workflowRunId = "wfr-1",
                        stepIndex = 1,
                        kind = "ask_owner",
                        state = "dispatched",
                        questionOrGoal = "초안을 발송할까요?",
                    ),
                ),
            ),
        )
        val ops = object : FakeBotOperationsRepo() {
            override suspend fun loadBotDetail(botId: String): Result<BotDetailSummary> = Result.success(detail)
            override suspend fun toggleBotPaused(botId: String, paused: Boolean): Result<BotSummary> =
                Result.success(bot.copy(cardState = if (paused) CardState.PAUSED else CardState.WORKING, stateRaw = if (paused) "paused" else "active"))
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean): Result<BotRoutineSummary> =
                Result.success(detail.routines[0].copy(paused = paused, state = if (paused) "paused" else "enabled"))
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?): Result<WorkflowRunSummary> =
                Result.success(detail.workflows[0].copy(status = WorkflowRunStatus.RUNNING, completedSteps = 2, pendingHandoff = null))
        }
        val resolvedWalls = mutableListOf<Pair<String, String?>>()
        val browser = object : BotBrowserRepository {
            override suspend fun loadScreenshot(botId: String, artifactId: String): Result<ByteArray> =
                Result.success(byteArrayOf(1, 2, 3))
            override suspend fun resolveWall(botId: String, action: String, runId: String?): Result<Unit> {
                resolvedWalls += action to runId
                return Result.success(Unit)
            }
        }
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> =
                flowOf(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) =
                Result.success(com.agentflow.mobile.core.model.BotChatThread())
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.failure<com.agentflow.mobile.core.model.BotChatSendResult>(UnsupportedOperationException())
        }
        val genUiRepo = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>) =
                Result.failure<GenUiSubmission>(UnsupportedOperationException())
        }

        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
            botChat = chatRepo,
            botBrowser = browser,
            botOperations = ops,
            deskRealtime = UnusedDeskRealtimeRepository,
        )
        vm.attach(bot)
        runCurrent()

        assertTrue(vm.state.value.browserCapability.readEnabled)
        assertEquals(1, vm.state.value.routines.size)
        assertEquals(1, vm.state.value.workflows.size)

        vm.toggleRoutinePaused("bot-1", "rt-1", true)
        runCurrent()
        assertTrue(vm.state.value.routines[0].paused)

        vm.resolveWorkflowHandoff("wfr-1", "ho-1", approved = true)
        runCurrent()
        assertEquals(WorkflowRunStatus.RUNNING, vm.state.value.workflows[0].status)

        vm.toggleBotPaused("bot-1", true)
        runCurrent()
        assertTrue(vm.state.value.bot!!.isPaused)

        vm.resolveBrowserWall("bot-1", "finish", "run-1", "wall-key-1")
        runCurrent()
        assertTrue("wall-key-1" in vm.state.value.dismissedWallKeys)
        vm.resolveBrowserWall("bot-1", "abort", "run-2", "wall-key-2")
        runCurrent()
        assertTrue("wall-key-2" in vm.state.value.dismissedWallKeys)
        val said = mutableListOf<String>()
        backgroundScope.launch { vm.messages.collect { said += it } }
        runCurrent()
        assertEquals(listOf("브라우저 작업을 마무리했습니다", "브라우저 작업을 그만뒀어요"), said.takeLast(2))
        assertEquals(listOf("finish" to "run-1", "abort" to "run-2"), resolvedWalls)
    }

    @Test
    fun connectorsViewModelLoadsReadOnlyHealthAndNewCopyHasZeroForbiddenJargon() = runTest(mainDispatcher) {
        val ops = object : FakeBotOperationsRepo() {
            override suspend fun loadConnectors(): Result<List<ConnectorHealthSummary>> = Result.success(
                listOf(
                    ConnectorHealthSummary(
                        id = "slack-1",
                        kind = ExternalConnectorKind.SLACK,
                        label = "팀 슬랙",
                        transportMode = "socket",
                        state = ExternalConnectorState.CONNECTED,
                        hasCredentials = true,
                    ),
                ),
            )
        }
        val vm = ConnectorsViewModel(ops)
        vm.load()
        runCurrent()
        assertEquals(1, vm.state.value.connectors.size)
        assertEquals("연결됨", vm.state.value.connectors[0].state.labelKo)

        val copySamples = listOf(
            BotBrowserWallAlert.HEADLINE_KO,
            BotBrowserWallAlert.FINISH_LABEL_KO,
            BotBrowserWallAlert.ABORT_LABEL_KO,
            BotBrowserWallAlert.LATER_LABEL_KO,
            "데스크톱에서 설치할 수 있습니다",
            "스케줄 추가·수정은 데스크톱에서만",
            "연결 추가·수정은 데스크톱에서만",
            "이 봇 멈추기",
            "다시 켜기",
            "전체 봇 멈춤",
            "승인",
            "거절",
            "확인 필요",
        )
        val forbidden = listOf(
            Regex("\\bL[0-3]\\b"),
            Regex("\\baf\\b", RegexOption.IGNORE_CASE),
            Regex("\\bSSRF\\b", RegexOption.IGNORE_CASE),
            Regex("\\btaint\\b", RegexOption.IGNORE_CASE),
            Regex("E-Stop", RegexOption.IGNORE_CASE),
            Regex("비상\\s*정지"),
        )
        copySamples.forEach { sample ->
            forbidden.forEach { rx ->
                assertFalse("Forbidden token ${rx.pattern} found in '$sample'", rx.containsMatchIn(sample))
            }
        }
    }

    private open class FakeBotOperationsRepo : TestBotOperationsRepository {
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
