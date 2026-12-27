package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SubagentItem
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.core.model.SubagentStopErrorKind
import com.agentflow.mobile.core.model.SubagentStopException
import com.agentflow.mobile.core.model.SubagentStopOutcomeStatus
import com.agentflow.mobile.core.model.SubagentStopResult
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.subagent.SubagentUiState
import java.io.IOException
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.FinishedAnswers
import com.agentflow.mobile.ui.projectAnswers
import com.agentflow.mobile.viewmodel.ProjectSessionSubagentActions
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ProjectSessionSubagentViewModelAndUiTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private class FakeHostRepo(scope: String) : HostConnectionRepository {
        private val host = HostProfile(
            id = "h1",
            displayName = "Desk",
            baseUrl = "https://desk.tailnet.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            environmentId = "env-1",
            scope = scope,
            isActive = true,
            pairedAtEpochMs = 100L,
        )
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(host))
        override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(host)
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String): HostProfile = host
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(host)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "tok"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private class FakeRealtimeRepo : DeskRealtimeRepository {
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        override fun observeEvents(): Flow<DeskRealtimeEvent> = events
        override fun observeSessionEvents(): Flow<DeskRealtimeEvent> = events
    }

    @Test
    fun answersFromEveryProviderAreReadTheSameWay() = runTest(testDispatcher) {
        for (provider in listOf("claude", "codex", "agy", "local-llm")) {
            var messages = persistentListOf(ProjectSessionMessage("q", BotChatRole.USER, "정리해 줘"))
            val repo = object : TestProjectSessionRepository {
                override suspend fun sendMessage(sessionId: String, text: String, selection: com.agentflow.mobile.core.model.ChatModelOption?) =
                    Result.success("queued")

                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(
                            sessionId = sessionId, projectId = "proj-1", title = "대화", status = "idle", provider = provider,
                        ),
                        messages = messages,
                    ),
                )
            }
            val vm = ProjectSessionViewModel(
                repository = repo,
                realtimeRepository = FakeRealtimeRepo(),
                hostRepository = FakeHostRepo(MobileScope.MOBILE_STANDARD.wire),
            )
            val answers = FinishedAnswers()
            fun next() = vm.state.value.let {
                answers.next(!it.isLoading, it.historyEpoch, false, projectAnswers(it.messages))
            }
            assertEquals(provider, emptyList<Any>(), next())
            vm.openSession("sess-1", "proj")
            runCurrent()
            assertEquals(provider, emptyList<Any>(), next())

            messages = messages.add(ProjectSessionMessage("a", BotChatRole.ASSISTANT, "새 답"))
            vm.refresh()
            runCurrent()
            assertEquals(provider, listOf("새 답"), next().map { it.markdown })
            vm.closeSession("sess-1")
        }
    }

    @Test
    fun repeatedDisconnectsCountAsOneBreakSoAnswersFinishedMeanwhileAreStillNew() = runTest(testDispatcher) {
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(sessionId = sessionId, projectId = "proj-1", title = "대화", status = "running"),
                ),
            )
            override suspend fun sendMessage(sessionId: String, text: String, selection: com.agentflow.mobile.core.model.ChatModelOption?) =
                Result.success("queued")
        }
        val rt = FakeRealtimeRepo()
        val vm = ProjectSessionViewModel(
            repository = repo,
            realtimeRepository = rt,
            hostRepository = FakeHostRepo(MobileScope.MOBILE_STANDARD.wire),
        )
        vm.openSession("sess-1", "proj")
        runCurrent()
        val opened = vm.state.value.historyEpoch

        val seen = List(3) {
            rt.events.emit(DeskRealtimeEvent.Disconnected("ws_failure", 1_000L))
            runCurrent()
            vm.refresh()
            runCurrent()
            vm.state.value.historyEpoch
        }

        assertEquals(List(3) { opened + 1 }, seen)
        vm.closeSession("sess-1")
    }

    @Test
    fun interruptTurnBumpsEpochSoDelayedStoppedAnswerIsNotReadAloud() = runTest(testDispatcher) {
        val q1 = ProjectSessionMessage("q1", BotChatRole.USER, "작업해 줘")
        val stoppedAnswer = ProjectSessionMessage("a1", BotChatRole.ASSISTANT, "중단된 답")
        val nextAnswer = ProjectSessionMessage("a2", BotChatRole.ASSISTANT, "다음 답")
        var messages = persistentListOf(q1)
        var status = "running"
        val interruptGate = CompletableDeferred<Result<String>>()
        val delayedReloadGate = CompletableDeferred<Unit>()
        var loadCount = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loadCount += 1
                if (loadCount == 2) delayedReloadGate.await()
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(sessionId = sessionId, projectId = "proj-1", title = "대화", status = status),
                        messages = messages,
                    ),
                )
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: com.agentflow.mobile.core.model.ChatModelOption?) =
                Result.success("queued")

            override suspend fun interruptSession(sessionId: String): Result<String> = interruptGate.await()
        }
        val vm = ProjectSessionViewModel(
            repository = repo,
            realtimeRepository = FakeRealtimeRepo(),
            hostRepository = FakeHostRepo(MobileScope.MOBILE_STANDARD.wire),
        )
        val answers = FinishedAnswers()
        fun feed() = vm.state.value.let {
            answers.next(!it.isLoading, it.historyEpoch, it.isInterrupting, projectAnswers(it.messages))
        }

        assertEquals(emptyList<Any>(), feed())
        vm.openSession("sess-1", "proj")
        runCurrent()
        assertEquals(emptyList<Any>(), feed())

        vm.interruptTurn("sess-1")
        runCurrent()
        assertTrue(vm.state.value.isInterrupting)
        assertEquals(emptyList<Any>(), feed())

        status = "idle"
        messages = persistentListOf(q1, stoppedAnswer)
        interruptGate.complete(Result.success("interrupted"))
        runCurrent()
        assertEquals(false, vm.state.value.isInterrupting)
        assertEquals(emptyList<Any>(), feed())

        delayedReloadGate.complete(Unit)
        runCurrent()
        assertEquals(emptyList<Any>(), feed())

        messages = persistentListOf(q1, stoppedAnswer, nextAnswer)
        vm.refresh()
        runCurrent()
        assertEquals(listOf("다음 답"), feed().map { it.markdown })
        vm.closeSession("sess-1")
    }

    @Test
    fun viewModelClearsControlIdsOnDisconnectAndStopsOnlyTargetChild() = runTest(testDispatcher) {
        val child1 = SubagentItem(
            itemId = "sub-1",
            sessionId = "sess-1",
            childThreadId = "c1",
            title = "자식 1",
            status = SubagentStatus.IN_PROGRESS,
            controllable = true,
            controlId = "ctrl-1",
        )
        val child2 = SubagentItem(
            itemId = "sub-2",
            sessionId = "sess-1",
            childThreadId = "c2",
            title = "자식 2",
            status = SubagentStatus.IN_PROGRESS,
            controllable = true,
            controlId = "ctrl-2",
        )
        val stopCalls = mutableListOf<Pair<String, String>>()
        var snapshotSubagents = persistentListOf(child1, child2)
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(sessionId = sessionId, projectId = "proj-1", title = "부모", status = "running"),
                    subagents = snapshotSubagents,
                ),
            )
            override suspend fun sendMessage(sessionId: String, text: String, selection: com.agentflow.mobile.core.model.ChatModelOption?) =
                Result.success("queued")
            override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String): Result<SubagentStopResult> {
                stopCalls += itemId to controlId
                return Result.success(SubagentStopResult(SubagentStopOutcomeStatus.REQUESTED))
            }
        }
        val rt = FakeRealtimeRepo()
        val vm = ProjectSessionViewModel(
            repository = repo,
            realtimeRepository = rt,
            hostRepository = FakeHostRepo(MobileScope.MOBILE_STANDARD.wire),
        )

        vm.openSession("sess-1", "proj")
        runCurrent()
        assertEquals(2, vm.state.value.subagents.items.size)
        assertEquals("ctrl-1", vm.state.value.subagents.items[0].controlId)

        vm.stopSubagent("sub-1")
        runCurrent()
        assertEquals(listOf("sub-1" to "ctrl-1"), stopCalls)
        assertTrue("sub-1" in vm.state.value.subagents.stopRequestedItemIds)
        assertNull(vm.state.value.subagents.items.first { it.itemId == "sub-1" }.controlId)
        assertEquals("ctrl-2", vm.state.value.subagents.items.first { it.itemId == "sub-2" }.controlId)

        rt.events.emit(DeskRealtimeEvent.Disconnected("ws_closed", 1_000L))
        runCurrent()
        assertNull(vm.state.value.subagents.items.first { it.itemId == "sub-2" }.controlId)

        snapshotSubagents = persistentListOf(
            child1.copy(status = SubagentStatus.CANCELLED, controllable = false, controlId = null),
            child2.copy(controlId = "ctrl-2-fresh"),
        )
        rt.events.emit(DeskRealtimeEvent.Reconnected("ws_reconnected", 2_000L))
        runCurrent()
        assertEquals(SubagentStatus.CANCELLED, vm.state.value.subagents.items.first { it.itemId == "sub-1" }.status)
        assertEquals("ctrl-2-fresh", vm.state.value.subagents.items.first { it.itemId == "sub-2" }.controlId)
        vm.closeSession("sess-1")
    }

    @Test
    fun viewModelRefusesStopInReadonlyAndRefreshesOn409Stale() = runTest(testDispatcher) {
        var stopCalls = 0
        var loadCalls = 0
        val child1 = SubagentItem(
            itemId = "sub-1",
            sessionId = "sess-1",
            childThreadId = "c1",
            title = "자식 1",
            status = SubagentStatus.IN_PROGRESS,
            controllable = true,
            controlId = "ctrl-1",
        )
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loadCalls += 1
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(sessionId = sessionId, projectId = "proj-1", title = "부모", status = "running"),
                        subagents = persistentListOf(child1),
                    ),
                )
            }
            override suspend fun sendMessage(sessionId: String, text: String, selection: com.agentflow.mobile.core.model.ChatModelOption?) =
                Result.success("queued")
            override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String): Result<SubagentStopResult> {
                stopCalls += 1
                return Result.failure(SubagentStopException(SubagentStopErrorKind.STALE, 409, "subagent_stale", "stale"))
            }
        }
        val readonlyVm = ProjectSessionViewModel(
            repository = repo,
            hostRepository = FakeHostRepo(MobileScope.MOBILE_READONLY.wire),
        )
        readonlyVm.openSession("sess-1", "proj")
        runCurrent()
        readonlyVm.stopSubagent("sub-1")
        runCurrent()
        assertEquals(0, stopCalls)
        readonlyVm.closeSession("sess-1")

        val ownerVm = ProjectSessionViewModel(
            repository = repo,
            hostRepository = FakeHostRepo(MobileScope.MOBILE_STANDARD.wire),
        )
        ownerVm.openSession("sess-1", "proj")
        runCurrent()
        val loadsBeforeStop = loadCalls
        ownerVm.stopSubagent("sub-1")
        runCurrent()
        assertEquals(1, stopCalls)
        assertTrue(loadCalls > loadsBeforeStop)
        assertNull(ownerVm.state.value.subagents.items.single().controlId)
        ownerVm.closeSession("sess-1")
    }

    @Test
    fun uiShowsStopButtonOnlyForWritableControllableLiveSubagent() {
        var clickedItemId: String? = null
        val controllableChild = SubagentItem(
            itemId = "sub-ctrl",
            sessionId = "sess-1",
            childThreadId = "c1",
            title = "제어 가능 자식",
            status = SubagentStatus.IN_PROGRESS,
            controllable = true,
            controlId = "ctrl-1",
        )
        val observeChild = SubagentItem(
            itemId = "sub-obs",
            sessionId = "sess-1",
            childThreadId = "c2",
            title = "관찰 전용 자식",
            status = SubagentStatus.IN_PROGRESS,
            controllable = false,
            controlId = null,
        )
        val uiState = ProjectSessionUiState(
            sessionId = "sess-1",
            session = ProjectSessionSummary(sessionId = "sess-1", projectId = "proj-1", title = "부모", status = "running"),
            subagents = SubagentUiState(items = persistentListOf(controllableChild, observeChild)),
        )
        composeRule.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = uiState,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    subagentActions = ProjectSessionSubagentActions(onStopSubagent = { clickedItemId = it }),
                )
            }
        }
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("project_subagents_section"))
        composeRule.onNodeWithTag("subagent_stop_btn_sub-ctrl").performScrollTo().assertIsDisplayed().performClick()
        assertEquals("sub-ctrl", clickedItemId)
        assertEquals(0, composeRule.onAllNodesWithTag("subagent_stop_btn_sub-obs").fetchSemanticsNodes().size)
        composeRule.onNodeWithTag("subagent_observe_only_sub-obs").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun uiHidesStopButtonInReadonlyScopeFailClosed() {
        val controllableChild = SubagentItem(
            itemId = "sub-ctrl",
            sessionId = "sess-1",
            childThreadId = "c1",
            title = "제어 가능 자식",
            status = SubagentStatus.IN_PROGRESS,
            controllable = true,
            controlId = "ctrl-1",
        )
        val uiState = ProjectSessionUiState(
            sessionId = "sess-1",
            session = ProjectSessionSummary(sessionId = "sess-1", projectId = "proj-1", title = "부모", status = "running"),
            subagents = SubagentUiState(items = persistentListOf(controllableChild)),
        )
        composeRule.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = uiState,
                    scope = MobileScope.MOBILE_READONLY.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("project_subagents_section"))
        assertEquals(0, composeRule.onAllNodesWithTag("subagent_stop_btn_sub-ctrl").fetchSemanticsNodes().size)
        composeRule.onNodeWithTag("subagent_observe_only_sub-ctrl").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun viewModelHandlesUnknown202UnauthorizedOfflineHideAndSessionSwitch() = runTest(testDispatcher) {
        val child1 = SubagentItem(
            itemId = "sub-1",
            sessionId = "sess-1",
            childThreadId = "c1",
            title = "자식 1",
            status = SubagentStatus.IN_PROGRESS,
            controllable = true,
            controlId = "ctrl-1",
        )
        var nextLoad: (String) -> Result<ProjectSessionDetail> = { sid ->
            Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(sessionId = sid, projectId = "proj-1", title = "부모", status = "running"),
                    subagents = if (sid == "sess-1") persistentListOf(child1) else persistentListOf(),
                ),
            )
        }
        var nextStop: () -> Result<SubagentStopResult> = {
            Result.success(SubagentStopResult(SubagentStopOutcomeStatus.UNKNOWN))
        }
        var stopCalls = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = nextLoad(sessionId)
            override suspend fun sendMessage(sessionId: String, text: String, selection: com.agentflow.mobile.core.model.ChatModelOption?) =
                Result.success("queued")
            override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String): Result<SubagentStopResult> {
                stopCalls += 1
                return nextStop()
            }
        }
        val hostRepo = FakeHostRepo(MobileScope.MOBILE_STANDARD.wire)
        val expiry = SessionExpiry()
        val vm = ProjectSessionViewModel(
            repository = repo,
            hostRepository = hostRepo,
            sessionExpiry = expiry,
        )

        vm.openSession("sess-1", "proj")
        runCurrent()
        vm.stopSubagent("sub-1")
        runCurrent()
        assertEquals(1, stopCalls)
        assertTrue("sub-1" in vm.state.value.subagents.stopUnknownItemIds)
        assertNull(vm.state.value.subagents.items.single().controlId)

        vm.openSession("sess-2", "proj")
        runCurrent()
        assertTrue(vm.state.value.subagents.items.isEmpty())

        vm.openSession("sess-1", "proj")
        runCurrent()
        assertEquals("ctrl-1", vm.state.value.subagents.items.single().controlId)

        vm.setVisible("sess-1", false)
        assertNull(vm.state.value.subagents.items.single().controlId)

        vm.openSession("sess-1", "proj")
        runCurrent()
        nextLoad = { Result.failure(IOException("network lost")) }
        vm.refresh()
        runCurrent()
        assertNull(vm.state.value.subagents.items.single().controlId)

        nextLoad = { sid ->
            Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(sessionId = sid, projectId = "proj-1", title = "부모", status = "running"),
                    subagents = persistentListOf(child1.copy(controlId = "ctrl-2")),
                ),
            )
        }
        vm.refresh()
        runCurrent()
        nextStop = { Result.failure(UnauthorizedSessionException()) }
        vm.stopSubagent("sub-1")
        runCurrent()
        assertTrue(expiry.isExpired(hostRepo.activeProfile.value!!))
        assertNull(vm.state.value.subagents.items.single().controlId)
        vm.closeSession("sess-1")
    }

    @Test
    fun viewModelRefetchesSnapshotOnNewHelloConnectionIdAndClearsOnResetConnection() = runTest(testDispatcher) {
        var loadCalls = 0
        val observeOnlyChild = SubagentItem(
            itemId = "sub-1",
            sessionId = "sess-1",
            childThreadId = "c1",
            title = "자식 1",
            status = SubagentStatus.IN_PROGRESS,
            controllable = false,
            controlId = null,
        )
        val boundChild = observeOnlyChild.copy(
            controllable = true,
            controlId = "ctrl-bound-1",
        )
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loadCalls += 1
                val subagents = if (loadCalls <= 2) persistentListOf(observeOnlyChild) else persistentListOf(boundChild)
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(sessionId = sessionId, projectId = "proj-1", title = "부모", status = "running"),
                        subagents = subagents,
                    ),
                )
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: com.agentflow.mobile.core.model.ChatModelOption?) =
                Result.success("queued")
        }
        val rt = FakeRealtimeRepo()
        val vm = ProjectSessionViewModel(
            repository = repo,
            realtimeRepository = rt,
            hostRepository = FakeHostRepo(MobileScope.MOBILE_STANDARD.wire),
        )

        try {
            vm.openSession("sess-1", "proj")
            runCurrent()
            assertEquals(1, loadCalls)
            assertNull(vm.state.value.subagents.items.single().controlId)

            rt.events.emit(DeskRealtimeEvent.Reconnected("ws_connected", 1_000L, hasConnectionId = false))
            runCurrent()
            assertEquals(2, loadCalls)
            assertNull(vm.state.value.subagents.items.single().controlId)

            rt.events.emit(DeskRealtimeEvent.Reconnected("ws_connected", 1_500L, hasConnectionId = true))
            runCurrent()
            assertEquals(3, loadCalls)
            assertEquals("ctrl-bound-1", vm.state.value.subagents.items.single().controlId)
        } finally {
            vm.resetConnection()
        }
        assertTrue(vm.state.value.subagents.items.isEmpty())
    }

    @Test
    fun viewModelDisconnectDuringInFlightLoadStillCompletesLoadingWithStrippedControlIds() = runTest(testDispatcher) {
        val pendingLoad = CompletableDeferred<Result<ProjectSessionDetail>>()
        val staleChild = SubagentItem(
            itemId = "sub-1",
            sessionId = "sess-1",
            childThreadId = "c1",
            title = "자식 1",
            status = SubagentStatus.IN_PROGRESS,
            controllable = true,
            controlId = "ctrl-stale-from-before-drop",
        )
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = pendingLoad.await()
            override suspend fun sendMessage(sessionId: String, text: String, selection: com.agentflow.mobile.core.model.ChatModelOption?) =
                Result.success("queued")
        }
        val rt = FakeRealtimeRepo()
        val vm = ProjectSessionViewModel(
            repository = repo,
            realtimeRepository = rt,
            hostRepository = FakeHostRepo(MobileScope.MOBILE_STANDARD.wire),
        )

        vm.openSession("sess-1", "proj")
        runCurrent()
        assertTrue(vm.state.value.isLoading)

        rt.events.emit(DeskRealtimeEvent.Disconnected("ws_failure", 1_000L))
        runCurrent()

        pendingLoad.complete(
            Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(sessionId = "sess-1", projectId = "proj-1", title = "부모", status = "running"),
                    subagents = persistentListOf(staleChild),
                ),
            ),
        )
        runCurrent()

        assertEquals(false, vm.state.value.isLoading)
        assertEquals(1, vm.state.value.subagents.items.size)
        assertNull(vm.state.value.subagents.items.single().controlId)
        assertEquals(false, vm.state.value.subagents.items.single().controllable)
        vm.closeSession("sess-1")
    }

    @Test
    fun viewModelKeepsSubagentControlIdAndInFlightStopAcrossSameConnectionResync() = runTest(testDispatcher) {
        val child1 = SubagentItem(
            itemId = "sub-1",
            sessionId = "sess-1",
            childThreadId = "c1",
            title = "자식 1",
            status = SubagentStatus.IN_PROGRESS,
            controllable = true,
            controlId = "ctrl-1",
        )
        val child2 = SubagentItem(
            itemId = "sub-2",
            sessionId = "sess-1",
            childThreadId = "c2",
            title = "자식 2",
            status = SubagentStatus.IN_PROGRESS,
            controllable = true,
            controlId = "ctrl-2",
        )
        var loadCalls = 0
        val pendingStop = CompletableDeferred<Result<SubagentStopResult>>()
        val stopCalls = mutableListOf<Pair<String, String>>()
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loadCalls += 1
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(sessionId = sessionId, projectId = "proj-1", title = "부모", status = "running"),
                        subagents = persistentListOf(child1, child2),
                    ),
                )
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: com.agentflow.mobile.core.model.ChatModelOption?) =
                Result.success("queued")

            override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String): Result<SubagentStopResult> {
                stopCalls += itemId to controlId
                return if (itemId == "sub-1") {
                    pendingStop.await()
                } else {
                    Result.success(SubagentStopResult(SubagentStopOutcomeStatus.REQUESTED))
                }
            }
        }
        val rt = FakeRealtimeRepo()
        val vm = ProjectSessionViewModel(
            repository = repo,
            realtimeRepository = rt,
            hostRepository = FakeHostRepo(MobileScope.MOBILE_STANDARD.wire),
        )

        vm.openSession("sess-1", "proj")
        runCurrent()
        assertEquals(1, loadCalls)
        assertEquals("ctrl-2", vm.state.value.subagents.items.first { it.itemId == "sub-2" }.controlId)

        vm.stopSubagent("sub-1")
        runCurrent()
        assertTrue("sub-1" in vm.state.value.subagents.stoppingItemIds)

        rt.events.emit(DeskRealtimeEvent.Reconnected("projection_updated", 2_000L, sameConnection = true))
        runCurrent()

        assertEquals(2, loadCalls)
        val reloadedChild2 = vm.state.value.subagents.items.first { it.itemId == "sub-2" }
        assertEquals("ctrl-2", reloadedChild2.controlId)
        assertEquals(true, reloadedChild2.controllable)
        assertTrue("sub-1" in vm.state.value.subagents.stoppingItemIds)
        assertTrue("sub-1" !in vm.state.value.subagents.stopUnknownItemIds)
        assertNull(vm.state.value.subagents.noticesByItemId["sub-1"])

        pendingStop.complete(Result.success(SubagentStopResult(SubagentStopOutcomeStatus.REQUESTED)))
        runCurrent()
        assertTrue("sub-1" in vm.state.value.subagents.stopRequestedItemIds)

        vm.stopSubagent("sub-2")
        runCurrent()
        assertEquals(listOf("sub-1" to "ctrl-1", "sub-2" to "ctrl-2"), stopCalls)
        assertTrue("sub-2" in vm.state.value.subagents.stopRequestedItemIds)
        vm.closeSession("sess-1")
    }
}
