package com.agentflow.mobile

import com.agentflow.mobile.core.model.AfActionAnswer
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceImage
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.domain.mvi.ActionButtonState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.mvi.WorkActionWait
import com.agentflow.mobile.domain.repository.AfActionRepository
import com.agentflow.mobile.domain.repository.EvidenceImageRepository
import com.agentflow.mobile.domain.repository.EvidenceRepository
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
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
class WorkActionOrderTest {
    private val dispatcher = StandardTestDispatcher()
    private val approve = AfActionRef(0, "approve", "승인", "k-approve")
    private val write = AfActionRef(1, "decide", "쓰기", "k-write", takesText = true)
    private val accepted = ApprovalOutcome("r1", true, AfExitCode.OK, true, "접수됨")

    private val sent = mutableListOf<Pair<String, AfActionRef>>()
    private val answers = mutableMapOf<String, CompletableDeferred<Result<ApprovalOutcome>>>()
    private val reads = mutableListOf<Pair<EvidenceTarget, CompletableDeferred<Result<EvidenceDetail>>>>()

    private val viewModel by lazy {
        EvidenceViewModel(
            object : EvidenceRepository {
                override suspend fun loadEvidence(target: EvidenceTarget): Result<EvidenceDetail> {
                    val read = CompletableDeferred<Result<EvidenceDetail>>()
                    reads += target to read
                    return read.await()
                }
            },
            object : AfActionRepository {
                override suspend fun act(
                    target: EvidenceTarget,
                    action: AfActionRef,
                    answer: AfActionAnswer,
                ): Result<ApprovalOutcome> {
                    sent += target.runId to action
                    return answers.getOrPut(target.runId) { CompletableDeferred() }.await()
                }
            },
            object : EvidenceImageRepository {
                override suspend fun load(visual: VisualEvidence) = Result.failure<EvidenceImage>(IllegalStateException())
            },
        )
    }

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun target(
        run: String = "r1",
        state: CardState = CardState.NEEDS_YOU,
        actions: List<AfActionRef> = listOf(approve, write),
    ) = EvidenceTarget(run, "p1", "작업", state, null, "sha", actions)

    private fun attempt(run: String = "r1") = viewModel.state.value.attempts[run]

    private fun detail(target: EvidenceTarget) = EvidenceDetail(target, emptyList(), null, emptyList(), null)

    private fun shownRun() = (viewModel.state.value.detail as? Loadable.Loaded)?.value?.target?.runId

    private fun TestScope.act(target: EvidenceTarget, action: AfActionRef = approve) {
        viewModel.act(target, action, AfActionAnswer())
        runCurrent()
    }

    private fun TestScope.answer(outcome: Result<ApprovalOutcome>, run: String = "r1") {
        answers.getValue(run).complete(outcome)
        runCurrent()
        answers.remove(run)
    }

    private fun TestScope.snapshot(vararg evidence: EvidenceTarget) {
        viewModel.onSnapshot(evidence.toList())
        runCurrent()
    }

    @Test
    fun aSentActionStaysOffUntilTheServerShowsTheChange() = runTest(dispatcher) {
        act(target())
        snapshot(target())
        assertTrue(attempt()?.button is ActionButtonState.Submitting)
        answer(Result.success(accepted))
        snapshot(target())
        snapshot()
        assertEquals(true, attempt()?.isWaiting)
        act(target(), write)
        assertEquals(listOf("r1" to approve), sent)

        val moved = write.copy(index = 0)
        snapshot(target(actions = listOf(moved)))
        assertNull(attempt())
        act(target(actions = listOf(moved)), moved)
        assertEquals("r1" to moved, sent.last())

        answer(Result.success(accepted))
        snapshot(target(state = CardState.WORKING, actions = listOf(moved)))
        assertNull(attempt())
    }

    @Test
    fun readingTheRunAgainWhileAnAnswerIsOnItsWayKeepsTheButtonsOff() = runTest(dispatcher) {
        viewModel.load(target())
        act(target())
        viewModel.load(target())
        runCurrent()
        assertTrue(attempt()?.button is ActionButtonState.Submitting)
        act(target())
        assertEquals(1, sent.size)
    }

    @Test
    fun anUnchangedRunStopsReadingAndAPersonCanReadAgain() = runTest(dispatcher) {
        var refreshes = 0
        val shell = launch {
            viewModel.rereads.collect {
                refreshes++
                if (refreshes % 2 == 0) viewModel.onSnapshot(listOf(target()))
            }
        }
        act(target())
        answer(Result.success(accepted))
        advanceTimeBy(120_000)
        runCurrent()
        assertEquals(7, refreshes)
        assertEquals(WorkActionWait.UNCONFIRMED, attempt()?.wait)
        act(target())
        assertEquals(1, sent.size)

        viewModel.reread("r1")
        assertEquals(WorkActionWait.ASKED, attempt()?.wait)
        runCurrent()
        assertEquals(8, refreshes)
        assertNull(attempt())
        act(target())
        assertEquals(2, sent.size)
        shell.cancel()
    }

    @Test
    fun aRefusalOpensTheButtonsWhileAnUnknownOutcomeWaits() = runTest(dispatcher) {
        act(target())
        answer(Result.success(ApprovalOutcome("r1", false, AfExitCode.REFUSED, false, "권한이 없어요")))
        assertEquals(ActionButtonState.Refused("권한이 없어요", AfExitCode.REFUSED), attempt()?.button)
        assertEquals(false, attempt()?.isWaiting)

        for (unknown in listOf<Result<ApprovalOutcome>>(
            Result.failure(IllegalStateException("끊김")),
            Result.success(ApprovalOutcome("r1", false, AfExitCode.IO_OR_CORRUPT, true, "시간 초과")),
        )) {
            act(target())
            answer(unknown)
            assertTrue(attempt()?.button is ActionButtonState.Refused)
            snapshot(target())
            assertEquals(true, attempt()?.isWaiting)
            snapshot(target(state = CardState.WORKING))
            assertEquals(false, attempt()?.isWaiting)
            assertTrue(attempt()?.button is ActionButtonState.Refused)
        }
    }

    @Test
    fun lateAnswersOfOneRunDoNotTouchTheRunOnTheScreen() = runTest(dispatcher) {
        viewModel.unlock("r1")
        viewModel.load(target("r1"))
        runCurrent()
        val late = reads.single().second
        act(target("r1"))

        viewModel.unlock("r2")
        assertEquals(Loadable.Idle, viewModel.state.value.detail)
        viewModel.load(target("r2"))
        runCurrent()
        reads.last().second.complete(Result.success(detail(target("r2"))))
        runCurrent()
        late.complete(Result.success(detail(target("r1"))))
        answer(Result.success(accepted), "r1")
        assertEquals("r2", shownRun())
        assertNull(attempt("r2"))
        assertEquals(WorkActionWait.CONFIRMING, attempt("r1")?.wait)

        act(target("r2"))
        snapshot(target("r1", actions = listOf(write)), target("r2"))
        assertNull(attempt("r1"))
        assertTrue(attempt("r2")?.button is ActionButtonState.Submitting)
    }

    @Test
    fun aLateReadCannotReplaceTheNewerOne() = runTest(dispatcher) {
        viewModel.load(target())
        runCurrent()
        viewModel.load(target(state = CardState.WORKING))
        runCurrent()
        reads[1].second.complete(Result.success(detail(target(state = CardState.WORKING))))
        reads[0].second.complete(Result.failure(IllegalStateException("늦음")))
        advanceUntilIdle()
        assertEquals(CardState.WORKING, (viewModel.state.value.detail as Loadable.Loaded).value.target.cardState)
    }

    @Test
    fun theShownResultFollowsTheStateOfTheRun() = runTest(dispatcher) {
        viewModel.load(target())
        runCurrent()
        reads[0].second.complete(Result.success(detail(target())))
        runCurrent()
        snapshot(target())
        assertEquals(1, reads.size)

        snapshot(target(state = CardState.WORKING))
        assertEquals(2, reads.size)
        assertEquals("r1", shownRun())
        reads[1].second.complete(Result.failure(IllegalStateException("끊김")))
        runCurrent()
        assertEquals("r1", shownRun())

        snapshot(target(state = CardState.WORKING))
        reads[2].second.complete(Result.success(detail(target(state = CardState.WORKING))))
        runCurrent()
        snapshot(target(state = CardState.WORKING))
        assertEquals(3, reads.size)
        assertFalse(viewModel.state.value.detail is Loadable.Failed)
    }
}
