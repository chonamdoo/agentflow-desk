package com.agentflow.mobile

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.EnsureProjectPmResult
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WORK_TASK_SESSION_PURPOSE
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskAnswerReceipt
import com.agentflow.mobile.core.model.WorkTaskCompletion
import com.agentflow.mobile.core.model.WorkTaskDetailSnapshot
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.WorkTaskListSnapshot
import com.agentflow.mobile.core.model.WorkTaskPmSummary
import com.agentflow.mobile.core.model.WorkTaskRequestContent
import com.agentflow.mobile.core.model.WorkTaskRequestDetail
import com.agentflow.mobile.core.model.WorkTaskRequestType
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.domain.repository.PmWorkTasksRepository
import com.agentflow.mobile.viewmodel.PmWorkTasksViewModel
import com.agentflow.mobile.viewmodel.WorkTaskListFilter
import com.agentflow.mobile.viewmodel.WorkTaskSessionLock
import com.agentflow.mobile.viewmodel.canMutateWorkTask
import com.agentflow.mobile.viewmodel.computeNewPmAnswerCount
import com.agentflow.mobile.viewmodel.filterWorkTasks
import com.agentflow.mobile.viewmodel.resolveWorkTaskSessionLock
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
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
class PmWorkTasksViewModelTest {
    private val dispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun host(
        id: String = "host-1",
        scope: String = MobileScope.MOBILE_STANDARD.wire,
    ) = HostProfile(
        id = id,
        displayName = "Host $id",
        baseUrl = "https://$id.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        environmentId = "env-$id",
        scope = scope,
        isActive = true,
        pairedAtEpochMs = 100L,
    )

    private fun task(
        id: String = "slice-mail",
        sessionId: String? = "session-mail",
        status: WorkTaskStatus = WorkTaskStatus.NEEDS_REVIEW,
        canPause: Boolean = true,
        canResume: Boolean = false,
    ) = WorkTaskItem(
        id = id,
        ref = id.removePrefix("slice-"),
        batchId = "plan-1",
        kind = "ad",
        title = "홍보 메일",
        status = status,
        rawStatus = status.wire,
        completion = WorkTaskCompletion.HUMAN_APPROVAL,
        sessionId = sessionId,
        canPause = canPause,
        canResume = canResume,
    )

    private fun listSnapshot(
        parentSessionId: String = "session-pm",
        projectId: String = "proj-1",
        revision: String = "rev-1",
        answerCount: Int = 2,
        tasks: List<WorkTaskItem> = listOf(task()),
    ) = WorkTaskListSnapshot(
        schema = "desk-work-tasks/1",
        sessionId = parentSessionId,
        projectId = projectId,
        revision = revision,
        pm = WorkTaskPmSummary(answerCount = answerCount),
        tasks = persistentListOf(*tasks.toTypedArray()),
    )

    private fun sendDetail(
        taskItem: WorkTaskItem = task(),
        requestId: String = "wreq-mail",
        requestSessionId: String = "session-mail",
    ) = WorkTaskDetailSnapshot(
        task = taskItem,
        request = WorkTaskRequestDetail(
            id = requestId,
            type = WorkTaskRequestType.SEND,
            rawType = "send",
            sessionId = requestSessionId,
            title = "홍보 메일 발송 승인",
            content = WorkTaskRequestContent.Send(
                connectorId = "team-mail",
                kind = "gmail",
                accountLabel = "홍보 메일",
                botId = "publisher",
                recipients = persistentListOf("press@example.com"),
                subject = "신청 안내",
                body = "내일 10시에 신청을 엽니다.",
            ),
        ),
    )

    private class FakeRepo(
        var listHandler: suspend (String) -> Result<WorkTaskListSnapshot> = { Result.failure(IllegalStateException("unused")) },
        var detailHandler: suspend (String, String) -> Result<WorkTaskDetailSnapshot> = { _, _ -> Result.failure(IllegalStateException("unused")) },
        var pauseHandler: suspend (String, String) -> Result<WorkTaskItem> = { _, _ -> Result.failure(IllegalStateException("unused")) },
        var resumeHandler: suspend (String, String) -> Result<WorkTaskItem> = { _, _ -> Result.failure(IllegalStateException("unused")) },
        var answerHandler: suspend (String, String, WorkTaskAnswer) -> Result<WorkTaskAnswerReceipt> = { _, reqId, _ ->
            Result.success(WorkTaskAnswerReceipt(reqId))
        },
    ) : PmWorkTasksRepository {
        val answerCalls = mutableListOf<Triple<String, String, WorkTaskAnswer>>()
        val pauseCalls = mutableListOf<Pair<String, String>>()
        val listCalls = mutableListOf<String>()

        override suspend fun ensureProjectPm(projectId: String): Result<EnsureProjectPmResult> =
            Result.failure(UnsupportedOperationException())

        override suspend fun listWorkTasks(sessionId: String): Result<WorkTaskListSnapshot> {
            listCalls.add(sessionId)
            return listHandler(sessionId)
        }

        override suspend fun getWorkTask(sessionId: String, taskId: String): Result<WorkTaskDetailSnapshot> =
            detailHandler(sessionId, taskId)

        override suspend fun pauseWorkTask(sessionId: String, taskId: String): Result<WorkTaskItem> {
            pauseCalls.add(sessionId to taskId)
            return pauseHandler(sessionId, taskId)
        }

        override suspend fun resumeWorkTask(sessionId: String, taskId: String): Result<WorkTaskItem> =
            resumeHandler(sessionId, taskId)

        override suspend fun answerWorkRequest(
            sessionId: String,
            requestId: String,
            answer: WorkTaskAnswer,
        ): Result<WorkTaskAnswerReceipt> {
            answerCalls.add(Triple(sessionId, requestId, answer))
            return answerHandler(sessionId, requestId, answer)
        }
    }

    @Test
    fun staleListResponseAfterHostOrProjectSwitchIsIgnored() = runTest(dispatcher) {
        val firstResponse = CompletableDeferred<Result<WorkTaskListSnapshot>>()
        val secondSnapshot = listSnapshot(parentSessionId = "pm-2", projectId = "proj-2", revision = "rev-2")
        val repo = FakeRepo(
            listHandler = { sid ->
                if (sid == "pm-1") firstResponse.await() else Result.success(secondSnapshot)
            },
        )
        val vm = PmWorkTasksViewModel(repo)
        vm.bind(host("host-1"), "pm-1", "proj-1", available = true, onPmSession = true)
        vm.saveScrollPosition("pm-1", 4, 120)
        advanceUntilIdle()

        vm.bind(host("host-2"), "pm-2", "proj-2", available = true, onPmSession = true)
        advanceUntilIdle()
        firstResponse.complete(Result.success(listSnapshot(parentSessionId = "pm-1", projectId = "proj-1", revision = "rev-1")))
        advanceUntilIdle()

        assertEquals("pm-2", vm.state.value.snapshot?.sessionId)
        assertEquals("rev-2", vm.state.value.snapshot?.revision)
        assertNull(vm.scrollPositionFor("pm-1"))
    }

    @Test
    fun newPmAnswerBadgeTracksOnlyWhileViewingTaskAndResetsOnPmReturn() = runTest(dispatcher) {
        var count = 2
        val repo = FakeRepo(
            listHandler = { Result.success(listSnapshot(answerCount = count, revision = "rev-$count")) },
            detailHandler = { _, _ -> Result.success(sendDetail()) },
        )
        val vm = PmWorkTasksViewModel(repo)
        vm.bind(host(), "session-pm", "proj-1", available = true, onPmSession = true)
        advanceUntilIdle()
        assertEquals(0, vm.state.value.newPmAnswerCount)

        vm.syncActiveSession("session-mail")
        advanceUntilIdle()
        count = 5
        vm.handleRealtimeUpdate(
            DeskRealtimeEvent.WorkTasksUpdated(
                action = "updated",
                projectId = "proj-1",
                sessionId = "session-pm",
                revision = "rev-5",
                timestampEpochMs = 1L,
            ),
        )
        advanceUntilIdle()
        assertEquals(3, vm.state.value.newPmAnswerCount)

        vm.handleRealtimeUpdate(
            DeskRealtimeEvent.WorkTasksUpdated(
                action = "updated",
                projectId = "proj-other",
                sessionId = "pm-other",
                revision = "rev-99",
                timestampEpochMs = 2L,
            ),
        )
        advanceUntilIdle()
        assertEquals(3, vm.state.value.newPmAnswerCount)

        vm.syncActiveSession("session-pm")
        assertEquals(0, vm.state.value.newPmAnswerCount)
        assertEquals(0, computeNewPmAnswerCount(2, 5))
    }

    @Test
    fun guardsBlockMisdirectedAnswersAndMutations() = runTest(dispatcher) {
        val repo = FakeRepo(
            listHandler = { Result.success(listSnapshot()) },
            detailHandler = { _, _ -> Result.success(sendDetail()) },
        )
        val vm = PmWorkTasksViewModel(repo)
        vm.bind(host(scope = MobileScope.MOBILE_READONLY.wire), "session-pm", "proj-1", available = true, onPmSession = false)
        vm.openTask("slice-mail")
        advanceUntilIdle()

        vm.answerRequest("session-mail", "wreq-mail", WorkTaskAnswer.Approve, offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        vm.pauseTask("slice-mail", offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        advanceUntilIdle()
        assertTrue(repo.answerCalls.isEmpty())
        assertTrue(repo.pauseCalls.isEmpty())

        vm.bind(host(scope = MobileScope.MOBILE_STANDARD.wire), "session-pm", "proj-1", available = true, onPmSession = false)
        vm.openTask("slice-mail")
        advanceUntilIdle()

        vm.answerRequest("session-other", "wreq-mail", WorkTaskAnswer.Approve, offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        vm.answerRequest("session-mail", "wreq-mail", WorkTaskAnswer.Approve, offline = true, estopActive = false, hostMode = HostMode.NORMAL)
        vm.answerRequest("session-mail", "wreq-mail", WorkTaskAnswer.Approve, offline = false, estopActive = true, hostMode = HostMode.NORMAL)
        vm.openPastAttempt("slice-mail", "session-attempt-1")
        vm.answerRequest("session-attempt-1", "wreq-mail", WorkTaskAnswer.Approve, offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        vm.pauseTask("slice-mail", offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        advanceUntilIdle()
        assertTrue(repo.answerCalls.isEmpty())
        assertTrue(repo.pauseCalls.isEmpty())

        assertFalse(
            canMutateWorkTask(
                writable = true,
                offline = false,
                authExpired = false,
                estopActive = false,
                hostMode = HostMode.QUARANTINE,
                isPastAttempt = false,
                inFlight = false,
                taskFlag = true,
            ),
        )
        assertEquals(
            listOf("slice-unknown"),
            filterWorkTasks(
                listOf(
                    task(id = "slice-run", status = WorkTaskStatus.RUNNING),
                    task(id = "slice-unknown", status = WorkTaskStatus.UNKNOWN),
                ),
                WorkTaskListFilter.NEEDS_REVIEW,
            ).map { it.id },
        )
    }

    @Test
    fun seedSnapshotIgnoresOtherProjectAndPreservesIndependentScrollPositions() = runTest(dispatcher) {
        val repo = FakeRepo(listHandler = { Result.success(listSnapshot()) })
        val vm = PmWorkTasksViewModel(repo)
        vm.bind(host(), "session-pm", "proj-1", available = true, onPmSession = true)
        advanceUntilIdle()

        vm.saveScrollPosition("session-pm", 3, 40)
        vm.saveScrollPosition("session-mail", 8, 95)
        assertEquals(3 to 40, vm.scrollPositionFor("session-pm"))
        assertEquals(8 to 95, vm.scrollPositionFor("session-mail"))

        vm.seedSnapshot(listSnapshot(parentSessionId = "session-pm", projectId = "proj-wrong", revision = "rev-bad"))
        assertEquals("proj-1", vm.state.value.snapshot?.projectId)
    }

    @Test
    fun realtimeRefreshDuringActionDoesNotDropPauseOrAnswerResultAndAllowsRetry() = runTest(dispatcher) {
        val pauseDeferred = CompletableDeferred<Result<WorkTaskItem>>()
        val answerDeferred = CompletableDeferred<Result<WorkTaskAnswerReceipt>>()
        val detailDeferred = CompletableDeferred<Result<WorkTaskDetailSnapshot>>()
        var listRevision = "rev-1"
        val repo = FakeRepo(
            listHandler = { Result.success(listSnapshot(revision = listRevision)) },
            detailHandler = { _, _ ->
                if (listRevision == "rev-1") Result.success(sendDetail()) else detailDeferred.await()
            },
            pauseHandler = { _, _ -> pauseDeferred.await() },
            answerHandler = { _, _, _ -> answerDeferred.await() },
        )
        val vm = PmWorkTasksViewModel(repo)
        vm.bind(host(), "session-pm", "proj-1", available = true, onPmSession = false)
        vm.openTask("slice-mail")
        advanceUntilIdle()

        vm.pauseTask("slice-mail", offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        vm.answerRequest("session-mail", "wreq-mail", WorkTaskAnswer.Approve, offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        advanceUntilIdle()
        assertTrue("slice-mail" in vm.state.value.inFlightTaskIds)
        assertTrue("wreq-mail" in vm.state.value.inFlightRequestIds)

        listRevision = "rev-2"
        vm.handleRealtimeUpdate(
            DeskRealtimeEvent.WorkTasksUpdated(
                action = "updated",
                projectId = "proj-1",
                sessionId = "session-pm",
                revision = "rev-2",
                timestampEpochMs = 10L,
            ),
        )
        advanceUntilIdle()

        pauseDeferred.complete(Result.failure(IllegalStateException("pause_failed")))
        answerDeferred.complete(Result.failure(IllegalStateException("answer_failed")))
        detailDeferred.complete(Result.success(sendDetail()))
        advanceUntilIdle()

        assertFalse("slice-mail" in vm.state.value.inFlightTaskIds)
        assertFalse("wreq-mail" in vm.state.value.inFlightRequestIds)
        assertEquals("answer_failed", vm.state.value.actionError)

        vm.pauseTask("slice-mail", offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        vm.answerRequest("session-mail", "wreq-mail", WorkTaskAnswer.Approve, offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        advanceUntilIdle()
        assertEquals(2, repo.pauseCalls.size)
        assertEquals(2, repo.answerCalls.size)
    }

    @Test
    fun actionResponseAfterHostSwitchIsDroppedWithoutLeakingErrorOrInFlight() = runTest(dispatcher) {
        val answerDeferred = CompletableDeferred<Result<WorkTaskAnswerReceipt>>()
        val repo = FakeRepo(
            listHandler = { sid ->
                Result.success(
                    listSnapshot(
                        parentSessionId = sid,
                        projectId = if (sid == "pm-1") "proj-1" else "proj-2",
                        revision = "rev-$sid",
                    ),
                )
            },
            detailHandler = { _, _ -> Result.success(sendDetail()) },
            answerHandler = { _, _, _ -> answerDeferred.await() },
        )
        val vm = PmWorkTasksViewModel(repo)
        vm.bind(host("host-1"), "pm-1", "proj-1", available = true, onPmSession = false)
        vm.openTask("slice-mail")
        advanceUntilIdle()

        vm.answerRequest("session-mail", "wreq-mail", WorkTaskAnswer.Approve, offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        advanceUntilIdle()

        vm.bind(host("host-2"), "pm-2", "proj-2", available = true, onPmSession = false)
        advanceUntilIdle()
        answerDeferred.complete(Result.failure(IllegalStateException("stale_host_error")))
        advanceUntilIdle()

        assertEquals("pm-2", vm.state.value.parentSessionId)
        assertNull(vm.state.value.actionError)
        assertTrue(vm.state.value.inFlightRequestIds.isEmpty())
    }

    @Test
    fun initialListFailureKeepsAvailabilityForRetryRecovery() = runTest(dispatcher) {
        val retryDeferred = CompletableDeferred<Result<WorkTaskListSnapshot>>()
        var attempt = 0
        val repo = FakeRepo(
            listHandler = {
                attempt += 1
                if (attempt == 1) Result.failure(IllegalStateException("network_down"))
                else retryDeferred.await()
            },
        )
        val vm = PmWorkTasksViewModel(repo)
        vm.bind(host(), "session-pm", "proj-1", available = true, onPmSession = true)
        advanceUntilIdle()

        assertTrue(vm.state.value.available)
        assertNull(vm.state.value.snapshot)
        assertEquals("network_down", vm.state.value.loadError)

        vm.refresh()
        assertTrue(vm.state.value.isLoading)
        assertEquals("network_down", vm.state.value.loadError)

        retryDeferred.complete(Result.success(listSnapshot(revision = "rev-ok")))
        advanceUntilIdle()
        assertFalse(vm.state.value.isLoading)
        assertNull(vm.state.value.loadError)
        assertEquals("rev-ok", vm.state.value.snapshot?.revision)
    }

    @Test
    fun resolveWorkTaskSessionLockFailsClosedForUnverifiedAndPastAttempts() = runTest(dispatcher) {
        val repo = FakeRepo(
            listHandler = { Result.success(listSnapshot(tasks = listOf(task(id = "slice-mail", sessionId = "session-mail-2")))) },
            detailHandler = { _, _ -> Result.failure(IllegalStateException("detail_500")) },
        )
        val vm = PmWorkTasksViewModel(repo)
        val workChildCurrent = ProjectSessionSummary(
            sessionId = "session-mail-2",
            projectId = "proj-1",
            title = "홍보 메일",
            status = "idle",
            purpose = WORK_TASK_SESSION_PURPOSE,
            parentSessionId = "session-pm",
        )
        val workChildPast = workChildCurrent.copy(sessionId = "session-mail-1")
        val workChildNoParent = workChildCurrent.copy(parentSessionId = null)
        val normalSession = ProjectSessionSummary(
            sessionId = "session-normal",
            projectId = "proj-1",
            title = "일반 대화",
            status = "idle",
        )

        assertEquals(WorkTaskSessionLock.NONE, resolveWorkTaskSessionLock(normalSession, true, vm.state.value, "session-normal"))
        assertEquals(WorkTaskSessionLock.UNVERIFIED, resolveWorkTaskSessionLock(workChildNoParent, true, vm.state.value, "session-mail-2"))
        assertEquals(WorkTaskSessionLock.UNVERIFIED, resolveWorkTaskSessionLock(workChildCurrent, true, vm.state.value, "session-mail-2"))

        vm.bind(host(), "session-pm", "proj-1", available = true, onPmSession = false)
        advanceUntilIdle()
        assertEquals(WorkTaskSessionLock.NONE, resolveWorkTaskSessionLock(workChildCurrent, true, vm.state.value, "session-mail-2"))
        assertEquals(WorkTaskSessionLock.PAST_ATTEMPT, resolveWorkTaskSessionLock(workChildPast, true, vm.state.value, "session-mail-1"))

        vm.openTask("slice-mail")
        advanceUntilIdle()
        assertEquals("detail_500", vm.state.value.detailError)
        repo.detailHandler = { _, _ -> Result.success(sendDetail(requestSessionId = "session-mail-2")) }
        vm.loadDetail("slice-mail")
        advanceUntilIdle()
        assertNull(vm.state.value.detailError)

        repo.detailHandler = { _, _ -> Result.failure(IllegalStateException("offline")) }
        vm.loadDetail("slice-mail")
        advanceUntilIdle()
        val next = CompletableDeferred<Result<WorkTaskDetailSnapshot>>()
        repo.detailHandler = { _, _ -> next.await() }
        vm.loadDetail("slice-mail")
        advanceUntilIdle()
        assertEquals("wreq-mail", vm.state.value.activeDetail?.request?.id)
        assertEquals("offline", vm.state.value.detailError)
        vm.answerRequest("session-mail-2", "wreq-mail", WorkTaskAnswer.Approve, offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        advanceUntilIdle()
        assertTrue(repo.answerCalls.isEmpty())
        next.complete(Result.success(sendDetail(requestId = "wreq-new", requestSessionId = "session-mail-2")))
        advanceUntilIdle()
        assertNull(vm.state.value.detailError)
        assertEquals("wreq-new", vm.state.value.activeDetail?.request?.id)

        vm.answerRequest("session-mail-1", "wreq-new", WorkTaskAnswer.Approve, offline = false, estopActive = false, hostMode = HostMode.NORMAL)
        advanceUntilIdle()
        assertTrue(repo.answerCalls.isEmpty())
    }
}
