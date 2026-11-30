package com.agentflow.mobile

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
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
        val repo = object : ProjectSessionRepository {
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
        val repo = object : ProjectSessionRepository {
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
            object : ProjectSessionRepository {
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
        val repo = object : ProjectSessionRepository {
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
        val repo = object : ProjectSessionRepository {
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
        val repo = object : ProjectSessionRepository {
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
}
