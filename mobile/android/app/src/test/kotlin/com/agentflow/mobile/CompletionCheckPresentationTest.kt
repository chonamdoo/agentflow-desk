package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CompletionCheck
import com.agentflow.mobile.core.model.CompletionCheckFailure
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.ui.screens.CompletionCheckTone
import com.agentflow.mobile.ui.screens.completionCheckPresentation
import com.agentflow.mobile.ui.screens.sessionTranscriptRows
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Test

class CompletionCheckPresentationTest {
    private val failure = CompletionCheckFailure("pnpm test", 1)

    private fun reported(
        status: String?,
        reason: String? = null,
        stoppedBy: String? = null,
        stopDetail: String? = null,
        returned: Int = 0,
    ) = completionCheckPresentation(
        CompletionCheck(
            id = "cc_1",
            state = "reported",
            status = status,
            reason = reason,
            stoppedBy = stoppedBy,
            stopDetail = stopDetail,
            returnedCount = returned,
            maxReturns = 3,
        ),
    )

    @Test
    fun everyRunningStateHasItsOwnWords() {
        fun title(state: String, stopDetail: String? = null) = completionCheckPresentation(
            CompletionCheck("cc_1", state = state, stopDetail = stopDetail, returnedCount = 1, maxReturns = 3),
        ).also { assertEquals(CompletionCheckTone.RUNNING, it.tone) }.title
        assertEquals("검사를 기다리는 중", title("check_pending"))
        assertEquals("앞선 검사가 아직 끝나지 않아 기다리는 중", title("check_pending", "check_group_unverified"))
        assertEquals("검사하는 중", title("check_running"))
        assertEquals("실패를 돌려보내는 중 (1/3)", title("retry_queued"))
        assertEquals("고치는 중 (1/3)", title("retry_running"))
    }

    @Test
    fun aRunningCheckNamesTheEarlierFailureAndInventsNoNumbers() {
        val running = completionCheckPresentation(
            CompletionCheck("cc_1", state = "retry_running", failures = persistentListOf(failure)),
        )
        assertEquals("고치는 중", running.title)
        assertEquals(listOf("지난번 실패한 명령: pnpm test (종료 코드 1)"), running.lines)
    }

    @Test
    fun aPassedCheckSaysHowManyFixesItTook() {
        assertEquals(emptyList<String>(), reported("passed").lines)
        val fixed = reported("passed", returned = 2)
        assertEquals("검사 통과", fixed.title)
        assertEquals(listOf("2번 고친 뒤 통과"), fixed.lines)
        assertEquals(CompletionCheckTone.PASSED, fixed.tone)
    }

    @Test
    fun aFailedCheckShowsTheReasonTheAutomaticTurnsAndTheCommands() {
        val failed = completionCheckPresentation(
            CompletionCheck(
                id = "cc_1",
                state = "reported",
                status = "failed",
                reason = "no_progress",
                returnedCount = 1,
                maxReturns = 3,
                failures = persistentListOf(
                    failure,
                    CompletionCheckFailure("sleep 900", timedOut = true),
                    CompletionCheckFailure("make"),
                ),
            ),
        )
        assertEquals("검사 실패", failed.title)
        assertEquals(CompletionCheckTone.FAILED, failed.tone)
        assertEquals(
            listOf(
                "바뀐 것이 없어 멈췄어요",
                "자동 턴 1번",
                "실패한 명령: pnpm test (종료 코드 1)",
                "실패한 명령: sleep 900 (시간 초과)",
                "실패한 명령: make",
            ),
            failed.lines,
        )
        assertEquals(listOf("3번 고쳤지만 통과하지 못했어요"), reported("failed", "limit_reached", returned = 3).lines)
    }

    @Test
    fun aTurnWithoutUnattendedWritesIsNotShownAsAnError() {
        val limited = reported("failed", "retry_unavailable", stopDetail = "unattended_write_unavailable")
        assertEquals("검사 실패", limited.title)
        assertEquals(CompletionCheckTone.NEUTRAL, limited.tone)
        assertEquals(listOf("자동으로 고치지 않았어요. 이어서 말하면 고칠 수 있어요"), limited.lines)
    }

    @Test
    fun everyReasonAndEveryStopHasItsOwnWords() {
        val reasons = mapOf(
            "interrupted" to "중간에 끊겼어요",
            "approval_required" to "검사 명령을 다시 승인해야 해요",
            "remote_host" to "원격 프로젝트에서는 아직 검사하지 않아요",
            "check_error" to "검사를 시작하지 못했어요",
        )
        reasons.forEach { (reason, words) -> assertEquals(reason, listOf(words), reported("not_run", reason).lines) }
        val stops = mapOf(
            "user_message" to "새 메시지를 보내서 멈췄어요",
            "cancel" to "취소해서 멈췄어요",
            "estop" to "비상 정지로 멈췄어요",
            "project_paused" to "프로젝트를 멈춰서 검사도 멈췄어요",
            "provider_disabled" to "프로바이더를 꺼서 멈췄어요",
            "usage_limit" to "사용량 한도에 닿아 멈췄어요",
            "policy_denied" to "권한 규칙 때문에 멈췄어요",
            "approval_changed" to "검사 명령이나 승인이 바뀌어 멈췄어요",
            "feature_disabled" to "기능이 꺼져서 멈췄어요",
        )
        stops.forEach { (stop, words) ->
            assertEquals(stop, listOf(words), reported("not_run", "stopped", stoppedBy = stop).lines)
        }
    }

    @Test
    fun unknownValuesReadAsNotRun() {
        val unknown = listOf(
            completionCheckPresentation(CompletionCheck("cc_1")),
            completionCheckPresentation(CompletionCheck("cc_1", state = "queued_elsewhere", status = "passed")),
            reported("skipped"),
            reported(null),
            reported("failed", "new_reason", returned = 1),
            reported("failed", "stopped", stoppedBy = "new_actor", returned = 1),
        )
        unknown.forEach {
            assertEquals("실행하지 못함", it.title)
            assertEquals(CompletionCheckTone.NEUTRAL, it.tone)
            assertEquals(emptyList<String>(), it.lines)
        }
    }

    @Test
    fun resultsKeepTheirPlaceBetweenTheMessages() {
        val messages = listOf("u-1", "a-1", "a-2").map { ProjectSessionMessage(it, BotChatRole.ASSISTANT, it) }
        val checks = listOf(
            CompletionCheck("cc_0"),
            CompletionCheck("cc_1", afterMessageId = "a-1"),
            CompletionCheck("cc_2", afterMessageId = "gone"),
        )
        val rows = sessionTranscriptRows(messages, checks)
        assertEquals(
            listOf("completion-check-cc_0", "u-1", "a-1", "completion-check-cc_1", "a-2", "completion-check-cc_2"),
            rows.map { it.key },
        )
        assertEquals(listOf(0, 1, 2), rows.mapNotNull { it.messageIndex })
        assertEquals(listOf("u-1", "a-1", "a-2"), sessionTranscriptRows(messages, emptyList()).map { it.key })
    }
}
