package com.agentflow.mobile

import kotlinx.collections.immutable.persistentListOf
import com.agentflow.mobile.core.model.WorktreeConflictNotice
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.ui.ServiceTierSaveCoordinator
import com.agentflow.mobile.ui.resolvePreservedProjectMode
import com.agentflow.mobile.ui.resolveServiceTierTransition
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.IOException
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ProjectSessionViewModelTest {

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun openSessionLoadsMessagesAndSendMessageRefreshesHistory() = runTest(testDispatcher) {
        val storedMessages = mutableListOf(
            ProjectSessionMessage("m1", BotChatRole.USER, "하잉"),
            ProjectSessionMessage("m2", BotChatRole.ASSISTANT, "안녕하세요"),
        )
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(
                        sessionId = sessionId,
                        projectId = "proj-desk",
                        title = "하잉",
                        status = "idle",
                    ),
                    messages = storedMessages.toImmutableList(),
                ),
            )

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> {
                storedMessages += ProjectSessionMessage("m3", BotChatRole.USER, text)
                return Result.success("running")
            }
        }

        val vm = ProjectSessionViewModel(repo)
        vm.openSession("sess-1", projectName = "agentflow-desk")
        runCurrent()

        assertFalse(vm.state.value.isLoading)
        assertEquals("agentflow-desk", vm.state.value.projectName)
        assertEquals("하잉", vm.state.value.session?.title)
        assertEquals(2, vm.state.value.messages.size)

        vm.editInput("상태 알려줘")
        vm.sendMessage()
        runCurrent()

        assertEquals("", vm.state.value.inputText)
        assertEquals(3, vm.state.value.messages.size)
        assertEquals("상태 알려줘", vm.state.value.messages.last().content)

        vm.closeSession("sess-1")
        runCurrent()
    }

    @Test
    fun sendMessagePreservesNewDraftTypedWhileWaitingAndIgnoresOtherSessionDraft() = runTest(testDispatcher) {
        val gate = CompletableDeferred<Result<String>>()
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(
                        sessionId = sessionId,
                        projectId = "proj-desk",
                        title = sessionId,
                        status = "idle",
                    ),
                    messages = emptyList<ProjectSessionMessage>().toImmutableList(),
                ),
            )

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> = gate.await()
        }

        val vm = ProjectSessionViewModel(repo)
        vm.openSession("sess-1", projectName = "agentflow-desk")
        runCurrent()

        vm.editInput("첫 메시지")
        vm.sendMessage()
        runCurrent()

        vm.editInput("기다리며 쓴 다음 초안")
        gate.complete(Result.success("running"))
        runCurrent()

        assertFalse(vm.state.value.isSending)
        assertEquals("기다리며 쓴 다음 초안", vm.state.value.inputText)

        val gateTwo = CompletableDeferred<Result<String>>()
        val vmSwitch = ProjectSessionViewModel(
            object : TestProjectSessionRepository {
                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                    repo.loadSession(sessionId)

                override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> = gateTwo.await()
            },
        )
        vmSwitch.openSession("sess-1")
        runCurrent()
        vmSwitch.editInput("세션1 전송")
        vmSwitch.sendMessage()
        runCurrent()

        vmSwitch.openSession("sess-2")
        runCurrent()
        vmSwitch.editInput("세션2 초안")
        gateTwo.complete(Result.success("running"))
        runCurrent()

        assertEquals("sess-2", vmSwitch.state.value.sessionId)
        assertEquals("세션2 초안", vmSwitch.state.value.inputText)
        assertFalse(vmSwitch.state.value.isSending)

        vm.closeSession()
        vmSwitch.closeSession()
        runCurrent()
    }

    @Test
    fun activeTurnPollsEvery2sUpTo620sAndIdlePollsEvery5sUntilClosed() = runTest(testDispatcher) {
        var currentStatus = "running"
        val messages = mutableListOf(ProjectSessionMessage("m1", BotChatRole.USER, "시작"))
        var loadCount = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loadCount += 1
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(
                            sessionId = sessionId,
                            projectId = "proj-desk",
                            title = "동기화",
                            status = currentStatus,
                            afRun = "run_1",
                        ),
                        messages = messages.toImmutableList(),
                    ),
                )
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> = Result.success("running")
        }

        val cached = ProjectSessionSummary(
            sessionId = "sess-sync",
            projectId = "proj-desk",
            title = "동기화",
            status = "running",
            afRun = "run_1",
            linkedCardState = CardState.WORKING,
        )
        val vm = ProjectSessionViewModel(repo)
        vm.openSession("sess-sync", cachedSession = cached)
        runCurrent()
        assertEquals(1, loadCount)
        assertEquals(CardState.WORKING, vm.state.value.session?.linkedCardState)

        repeat(310) {
            advanceTimeBy(2_000L)
            runCurrent()
        }
        assertEquals(311, loadCount)

        advanceTimeBy(2_000L)
        runCurrent()
        assertEquals(311, loadCount)

        advanceTimeBy(3_000L)
        runCurrent()
        assertEquals(312, loadCount)

        currentStatus = "idle"
        advanceTimeBy(5_000L)
        runCurrent()
        assertEquals(313, loadCount)

        messages += ProjectSessionMessage("m2", BotChatRole.ASSISTANT, "PC 새 응답")
        advanceTimeBy(2_000L)
        runCurrent()
        assertEquals(313, loadCount)

        advanceTimeBy(3_000L)
        runCurrent()
        assertEquals(314, loadCount)
        assertEquals("PC 새 응답", vm.state.value.messages.last().content)

        vm.closeSession("sess-sync")
        runCurrent()
        advanceTimeBy(30_000L)
        runCurrent()
        assertEquals(314, loadCount)
    }

    @Test
    fun pollingUpdatesLinkedCardStateFromWorkingToPrOpenWhenResolved() = runTest(testDispatcher) {
        var resolvedCardState: CardState? = CardState.WORKING
        var pollIndex = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                pollIndex += 1
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(
                            sessionId = sessionId,
                            projectId = "proj-desk",
                            title = "상태 전환",
                            status = "running",
                            afRun = "run_42",
                            linkedCardState = resolvedCardState,
                        ),
                        messages = emptyList<ProjectSessionMessage>().toImmutableList(),
                        hasResolvedCardState = true,
                    ),
                )
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> = Result.success("running")
        }

        val cached = ProjectSessionSummary(
            sessionId = "sess-card",
            projectId = "proj-desk",
            title = "상태 전환",
            status = "running",
            afRun = "run_42",
            linkedCardState = CardState.WORKING,
        )
        val vm = ProjectSessionViewModel(repo)
        vm.openSession("sess-card", cachedSession = cached)
        runCurrent()
        assertEquals(CardState.WORKING, vm.state.value.session?.linkedCardState)

        resolvedCardState = CardState.PR_OPEN
        advanceTimeBy(2_000L)
        runCurrent()
        assertEquals(CardState.PR_OPEN, vm.state.value.session?.linkedCardState)

        resolvedCardState = null
        advanceTimeBy(2_000L)
        runCurrent()
        assertNull(vm.state.value.session?.linkedCardState)

        vm.closeSession("sess-card")
        runCurrent()
    }

    @Test
    fun concurrentSendAcrossSessionSwitchABAGuardsSecondSendAndDraft() = runTest(testDispatcher) {
        val firstGate = CompletableDeferred<Result<String>>()
        val secondGate = CompletableDeferred<Result<String>>()
        var sendCount = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(
                        sessionId = sessionId,
                        projectId = "proj-desk",
                        title = sessionId,
                        status = "idle",
                    ),
                    messages = emptyList<ProjectSessionMessage>().toImmutableList(),
                ),
            )

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> {
                sendCount += 1
                return if (sendCount == 1) firstGate.await() else secondGate.await()
            }
        }

        val vm = ProjectSessionViewModel(repo)
        vm.openSession("sess-A")
        runCurrent()
        vm.editInput("hi")
        vm.sendMessage()
        runCurrent()
        assertTrue(vm.state.value.isSending)

        vm.openSession("sess-B")
        runCurrent()
        assertFalse(vm.state.value.isSending)

        vm.openSession("sess-A")
        runCurrent()
        vm.editInput("hi")
        vm.sendMessage()
        runCurrent()
        assertTrue(vm.state.value.isSending)
        assertEquals("hi", vm.state.value.inputText)

        firstGate.complete(Result.success("running"))
        runCurrent()
        assertTrue(vm.state.value.isSending)
        assertEquals("hi", vm.state.value.inputText)

        secondGate.complete(Result.success("running"))
        runCurrent()
        assertFalse(vm.state.value.isSending)
        assertEquals("", vm.state.value.inputText)

        vm.closeSession()
        runCurrent()
    }

    @Test
    fun agentTurnProgressHeartbeatsDoNotStarveActivePollingAndDisplaysCompletedReply() = runTest(testDispatcher) {
        val realtimeFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
        val realtimeRepo = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
        }
        var currentStatus = "running"
        val messages = mutableListOf(
            ProjectSessionMessage("655d8bfc-167d-4bac-b6ac-bb60026b6307", BotChatRole.USER, "아"),
        )
        var loadCount = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loadCount += 1
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(
                            sessionId = sessionId,
                            projectId = "299774561c21",
                            title = "하잉",
                            status = currentStatus,
                        ),
                        messages = messages.toImmutableList(),
                    ),
                )
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                Result.success("running")
        }

        val vm = ProjectSessionViewModel(repo, realtimeRepo)
        try {
            vm.openSession("ff9e4068-5639-4b2b-91d9-12c9cad17a65", projectName = "agentflow-desk")
            runCurrent()
            assertEquals(1, loadCount)

            currentStatus = "idle"
            messages += ProjectSessionMessage(
                "4628b85a-1c3d-417e-a422-902c72c2bdf2",
                BotChatRole.ASSISTANT,
                "**아니요, 아직 완료가 아니에요.**",
            )

            repeat(4) { tick ->
                advanceTimeBy(1_000L)
                runCurrent()
                realtimeFlow.tryEmit(
                    DeskRealtimeEvent.AgentTurnProgress(
                        sessionId = "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                        turnId = "72e5c2a4-f419-496c-8d53-ae80babd4c03",
                        label = "명령 실행 중…",
                        phase = "tool",
                        heartbeat = true,
                        hasOutput = false,
                        timestampEpochMs = 1_000L * (tick + 1),
                    ),
                )
                runCurrent()
            }

            assertTrue(loadCount >= 2)
            assertEquals(2, vm.state.value.messages.size)
            assertEquals("4628b85a-1c3d-417e-a422-902c72c2bdf2", vm.state.value.messages.last().messageId)
            assertNull(vm.state.value.liveProgressLabel)
        } finally {
            vm.closeSession("ff9e4068-5639-4b2b-91d9-12c9cad17a65")
            runCurrent()
        }
    }

    @Test
    fun wsReconnectedReloadsSessionAndDisplaysCompletedReplyImmediately() = runTest(testDispatcher) {
        val realtimeFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val realtimeRepo = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
        }
        var currentStatus = "running"
        val messages = mutableListOf(
            ProjectSessionMessage("655d8bfc-167d-4bac-b6ac-bb60026b6307", BotChatRole.USER, "아"),
        )
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(
                        sessionId = sessionId,
                        projectId = "299774561c21",
                        title = "하잉",
                        status = currentStatus,
                    ),
                    messages = messages.toImmutableList(),
                ),
            )

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                Result.success("running")
        }

        val vm = ProjectSessionViewModel(repo, realtimeRepo)
        try {
            vm.openSession("ff9e4068-5639-4b2b-91d9-12c9cad17a65")
            runCurrent()
            assertEquals(1, vm.state.value.messages.size)

            currentStatus = "idle"
            messages += ProjectSessionMessage(
                "4628b85a-1c3d-417e-a422-902c72c2bdf2",
                BotChatRole.ASSISTANT,
                "완료된 답변",
            )
            realtimeFlow.tryEmit(DeskRealtimeEvent.Reconnected(reason = "ws_reconnected", timestampEpochMs = 2_000L))
            runCurrent()

            assertEquals(2, vm.state.value.messages.size)
            assertEquals("완료된 답변", vm.state.value.messages.last().content)
            assertFalse(vm.state.value.session?.isActiveTurn == true)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun staleInFlightPollDoesNotOverwriteNewerAgentTurnTerminalLoad() = runTest(testDispatcher) {
        val realtimeFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val realtimeRepo = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
        }
        val stalePollGate = CompletableDeferred<Result<ProjectSessionDetail>>()
        val userOnly = listOf(
            ProjectSessionMessage("655d8bfc-167d-4bac-b6ac-bb60026b6307", BotChatRole.USER, "아"),
        ).toImmutableList()
        val withReply = listOf(
            ProjectSessionMessage("655d8bfc-167d-4bac-b6ac-bb60026b6307", BotChatRole.USER, "아"),
            ProjectSessionMessage("4628b85a-1c3d-417e-a422-902c72c2bdf2", BotChatRole.ASSISTANT, "최신 답변"),
        ).toImmutableList()
        var callIndex = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                callIndex += 1
                return when (callIndex) {
                    1 -> Result.success(
                        ProjectSessionDetail(
                            session = ProjectSessionSummary(sessionId, "299774561c21", "하잉", "running"),
                            messages = userOnly,
                        ),
                    )
                    2 -> stalePollGate.await()
                    else -> Result.success(
                        ProjectSessionDetail(
                            session = ProjectSessionSummary(sessionId, "299774561c21", "하잉", "idle"),
                            messages = withReply,
                        ),
                    )
                }
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                Result.success("running")
        }

        val vm = ProjectSessionViewModel(repo, realtimeRepo)
        try {
            vm.openSession("ff9e4068-5639-4b2b-91d9-12c9cad17a65")
            runCurrent()
            assertEquals(1, callIndex)

            advanceTimeBy(2_000L)
            runCurrent()
            assertEquals(2, callIndex)

            realtimeFlow.tryEmit(
                DeskRealtimeEvent.AgentTurnTerminal(
                    sessionId = "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                    turnId = "72e5c2a4-f419-496c-8d53-ae80babd4c03",
                    status = "completed",
                    timestampEpochMs = 3_000L,
                ),
            )
            runCurrent()
            assertEquals(2, vm.state.value.messages.size)
            assertFalse(vm.state.value.session?.isActiveTurn == true)

            stalePollGate.complete(
                Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary("ff9e4068-5639-4b2b-91d9-12c9cad17a65", "299774561c21", "하잉", "running"),
                        messages = userOnly,
                    ),
                ),
            )
            runCurrent()

            assertEquals(2, vm.state.value.messages.size)
            assertEquals("최신 답변", vm.state.value.messages.last().content)
            assertFalse(vm.state.value.session?.isActiveTurn == true)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun lateAgentTurnProgressForCompletedTurnDoesNotResurrectStaleSpinner() = runTest(testDispatcher) {
        val realtimeFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val realtimeRepo = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
        }
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(sessionId, "299774561c21", "하잉", "idle"),
                    messages = listOf(
                        ProjectSessionMessage("655d8bfc", BotChatRole.USER, "아"),
                        ProjectSessionMessage("4628b85a", BotChatRole.ASSISTANT, "완료"),
                    ).toImmutableList(),
                ),
            )

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                Result.success("running")
        }

        val vm = ProjectSessionViewModel(repo, realtimeRepo)
        try {
            vm.openSession("ff9e4068-5639-4b2b-91d9-12c9cad17a65")
            runCurrent()

            realtimeFlow.tryEmit(
                DeskRealtimeEvent.AgentTurnTerminal(
                    sessionId = "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                    turnId = "turn-completed-1",
                    status = "completed",
                    timestampEpochMs = 2_000L,
                ),
            )
            runCurrent()

            realtimeFlow.tryEmit(
                DeskRealtimeEvent.AgentTurnProgress(
                    sessionId = "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                    turnId = "turn-completed-1",
                    label = "명령 실행 중…",
                    phase = "tool",
                    heartbeat = true,
                    hasOutput = false,
                    timestampEpochMs = 2_500L,
                ),
            )
            runCurrent()

            assertNull(vm.state.value.liveProgressLabel)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun serverTurnStartReplacesTheUpdatedTimeAndStaysSteadyAcrossPolls() = runTest(testDispatcher) {
        val startedAt = System.currentTimeMillis() - 5 * 3_600_000L
        var serverStart: Long? = startedAt
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(
                        sessionId = sessionId,
                        projectId = "project",
                        title = "대화",
                        status = "running",
                        updatedAtEpochMs = System.currentTimeMillis() - 1_000L,
                    ),
                    activeTurnStartedAtEpochMs = serverStart,
                ),
            )

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?) =
                Result.success("running")
        }
        val vm = ProjectSessionViewModel(repo)
        try {
            vm.openSession("s")
            runCurrent()
            assertEquals(startedAt, vm.state.value.turnStartedAtEpochMs)
            serverStart = null
            vm.refresh()
            runCurrent()
            assertEquals(startedAt, vm.state.value.turnStartedAtEpochMs)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun delayedTerminalCannotFinishANewerTurnAcrossReconnect() = runTest(testDispatcher) {
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val realtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = events
        }
        var loads = 0
        var status = "idle"
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loads++
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(sessionId, "project", "대화", status),
                        messages = emptyList<ProjectSessionMessage>().toImmutableList(),
                    ),
                )
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?) =
                Result.success("running")
        }
        val vm = ProjectSessionViewModel(repo, realtime)
        fun progress(session: String, turn: String, label: String) =
            DeskRealtimeEvent.AgentTurnProgress(
                sessionId = session,
                turnId = turn,
                label = label,
                phase = "tool",
                heartbeat = true,
                hasOutput = false,
                timestampEpochMs = 3_000L,
            )
        fun terminal(turn: String, session: String = "s") =
            DeskRealtimeEvent.AgentTurnTerminal(
                sessionId = session,
                turnId = turn,
                status = "completed",
                timestampEpochMs = 2_000L,
            )
        try {
            vm.openSession("s")
            runCurrent()
            events.emit(terminal("A"))
            runCurrent()
            status = "running"
            events.emit(progress("s", "B", "시작"))
            runCurrent()
            val before = loads
            val started = vm.state.value.turnStartedAtEpochMs
            events.emit(terminal(" A "))
            events.emit(terminal("A"))
            events.emit(terminal("B", "other"))
            runCurrent()
            assertEquals(before, loads)
            events.emit(terminal("older"))
            runCurrent()
            assertEquals(before + 1, loads)
            assertEquals("시작", vm.state.value.liveProgressLabel)
            assertEquals(started, vm.state.value.turnStartedAtEpochMs)
            events.emit(DeskRealtimeEvent.Reconnected(reason = "ws_reconnected", timestampEpochMs = 4_000L))
            runCurrent()
            assertEquals(before + 2, loads)
            events.emit(terminal("A"))
            events.emit(progress("s", "B", "진행"))
            runCurrent()
            assertEquals("진행", vm.state.value.liveProgressLabel)
            status = "idle"
            events.emit(terminal("B"))
            runCurrent()
            assertNull(vm.state.value.liveProgressLabel)
            assertNull(vm.state.value.turnStartedAtEpochMs)
            events.emit(progress("s", "B", "과거"))
            runCurrent()
            assertNull(vm.state.value.liveProgressLabel)
            status = "running"
            events.emit(progress("s", "C", "연결 끊김"))
            events.emit(DeskRealtimeEvent.Reconnected(reason = "ws_reconnected", timestampEpochMs = 5_000L))
            runCurrent()
            assertEquals("연결 끊김", vm.state.value.liveProgressLabel)
            status = "idle"
            events.emit(terminal("D"))
            runCurrent()
            assertNull(vm.state.value.liveProgressLabel)
            assertNull(vm.state.value.turnStartedAtEpochMs)
            events.emit(progress("s", "C", "과거"))
            runCurrent()
            assertNull(vm.state.value.liveProgressLabel)
            events.emit(progress("s", "E", "마지막 작업"))
            runCurrent()
            assertEquals("마지막 작업", vm.state.value.liveProgressLabel)
            events.emit(DeskRealtimeEvent.SessionUpdated("s", "idle", 6_000L))
            runCurrent()
            events.emit(progress("s", "E", "늦은 진행"))
            runCurrent()
            assertNull(vm.state.value.liveProgressLabel)
            assertNull(vm.state.value.turnStartedAtEpochMs)
            vm.openSession("other")
            runCurrent()
            events.emit(progress("other", "B", "별도 세션"))
            runCurrent()
            assertEquals("별도 세션", vm.state.value.liveProgressLabel)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun cancelledSupersededLoadDoesNotFlashErrorAndSameSessionKeepsLoadedStatus() = runTest(testDispatcher) {
        val firstGate = CompletableDeferred<Result<ProjectSessionDetail>>()
        var calls = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                calls += 1
                return if (calls == 1) {
                    try {
                        firstGate.await()
                    } catch (e: CancellationException) {
                        Result.failure(e)
                    }
                } else {
                    Result.success(
                        ProjectSessionDetail(
                            session = ProjectSessionSummary(sessionId, "299774561c21", "하잉", "idle"),
                            messages = listOf(
                                ProjectSessionMessage("4628b85a", BotChatRole.ASSISTANT, "완료"),
                            ).toImmutableList(),
                        ),
                    )
                }
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                Result.success("running")
        }

        val vm = ProjectSessionViewModel(repo)
        try {
            vm.openSession("ff9e4068")
            runCurrent()
            vm.refresh()
            runCurrent()

            assertNull(vm.state.value.errorMessage)
            assertEquals("idle", vm.state.value.session?.status)

            vm.openSession(
                sessionId = "ff9e4068",
                cachedSession = ProjectSessionSummary("ff9e4068", "299774561c21", "하잉", "running"),
            )
            assertEquals("idle", vm.state.value.session?.status)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun foregroundReturnPollBackoffSessionUpdatedAndInterruptWorkReliably() = runTest(testDispatcher) {
        val realtimeFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val realtimeRepo = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
        }
        var shouldFail = false
        var currentStatus = "running"
        val messages = mutableListOf(ProjectSessionMessage("m1", BotChatRole.USER, "아"))
        var loadCalls = 0
        var interruptCalls = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loadCalls += 1
                if (shouldFail) return Result.failure(IllegalStateException("tailscale transient"))
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(sessionId, "299774561c21", "하잉", currentStatus),
                        messages = messages.toImmutableList(),
                    ),
                )
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                Result.success("running")

            override suspend fun interruptSession(sessionId: String): Result<String> {
                interruptCalls += 1
                currentStatus = "interrupted"
                return Result.success("interrupted")
            }
        }

        val vm = ProjectSessionViewModel(repo, realtimeRepo)
        try {
            vm.openSession("ff9e4068")
            runCurrent()
            assertEquals(1, loadCalls)

            shouldFail = true
            advanceTimeBy(2_000L)
            runCurrent()
            assertEquals(2, loadCalls)
            assertNull(vm.state.value.errorMessage)

            advanceTimeBy(2_000L)
            runCurrent()
            assertEquals(2, loadCalls)

            shouldFail = false
            advanceTimeBy(2_000L)
            runCurrent()
            assertEquals(3, loadCalls)

            vm.setVisible("ff9e4068", false)
            runCurrent()
            messages += ProjectSessionMessage("4628b85a", BotChatRole.ASSISTANT, "포그라운드 복귀 답변")
            currentStatus = "idle"
            vm.setVisible("ff9e4068", true)
            runCurrent()
            assertEquals(2, vm.state.value.messages.size)
            assertEquals("포그라운드 복귀 답변", vm.state.value.messages.last().content)

            currentStatus = "running"
            realtimeFlow.tryEmit(
                DeskRealtimeEvent.SessionUpdated(
                    sessionId = "ff9e4068",
                    status = "running",
                    timestampEpochMs = 9_000L,
                ),
            )
            runCurrent()
            assertTrue(vm.state.value.session?.isActiveTurn == true)

            vm.interruptTurn()
            runCurrent()
            assertEquals(1, interruptCalls)
            assertEquals("interrupted", vm.state.value.session?.status)
            assertFalse(vm.state.value.isInterrupting)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun sessionInterruptChecksTargetBlocksDuplicatesAndReloadsOnFailureAndIdle() = runTest(testDispatcher) {
        var response = CompletableDeferred<Result<String>>()
        var status = "running"
        var loads = 0
        val interrupted = mutableListOf<String>()
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loads++
                return Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(sessionId, "project", "대화", status),
                        messages = listOf(ProjectSessionMessage("m", BotChatRole.USER, "요청")).toImmutableList(),
                    ),
                )
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                error("unexpected message")

            override suspend fun interruptSession(sessionId: String): Result<String> {
                interrupted += sessionId
                return response.await()
            }
        }
        val vm = ProjectSessionViewModel(repo)
        try {
            vm.openSession("current")
            runCurrent()
            vm.interruptTurn("previous")
            runCurrent()
            assertTrue(interrupted.isEmpty())
            vm.interruptTurn("current")
            vm.interruptTurn("current")
            runCurrent()
            assertEquals(listOf("current"), interrupted)
            assertTrue(vm.state.value.isInterrupting)
            response.complete(Result.failure(IOException("응답 지연")))
            runCurrent()
            assertEquals("응답 지연", vm.messages.first())
            assertEquals(2, loads)
            assertFalse(vm.state.value.isInterrupting)
            assertTrue(vm.state.value.session?.isActiveTurn == true)
            response = CompletableDeferred()
            vm.interruptTurn("current")
            runCurrent()
            status = "idle"
            response.complete(Result.success(status))
            runCurrent()
            assertTrue(vm.messages.first().contains("대기 상태"))
            assertEquals(3, loads)
            assertEquals("idle", vm.state.value.session?.status)
            assertFalse(vm.state.value.isInterrupting)
            vm.interruptTurn("current")
            runCurrent()
            assertEquals(listOf("current", "current"), interrupted)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun cancelledInterruptReleasesOnlyItsOwnTurnAndAllowsNextInterrupt() = runTest(testDispatcher) {
        var status = "running"
        val requests = mutableListOf<CompletableDeferred<Result<String>>>()
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String) = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(sessionId, "project", "대화", status),
                    messages = listOf(ProjectSessionMessage("m", BotChatRole.USER, "요청")).toImmutableList(),
                ),
            )

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                error("unexpected message")

            override suspend fun interruptSession(sessionId: String): Result<String> =
                CompletableDeferred<Result<String>>().also { requests += it }.await()
        }
        val vm = ProjectSessionViewModel(repo)
        try {
            vm.openSession("current")
            runCurrent()
            for (attempt in 0..1) {
                vm.interruptTurn("current")
                runCurrent()
                assertEquals(attempt + 1, requests.size)
                assertTrue(vm.state.value.isInterrupting)
                if (attempt == 0) {
                    requests.last().complete(Result.failure(CancellationException("returned")))
                } else {
                    requests.last().completeExceptionally(CancellationException("thrown"))
                }
                runCurrent()
                assertFalse(vm.state.value.isInterrupting)
                assertNull(vm.state.value.errorMessage)
                status = "idle"
                vm.refresh()
                runCurrent()
                assertEquals("idle", vm.state.value.session?.status)
                status = "running"
                vm.refresh()
                runCurrent()
                assertTrue(vm.state.value.session?.isActiveTurn == true)
            }
            vm.interruptTurn("current")
            runCurrent()
            assertEquals(3, requests.size)
            vm.openSession("other")
            runCurrent()
            vm.openSession("current")
            runCurrent()
            vm.interruptTurn("current")
            runCurrent()
            assertEquals(4, requests.size)
            requests[2].complete(Result.failure(CancellationException("stale")))
            runCurrent()
            assertTrue(vm.state.value.isInterrupting)
            status = "idle"
            requests[3].complete(Result.success(status))
            runCurrent()
            assertFalse(vm.state.value.isInterrupting)
            assertEquals("idle", vm.state.value.session?.status)
            assertTrue(vm.messages.first().contains("대기 상태"))
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun stalePreSendIdlePollDoesNotPoisonNewTurnProgressAndInterruptSuppressesLateProgress() = runTest(testDispatcher) {
        val realtimeFlow = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        val realtimeRepo = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
        }
        val staleIdlePollGate = CompletableDeferred<Result<ProjectSessionDetail>>()
        val sendGate = CompletableDeferred<Result<String>>()
        var loadCall = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                loadCall += 1
                return when (loadCall) {
                    1 -> Result.success(
                        ProjectSessionDetail(
                            session = ProjectSessionSummary(sessionId, "299774561c21", "하잉", "idle"),
                            messages = listOf(ProjectSessionMessage("m1", BotChatRole.USER, "이전")).toImmutableList(),
                        ),
                    )
                    2 -> staleIdlePollGate.await()
                    else -> Result.success(
                        ProjectSessionDetail(
                            session = ProjectSessionSummary(sessionId, "299774561c21", "하잉", "running"),
                            messages = listOf(
                                ProjectSessionMessage("m1", BotChatRole.USER, "이전"),
                                ProjectSessionMessage("m2", BotChatRole.USER, "아"),
                            ).toImmutableList(),
                        ),
                    )
                }
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                sendGate.await()

            override suspend fun interruptSession(sessionId: String): Result<String> = Result.success("interrupted")
        }

        val vm = ProjectSessionViewModel(repo, realtimeRepo)
        try {
            vm.openSession("ff9e4068")
            runCurrent()
            assertEquals(1, loadCall)

            advanceTimeBy(5_000L)
            runCurrent()
            assertEquals(2, loadCall)

            vm.editInput("아")
            vm.sendMessage()
            runCurrent()

            realtimeFlow.tryEmit(
                DeskRealtimeEvent.AgentTurnProgress(
                    sessionId = "ff9e4068",
                    turnId = "turn-new-2",
                    label = "명령 실행 중…",
                    phase = "tool",
                    heartbeat = false,
                    hasOutput = false,
                    timestampEpochMs = 6_000L,
                ),
            )
            runCurrent()
            assertEquals("명령 실행 중…", vm.state.value.liveProgressLabel)

            staleIdlePollGate.complete(
                Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary("ff9e4068", "299774561c21", "하잉", "idle"),
                        messages = listOf(ProjectSessionMessage("m1", BotChatRole.USER, "이전")).toImmutableList(),
                    ),
                ),
            )
            runCurrent()

            assertEquals("명령 실행 중…", vm.state.value.liveProgressLabel)

            realtimeFlow.tryEmit(
                DeskRealtimeEvent.AgentTurnProgress(
                    sessionId = "ff9e4068",
                    turnId = "turn-new-2",
                    label = "응답 정리 중…",
                    phase = "model",
                    heartbeat = true,
                    hasOutput = true,
                    timestampEpochMs = 6_500L,
                ),
            )
            runCurrent()
            assertEquals("응답 정리 중…", vm.state.value.liveProgressLabel)

            sendGate.complete(Result.success("running"))
            runCurrent()

            vm.interruptTurn()
            runCurrent()
            assertNull(vm.state.value.liveProgressLabel)

            realtimeFlow.tryEmit(
                DeskRealtimeEvent.AgentTurnProgress(
                    sessionId = "ff9e4068",
                    turnId = "turn-new-2",
                    label = "명령 실행 중…",
                    phase = "tool",
                    heartbeat = true,
                    hasOutput = false,
                    timestampEpochMs = 7_000L,
                ),
            )
            runCurrent()
            assertNull(vm.state.value.liveProgressLabel)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun persistentPollFailuresSurfaceErrorAtThresholdAndClearOnRecovery() = runTest(testDispatcher) {
        var shouldFail = false
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                if (shouldFail) {
                    Result.failure(IllegalStateException("연결이 끊겼습니다"))
                } else {
                    Result.success(
                        ProjectSessionDetail(
                            session = ProjectSessionSummary(sessionId, "299774561c21", "하잉", "running"),
                            messages = listOf(ProjectSessionMessage("m1", BotChatRole.USER, "아")).toImmutableList(),
                        ),
                    )
                }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                Result.success("running")
        }

        val vm = ProjectSessionViewModel(repo)
        try {
            vm.openSession("ff9e4068")
            runCurrent()
            assertNull(vm.state.value.errorMessage)

            shouldFail = true
            advanceTimeBy(2_000L)
            runCurrent()
            assertNull(vm.state.value.errorMessage)

            advanceTimeBy(4_000L)
            runCurrent()
            assertNull(vm.state.value.errorMessage)

            advanceTimeBy(8_000L)
            runCurrent()
            assertEquals("연결이 끊겼습니다", vm.state.value.errorMessage)

            shouldFail = false
            advanceTimeBy(15_000L)
            runCurrent()
            assertNull(vm.state.value.errorMessage)
        } finally {
            vm.closeSession()
            runCurrent()
        }
    }

    private fun choiceRepo(
        status: String,
        messages: List<ProjectSessionMessage>,
        sent: MutableList<String>,
        result: suspend () -> Result<String>,
    ) = object : TestProjectSessionRepository {
        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
            ProjectSessionDetail(
                session = ProjectSessionSummary(sessionId = sessionId, projectId = "p", title = "t", status = status),
                messages = messages.toImmutableList(),
            ),
        )

        override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> {
            sent += text
            return result()
        }
    }

    private val assistantLast = listOf(
        ProjectSessionMessage("m1", BotChatRole.USER, "질문"),
        ProjectSessionMessage("m2", BotChatRole.ASSISTANT, "답"),
    )

    @Test
    fun submitChoiceSendsOptionNameWithoutTouchingDraft() = runTest(testDispatcher) {
        val sent = mutableListOf<String>()
        val vm = ProjectSessionViewModel(choiceRepo("idle", assistantLast, sent) { Result.success("running") })
        vm.openSession("s1")
        runCurrent()
        vm.editInput("작성 중인 초안")

        vm.submitChoice("안 A")
        runCurrent()

        assertEquals(listOf("안 A"), sent)
        assertEquals("작성 중인 초안", vm.state.value.inputText)
        vm.closeSession()
        runCurrent()
    }

    @Test
    fun submitChoiceDoesNotClearADraftEqualToTheChoice() = runTest(testDispatcher) {
        val sent = mutableListOf<String>()
        val vm = ProjectSessionViewModel(choiceRepo("idle", assistantLast, sent) { Result.success("running") })
        vm.openSession("s1")
        runCurrent()
        vm.editInput("안 A")

        vm.submitChoice("안 A")
        runCurrent()

        assertEquals("안 A", vm.state.value.inputText)
        vm.closeSession()
        runCurrent()
    }

    @Test
    fun submitChoiceIsIgnoredWhilePendingAndAllowedAgainAfterFailure() = runTest(testDispatcher) {
        val sent = mutableListOf<String>()
        val gate = CompletableDeferred<Result<String>>()
        val vm = ProjectSessionViewModel(choiceRepo("idle", assistantLast, sent) { gate.await() })
        vm.openSession("s1")
        runCurrent()

        vm.submitChoice("안 A")
        runCurrent()
        assertTrue(vm.state.value.isSending)
        assertFalse(vm.state.value.canSubmitChoice)
        vm.submitChoice("안 B")
        runCurrent()
        assertEquals(listOf("안 A"), sent)

        gate.complete(Result.failure(IllegalStateException("네트워크 오류")))
        runCurrent()

        assertFalse(vm.state.value.isSending)
        assertTrue(vm.state.value.canSubmitChoice)
        vm.submitChoice("안 B")
        runCurrent()
        assertEquals(listOf("안 A", "안 B"), sent)
        vm.closeSession()
        runCurrent()
    }

    @Test
    fun submitChoiceStaysClosedAfterSuccessUntilANewerMessageArrives() = runTest(testDispatcher) {
        val sent = mutableListOf<String>()
        val vm = ProjectSessionViewModel(choiceRepo("idle", assistantLast, sent) { Result.success("idle") })
        vm.openSession("s1")
        runCurrent()

        vm.submitChoice("안 A")
        runCurrent()
        assertFalse(vm.state.value.canSubmitChoice)
        vm.submitChoice("안 B")
        runCurrent()

        assertEquals(listOf("안 A"), sent)
        vm.closeSession()
        runCurrent()
    }

    @Test
    fun submitChoiceIsIgnoredForArchivedActiveOrAnsweredSessions() = runTest(testDispatcher) {
        val cases = mapOf(
            "archived" to assistantLast,
            "running" to assistantLast,
            "idle" to assistantLast + ProjectSessionMessage("m3", BotChatRole.USER, "이미 답함"),
        )
        cases.forEach { (status, messages) ->
            val sent = mutableListOf<String>()
            val vm = ProjectSessionViewModel(choiceRepo(status, messages, sent) { Result.success("running") })
            vm.openSession("s-$status")
            runCurrent()

            vm.submitChoice("안 A")
            runCurrent()

            assertTrue(status, sent.isEmpty())
            assertFalse(status, vm.state.value.canSubmitChoice)
            vm.closeSession()
            runCurrent()
        }
    }

    @Test
    fun sendMessageIoFailureSetsConnectionLostAndRecoveryRefreshClearsIt() = runTest(testDispatcher) {
        var failSend = true
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(
                        sessionId = sessionId,
                        projectId = "proj-desk",
                        title = "Android E2E Session",
                        status = "idle",
                    ),
                    messages = listOf(ProjectSessionMessage("m1", BotChatRole.ASSISTANT, "준비 완료")).toImmutableList(),
                ),
            )

            override suspend fun sendMessage(
                sessionId: String,
                text: String,
                selection: ChatModelOption?,
            ): Result<String> = if (failSend) {
                Result.failure(IOException("Failed to connect to /10.0.2.2:19122"))
            } else {
                Result.success("running")
            }
        }

        val vm = ProjectSessionViewModel(repo)
        vm.openSession("sess-1", projectName = "Alpha Mobile E2E")
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        vm.editInput("오프라인 전송")
        vm.sendMessage()
        runCurrent()
        assertTrue(vm.state.value.isConnectionLost)

        failSend = false
        vm.refresh()
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        vm.editInput("복구 후 전송")
        vm.sendMessage()
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        vm.closeSession("sess-1")
        runCurrent()
    }

    @Test
    fun reopeningActiveSessionAsArchivedKeepsLockAndBlocksSendWhenReloadFailsWith500() = runTest(testDispatcher) {
        var failWith500 = false
        var sendCalls = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                if (failWith500) {
                    Result.failure(
                        com.agentflow.mobile.core.model.SessionDetailFetchException(
                            httpStatus = 500,
                            errorCode = "internal_error",
                            message = "서버 오류",
                        ),
                    )
                } else {
                    Result.success(
                        ProjectSessionDetail(
                            session = ProjectSessionSummary(
                                sessionId = sessionId,
                                projectId = "proj-desk",
                                title = "보관 예정 대화",
                                status = "idle",
                            ),
                            messages = listOf(ProjectSessionMessage("m1", BotChatRole.ASSISTANT, "기존 답변")).toImmutableList(),
                        ),
                    )
                }

            override suspend fun sendMessage(
                sessionId: String,
                text: String,
                selection: ChatModelOption?,
            ): Result<String> {
                sendCalls += 1
                return Result.success("running")
            }
        }

        val vm = ProjectSessionViewModel(repo)
        vm.openSession("s-arch", projectName = "proj")
        runCurrent()
        assertFalse(vm.state.value.session?.isArchived == true)

        vm.closeSession("s-arch")
        runCurrent()

        failWith500 = true
        vm.openSession(
            sessionId = "s-arch",
            projectName = "proj",
            cachedSession = ProjectSessionSummary(
                sessionId = "s-arch",
                projectId = "proj-desk",
                title = "보관 예정 대화",
                status = "archived",
            ),
        )
        runCurrent()
        assertTrue(vm.state.value.session?.isArchived == true)

        vm.editInput("보내면 안 되는 말")
        vm.sendMessage()
        runCurrent()
        assertEquals(0, sendCalls)

        vm.closeSession("s-arch")
        runCurrent()
    }

    @Test
    fun supersededManualReconnectClearsReconnectingWhenPollingFetchFailsOrSucceeds() = runTest(testDispatcher) {
        val loadedDetail = ProjectSessionDetail(
            session = ProjectSessionSummary(
                sessionId = "sess-race",
                projectId = "proj-desk",
                title = "재연결 경합",
                status = "idle",
            ),
            messages = listOf(ProjectSessionMessage("m1", BotChatRole.ASSISTANT, "기존 메시지")).toImmutableList(),
        )
        val gates = ArrayDeque<CompletableDeferred<Result<ProjectSessionDetail>>>()
        var callCount = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                callCount += 1
                val gate = gates.removeFirstOrNull()
                return gate?.await() ?: Result.success(loadedDetail)
            }

            override suspend fun sendMessage(
                sessionId: String,
                text: String,
                selection: ChatModelOption?,
            ): Result<String> = Result.success("running")
        }

        val vm = ProjectSessionViewModel(
            repository = repo,
            activePollIntervalMs = 500L,
            idlePollIntervalMs = 500L,
        )
        vm.openSession("sess-race", projectName = "proj")
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)
        assertFalse(vm.state.value.isReconnecting)

        val failFirst = CompletableDeferred<Result<ProjectSessionDetail>>()
        gates.addLast(failFirst)
        vm.refresh()
        runCurrent()
        failFirst.complete(Result.failure(IOException("Failed to connect")))
        runCurrent()
        assertTrue(vm.state.value.isConnectionLost)
        assertFalse(vm.state.value.isReconnecting)

        val manualReconnectGate = CompletableDeferred<Result<ProjectSessionDetail>>()
        val supersedingPollFailGate = CompletableDeferred<Result<ProjectSessionDetail>>()
        gates.addLast(manualReconnectGate)
        gates.addLast(supersedingPollFailGate)

        vm.refresh()
        runCurrent()
        assertTrue(vm.state.value.isReconnecting)

        advanceTimeBy(500L)
        runCurrent()
        assertTrue(callCount >= 4)

        manualReconnectGate.complete(Result.failure(IOException("Failed to connect")))
        runCurrent()
        assertTrue(vm.state.value.isReconnecting)

        supersedingPollFailGate.complete(Result.failure(IOException("Failed to connect")))
        runCurrent()
        assertFalse(vm.state.value.isReconnecting)
        assertTrue(vm.state.value.isConnectionLost)

        val secondManualGate = CompletableDeferred<Result<ProjectSessionDetail>>()
        val supersedingPollSuccessGate = CompletableDeferred<Result<ProjectSessionDetail>>()
        gates.addLast(secondManualGate)
        gates.addLast(supersedingPollSuccessGate)

        vm.refresh()
        runCurrent()
        assertTrue(vm.state.value.isReconnecting)

        advanceTimeBy(1_000L)
        runCurrent()

        secondManualGate.complete(Result.failure(IOException("Failed to connect")))
        runCurrent()
        supersedingPollSuccessGate.complete(Result.success(loadedDetail))
        runCurrent()
        assertFalse(vm.state.value.isReconnecting)
        assertFalse(vm.state.value.isConnectionLost)

        vm.closeSession("sess-race")
        runCurrent()
    }

    @Test
    fun overlapWarningRetriesAfterAFailureRefreshesAfterItsLifetimeAndStopsWithTheSession() = runTest(testDispatcher) {
        var now = 1_000_000L
        var calls = 0
        var cancelled = 0
        var answer: CompletableDeferred<Result<List<WorktreeConflictNotice>>>? = null
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(sessionId = sessionId, projectId = "p1", title = sessionId, status = "idle"),
                    messages = emptyList<ProjectSessionMessage>().toImmutableList(),
                ),
            )

            override suspend fun loadWorktreeConflicts(
                projectId: String,
                sessionId: String,
            ): Result<List<WorktreeConflictNotice>> {
                calls += 1
                answer?.let { pending ->
                    try {
                        return pending.await()
                    } finally {
                        if (!pending.isCompleted) cancelled += 1
                    }
                }
                if (calls == 1) return Result.failure(IllegalStateException("offline"))
                return Result.success(listOf(WorktreeConflictNotice("s2", "other-$calls", false, persistentListOf("a.kt"), 1)))
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                error("unused")
        }
        val vm = ProjectSessionViewModel(repo, clockMs = { now })
        fun nextPoll(elapsedMs: Long) {
            now += elapsedMs
            advanceTimeBy(5_001L)
            runCurrent()
        }

        vm.openSession("s1")
        runCurrent()
        assertEquals(1, calls)
        nextPoll(5_000L)
        assertEquals(2, calls)
        assertEquals("other-2", vm.state.value.worktreeConflicts.single().otherTitle)
        nextPoll(5_000L)
        assertEquals(2, calls)
        nextPoll(20_000L)
        assertEquals("other-3", vm.state.value.worktreeConflicts.single().otherTitle)

        answer = CompletableDeferred()
        nextPoll(20_000L)
        assertEquals(4, calls)
        vm.openSession("s3")
        runCurrent()
        assertEquals(1, cancelled)
        vm.closeSession("s3")
        runCurrent()
        assertEquals(2, cancelled)
    }

    @Test
    fun generalProjectSkipsStarterIssuesAndWorktreeConflicts() = runTest(testDispatcher) {
        var starterCalls = 0
        var conflictCalls = 0
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(sessionId = sessionId, projectId = "p-gen", title = sessionId, status = "idle"),
                    messages = persistentListOf(),
                ),
            )

            override suspend fun loadWorktreeConflicts(
                projectId: String,
                sessionId: String,
            ): Result<List<WorktreeConflictNotice>> {
                conflictCalls += 1
                return Result.success(emptyList())
            }

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
                Result.success("running")
        }
        val starterRepo = object : com.agentflow.mobile.domain.starter.StarterIssuesRepository {
            override suspend fun listStarterIssues(projectId: String, limit: Int): com.agentflow.mobile.core.model.StarterIssuesListResult {
                starterCalls += 1
                return com.agentflow.mobile.core.model.StarterIssuesListResult(
                    status = com.agentflow.mobile.core.model.StarterIssuesStatus.OK,
                    items = emptyList(),
                )
            }

            override suspend fun revalidateStarterIssue(
                projectId: String,
                number: Long,
                expectedRepo: String?,
                forSend: Boolean,
            ): com.agentflow.mobile.core.model.StarterIssueRevalidationResult = error("unused")
        }
        val vm = ProjectSessionViewModel(repo, starterIssuesRepository = starterRepo)
        vm.openSession("s-gen", projectName = "원고", projectMode = ProjectMode.GENERAL)
        runCurrent()
        assertEquals(0, starterCalls)
        assertEquals(0, conflictCalls)
        vm.closeSession("s-gen")
        runCurrent()
    }

    @Test
    fun sendMessageOptimisticallyUpdatesSessionServiceTier() = runTest(testDispatcher) {
        var serverTier: String? = null
        val repo = object : TestProjectSessionRepository {
            override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
                ProjectSessionDetail(
                    session = ProjectSessionSummary(
                        sessionId = sessionId,
                        projectId = "p1",
                        title = "대화",
                        status = "idle",
                        provider = "provider-a",
                        model = "model-a",
                        serviceTier = serverTier,
                    ),
                    messages = persistentListOf(),
                ),
            )

            override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> {
                if (selection?.clearServiceTier == true) {
                    serverTier = null
                } else if (selection?.serviceTier != null) {
                    serverTier = selection.serviceTier
                }
                return Result.success("running")
            }
        }
        val fastModel = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "model-a",
            label = "Model A",
            serviceTiers = listOf(com.agentflow.mobile.core.model.ModelServiceTier(id = "fast", label = "Fast")),
        )
        val vm = ProjectSessionViewModel(repo)
        vm.openSession("s1")
        runCurrent()

        vm.selectModel(fastModel.withServiceTier("fast"))
        vm.editInput("빠르게 답해줘")
        vm.sendMessage()
        runCurrent()
        assertNull(vm.state.value.selectedModel)
        assertEquals("fast", vm.state.value.session?.serviceTier)

        vm.selectModel(fastModel.withServiceTier(null))
        vm.editInput("보통으로 답해줘")
        vm.sendMessage()
        runCurrent()
        assertNull(vm.state.value.selectedModel)
        assertNull(vm.state.value.session?.serviceTier)
        vm.closeSession("s1")
        runCurrent()
    }

    @Test
    fun preservedProjectModeKeepsExistingModeWhenCachedMatchIsMissing() {
        assertEquals(
            ProjectMode.GENERAL,
            resolvePreservedProjectMode(
                cachedMatchFound = false,
                cachedProjectMode = null,
                sameSession = true,
                existingProjectMode = ProjectMode.GENERAL,
            ),
        )
        assertEquals(
            ProjectMode.CODING,
            resolvePreservedProjectMode(
                cachedMatchFound = true,
                cachedProjectMode = ProjectMode.CODING,
                sameSession = true,
                existingProjectMode = ProjectMode.GENERAL,
            ),
        )
        assertNull(
            resolvePreservedProjectMode(
                cachedMatchFound = true,
                cachedProjectMode = null,
                sameSession = true,
                existingProjectMode = ProjectMode.GENERAL,
            ),
        )
        assertNull(
            resolvePreservedProjectMode(
                cachedMatchFound = false,
                cachedProjectMode = null,
                sameSession = false,
                existingProjectMode = ProjectMode.GENERAL,
            ),
        )
    }

    @Test
    fun rapidFastStandardFastServiceTierTogglesDistinguishClearAndPersistFinalFast() = runTest(testDispatcher) {
        val fastModel = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "model-a",
            label = "Model A",
            serviceTiers = listOf(com.agentflow.mobile.core.model.ModelServiceTier(id = "fast", label = "Fast")),
        )
        val step1 = resolveServiceTierTransition(
            prevSelected = null,
            prevSessionTier = null,
            nextSelection = fastModel.withServiceTier("fast"),
        )
        assertTrue(step1.shouldPersist)
        assertEquals("fast", step1.nextTier)

        val step2 = resolveServiceTierTransition(
            prevSelected = fastModel.withServiceTier("fast"),
            prevSessionTier = "fast",
            nextSelection = fastModel.withServiceTier(null),
        )
        assertTrue(step2.shouldPersist)
        assertNull(step2.nextTier)

        val step3 = resolveServiceTierTransition(
            prevSelected = fastModel.withServiceTier(null),
            prevSessionTier = "fast",
            nextSelection = fastModel.withServiceTier("fast"),
        )
        assertTrue(step3.shouldPersist)
        assertEquals("fast", step3.nextTier)

        val coordinator = ServiceTierSaveCoordinator()
        val firstSaveGate = CompletableDeferred<Result<Unit>>()
        val secondSaveGate = CompletableDeferred<Result<Unit>>()
        val sentTiers = mutableListOf<String?>()
        val appliedTiers = mutableListOf<String?>()
        var inFlight = 0
        var maxInFlight = 0

        val save: suspend (String?) -> Result<Unit> = { tier ->
            inFlight += 1
            if (inFlight > maxInFlight) maxInFlight = inFlight
            sentTiers += tier
            try {
                if (sentTiers.size == 1) firstSaveGate.await() else secondSaveGate.await()
            } finally {
                inFlight -= 1
            }
        }

        coordinator.submit(this, step1.nextTier, save) { appliedTiers += it }
        runCurrent()
        assertEquals(listOf<String?>("fast"), sentTiers)

        coordinator.submit(this, step2.nextTier, save) { appliedTiers += it }
        coordinator.submit(this, step3.nextTier, save) { appliedTiers += it }
        runCurrent()
        assertEquals(listOf<String?>("fast"), sentTiers)
        assertTrue(appliedTiers.isEmpty())

        firstSaveGate.complete(Result.success(Unit))
        runCurrent()
        assertEquals(listOf<String?>("fast", "fast"), sentTiers)
        assertTrue(appliedTiers.isEmpty())

        secondSaveGate.complete(Result.success(Unit))
        runCurrent()
        assertEquals(1, maxInFlight)
        assertEquals(listOf<String?>("fast"), appliedTiers)
        assertEquals("fast", sentTiers.last())
    }
}
