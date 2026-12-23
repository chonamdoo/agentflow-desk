package com.agentflow.mobile.core.model

import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WorkTaskModelsTest {
    private fun task(status: WorkTaskStatus, reason: String? = null, activity: String? = null) =
        WorkTask(id = status.wire, title = "작업", status = status, reason = reason, activity = activity)

    private fun board(vararg statuses: WorkTaskStatus) =
        WorkTaskBoard("pm", "1", 0, statuses.map { task(it) }.toImmutableList())

    @Test
    fun anUnknownStatusOrReasonIsShownAsNeedingReview() {
        assertEquals(WorkTaskStatus.NEEDS_REVIEW, WorkTaskStatus.fromWire("brand_new"))
        assertEquals(WorkTaskStatus.NEEDS_REVIEW, WorkTaskStatus.fromWire(null))
        assertEquals("확인 필요", task(WorkTaskStatus.NEEDS_REVIEW, reason = "brand_new").note)
    }

    @Test
    fun onlyTasksThatCanStillRunAreUnfinished() {
        listOf(WorkTaskStatus.WAITING, WorkTaskStatus.RUNNING, WorkTaskStatus.NEEDS_REVIEW, WorkTaskStatus.PAUSED)
            .forEach { assertTrue(task(it).isUnfinished) }
        assertTrue(task(WorkTaskStatus.FAILED, reason = "turn_failed").isUnfinished)
        listOf(WorkTaskStatus.NOT_STARTED, WorkTaskStatus.DONE).forEach { assertFalse(task(it).isUnfinished) }
        listOf("withdrawn", "run_failed", "start_failed", "cancelled")
            .forEach { assertFalse(task(WorkTaskStatus.FAILED, reason = it).isUnfinished) }
    }

    @Test
    fun theStripNamesTheMostUrgentState() {
        assertEquals("확인 필요 1 · 작업 3개", board(WorkTaskStatus.RUNNING, WorkTaskStatus.NEEDS_REVIEW, WorkTaskStatus.PAUSED).stripLabel)
        assertEquals("작업 2개 진행 중", board(WorkTaskStatus.RUNNING, WorkTaskStatus.RUNNING, WorkTaskStatus.PAUSED).stripLabel)
        assertEquals("멈춘 작업 1개", board(WorkTaskStatus.PAUSED, WorkTaskStatus.DONE).stripLabel)
        assertEquals("작업 2개", board(WorkTaskStatus.DONE, WorkTaskStatus.DONE).stripLabel)
        assertFalse(board(WorkTaskStatus.NOT_STARTED, WorkTaskStatus.NOT_STARTED).isShown)
        assertTrue(board(WorkTaskStatus.NOT_STARTED, WorkTaskStatus.WAITING).isShown)
        val proposed = WorkTaskBoard("pm", "1", 0, persistentListOf(task(WorkTaskStatus.NOT_STARTED, reason = "plan_not_approved")))
        assertTrue(proposed.isShown)
        assertEquals("승인할 계획 · 작업 1개", proposed.stripLabel)
        assertTrue(proposed.waiting.isEmpty())
    }

    @Test
    fun elapsedTimeRunsUntilTheTaskEnds() {
        val running = task(WorkTaskStatus.RUNNING).copy(startedAtEpochMs = 0L)
        assertEquals("6분", running.elapsedLabel(6 * 60_000L))
        assertEquals("4분", running.copy(endedAtEpochMs = 4 * 60_000L).elapsedLabel(60 * 60_000L))
        assertNull(task(WorkTaskStatus.WAITING).elapsedLabel(1L))
    }

    @Test
    fun onlyRequestsThatAreCompleteInTheListCanBeAnswered() {
        fun request(type: WorkTaskRequestType) = WorkTaskRequest("wreq-1", type, "제목", persistentListOf(SessionQuestionOption("a", "가")))
        assertEquals("answer", request(WorkTaskRequestType.QUESTION).question?.id)
        assertEquals("choice", request(WorkTaskRequestType.SEND_CHECK).question?.id)
        assertEquals(
            listOf("sent", "not_sent"),
            request(WorkTaskRequestType.SEND_CHECK).copy(options = persistentListOf()).question?.options?.map { it.id },
        )
        listOf(WorkTaskRequestType.RESULT, WorkTaskRequestType.SEND, WorkTaskRequestType.UNKNOWN).forEach {
            assertNull(request(it).question)
        }
    }
}
