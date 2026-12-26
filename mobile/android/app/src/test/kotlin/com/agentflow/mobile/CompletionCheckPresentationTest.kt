package com.agentflow.mobile

import com.agentflow.mobile.core.model.AutomaticReturn
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CompletionCheck
import com.agentflow.mobile.core.model.CompletionCheckFailure
import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.withUsage
import com.agentflow.mobile.ui.screens.CompletionCheckPresentation
import com.agentflow.mobile.ui.screens.CompletionCheckRow
import com.agentflow.mobile.ui.screens.CompletionCheckTone
import com.agentflow.mobile.ui.screens.automaticReturnText
import com.agentflow.mobile.ui.screens.completionCheckPresentation
import com.agentflow.mobile.ui.screens.sessionTranscriptRows
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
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

    private fun cost(count: String, amount: String) = listOf(
        CompletionCheckRow("저절로 이어 한 횟수", null, count),
        CompletionCheckRow("그동안 쓴 양", "이 대화의 합계만 알 수 있어요.".takeIf { amount == "모름" }, amount),
    )

    @Test
    fun everyRunningStateHasItsOwnWords() {
        fun shown(state: String, stopDetail: String? = null, returned: Int = 0) = completionCheckPresentation(
            CompletionCheck("cc_1", state = state, stopDetail = stopDetail, returnedCount = returned, maxReturns = 3),
        ).also { assertEquals(CompletionCheckTone.RUNNING, it.tone) }
        assertEquals("검사를 기다리고 있어요", shown("check_pending").title)
        assertEquals("대기", shown("check_pending").badge)
        assertEquals("앞선 검사가 끝나기를 기다리고 있어요", shown("check_pending", "check_group_unverified").title)

        val first = shown("check_running")
        assertEquals("검사하는 중이에요", first.title)
        assertEquals("답변이 끝나서 정해 둔 명령을 실행해요.", first.detail)
        assertEquals("진행 중", first.badge)
        assertEquals(emptyList<CompletionCheckRow>(), first.cost)
        assertEquals("봇이 고친 뒤 정해 둔 명령을 다시 실행해요.", shown("check_running", returned = 1).detail)

        assertEquals("실패한 검사를 봇에게 돌려주고 있어요", shown("retry_queued", returned = 1).title)
        val fixing = shown("retry_running", returned = 1)
        assertEquals("실패한 검사를 고치고 있어요", fixing.title)
        assertEquals(cost("1번 / 최대 3번", "모름"), fixing.cost)
    }

    @Test
    fun aRunningCheckNamesTheEarlierFailureAndInventsNoNumbers() {
        val running = completionCheckPresentation(
            CompletionCheck("cc_1", state = "retry_running", failures = persistentListOf(failure)),
        )
        assertEquals("지난번에 1개가 실패했어요. 고친 뒤 다시 검사해요.", running.detail)
        assertEquals(listOf(CompletionCheckRow("pnpm test", "지난번 결과 · 종료 코드 1", "실패")), running.failures)
        assertEquals(cost("모름", "모름"), running.cost)
    }

    @Test
    fun aPassedCheckSaysHowManyFixesItTook() {
        val clean = reported("passed")
        assertEquals("검사 통과", clean.title)
        assertNull(clean.detail)
        assertEquals(cost("0번", "없음"), clean.cost)

        val fixed = reported("passed", returned = 2)
        assertEquals("검사 통과", fixed.title)
        assertEquals("두 번 고친 뒤 통과했어요.", fixed.detail)
        assertEquals("통과", fixed.badge)
        assertEquals(CompletionCheckTone.PASSED, fixed.tone)
        assertEquals(cost("2번", "모름"), fixed.cost)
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
        assertEquals("바뀐 것이 없어 멈췄어요. 어떻게 할지 말해 주세요.", failed.detail)
        assertEquals("실패", failed.badge)
        assertEquals(CompletionCheckTone.FAILED, failed.tone)
        assertEquals(
            listOf(
                CompletionCheckRow("pnpm test", "마지막 결과 · 종료 코드 1", "실패"),
                CompletionCheckRow("sleep 900", "마지막 결과 · 시간이 넘었어요", "실패"),
                CompletionCheckRow("make", "마지막 결과", "실패"),
            ),
            failed.failures,
        )
        assertEquals(cost("1번", "모름"), failed.cost)
        assertEquals(
            "세 번 고쳤지만 통과하지 못해서 멈췄어요. 어떻게 할지 말해 주세요.",
            reported("failed", "limit_reached", returned = 3).detail,
        )
    }

    @Test
    fun theAmountIsANumberOnlyWhenTheServerKnowsIt() {
        fun amount(usage: CompletionCheckUsage?, returned: Int? = 2) = completionCheckPresentation(
            CompletionCheck("cc_1", state = "reported", status = "passed", returnedCount = returned, usage = usage),
        ).cost.last()
        val title = "그동안 쓴 양"
        assertEquals(CompletionCheckRow(title, null, "토큰 18,400 · 약 $0.31"), amount(CompletionCheckUsage(2, 0, 18_400, 0.3126)))
        assertEquals(CompletionCheckRow(title, null, "토큰 9,100 · $0.01 미만"), amount(CompletionCheckUsage(2, 0, 9_100, 0.004)))
        assertEquals(CompletionCheckRow(title, null, "토큰 0 · 약 $0.00"), amount(CompletionCheckUsage(2, 0, 0, 0.0)))
        assertEquals(CompletionCheckRow(title, null, "토큰 9,100"), amount(CompletionCheckUsage(2, 0, 9_100)))
        assertEquals(CompletionCheckRow(title, "아직 받지 못한 기록이 있어요.", "모름"), amount(CompletionCheckUsage(2)))
        val partial = CompletionCheckRow(title, "1개 턴은 모름", "토큰 9,100 · 약 $0.15")
        assertEquals(partial, amount(CompletionCheckUsage(2, 1, 9_100, 0.15)))
        assertEquals(CompletionCheckRow(title, "이 대화의 합계만 알 수 있어요.", "모름"), amount(null))
        assertEquals(CompletionCheckRow(title, "이 대화의 합계만 알 수 있어요.", "모름"), amount(null, returned = null))
        assertEquals(CompletionCheckRow(title, null, "없음"), amount(null, returned = 0))
    }

    @Test
    fun theConversationTotalIsShownOnlyOnTheOneResultItBelongsTo() {
        fun check(id: String, vararg turns: String) = CompletionCheck(id, autoTurnIds = turns.toList().toImmutableList())
        fun shown(usage: CompletionCheckUsage?, vararg checks: CompletionCheck) =
            persistentListOf(*checks).withUsage(usage).map { it.usage }
        val two = CompletionCheckUsage(2, 0, 18_400)
        val one = CompletionCheckUsage(1, 0, 9_100)
        assertEquals(listOf(null, two), shown(two, check("cc_0"), check("cc_1", "t-2", "t-3")))
        assertEquals(listOf(null), shown(two, check("cc_1", "t-2", "t-2")))
        assertEquals(listOf(null), shown(one, check("cc_1", "t-2", "t-3")))
        assertEquals(listOf(null), shown(null, check("cc_1", "t-2")))
        assertEquals(listOf(null), shown(one, check("cc_1")))
        assertEquals(listOf(null, null), shown(two, check("cc_1", "t-2"), check("cc_2", "t-3")))
        assertEquals(listOf(null, null), shown(one, check("cc_1", "t-2"), check("cc_2", "t-queued")))
    }

    @Test
    fun anAmountStillBeingReadIsNotCalledUnknown() {
        fun check(id: String, returned: Int?, vararg turns: String) = CompletionCheck(
            id,
            state = "reported",
            status = "passed",
            returnedCount = returned,
            autoTurnIds = turns.toList().toImmutableList(),
        )
        fun shown(usage: CompletionCheckUsage?, vararg checks: CompletionCheck) =
            persistentListOf(*checks).withUsage(usage, isLoading = true)
                .map { completionCheckPresentation(it).cost.last().let { row -> row.note to row.value } }
        val loading = null to "불러오는 중…"
        val unknown = "이 대화의 합계만 알 수 있어요." to "모름"
        val one = check("cc_1", 1, "t-2")
        assertEquals(listOf(null to "없음", loading), shown(null, check("cc_0", 0), one))
        assertEquals(listOf(loading), shown(CompletionCheckUsage(2, 0, 18_400), one))
        assertEquals(listOf(loading), shown(CompletionCheckUsage(1), one))
        assertEquals(listOf(null to "토큰 9,100"), shown(CompletionCheckUsage(1, 0, 9_100), one))
        assertEquals(listOf(unknown, unknown), shown(null, one, check("cc_2", 1, "t-3")))
    }

    @Test
    fun aTurnWithoutUnattendedWritesIsNotShownAsAnError() {
        val limited = reported("failed", "retry_unavailable", stopDetail = "unattended_write_unavailable")
        assertEquals("검사 실패", limited.title)
        assertEquals(CompletionCheckTone.NEUTRAL, limited.tone)
        assertEquals("자동으로 고치지 않았어요. 이어서 말하면 고칠 수 있어요.", limited.detail)
    }

    @Test
    fun aCommandThatFailedStaysMarkedFailedWhenTheCardIsNotRed() {
        val limited = completionCheckPresentation(
            CompletionCheck(
                id = "cc_1",
                state = "reported",
                status = "failed",
                reason = "retry_unavailable",
                stopDetail = "unattended_write_unavailable",
                returnedCount = 0,
                failures = persistentListOf(failure),
            ),
        )
        assertEquals(CompletionCheckTone.NEUTRAL, limited.tone)
        assertEquals(listOf(CompletionCheckRow("pnpm test", "마지막 결과 · 종료 코드 1", "실패")), limited.failures)
    }

    @Test
    fun everyReasonAndEveryStopHasItsOwnWords() {
        val reasons = mapOf(
            "interrupted" to "중간에 끊겼어요.",
            "approval_required" to "검사 명령이 바뀌어서 멈췄어요. 웹의 프로젝트 설정에서 새 명령을 보고 다시 승인해 주세요.",
            "remote_host" to "원격 프로젝트에서는 아직 검사하지 않아요.",
            "check_error" to "검사를 시작하지 못했어요.",
        )
        reasons.forEach { (reason, words) -> assertEquals(reason, words, reported("not_run", reason).detail) }
        val stops = mapOf(
            "user_message" to "새 메시지를 보내서 멈췄어요.",
            "cancel" to "취소해서 멈췄어요.",
            "estop" to "비상 정지로 멈췄어요.",
            "project_paused" to "프로젝트를 멈춰서 검사도 멈췄어요.",
            "provider_disabled" to "프로바이더를 꺼서 멈췄어요.",
            "usage_limit" to "사용량 한도에 닿아 멈췄어요.",
            "policy_denied" to "권한 규칙 때문에 멈췄어요.",
            "approval_changed" to "검사 명령이나 승인이 바뀌어서 멈췄어요. 웹의 프로젝트 설정에서 명령을 보고 다시 승인해 주세요.",
            "feature_disabled" to "기능이 꺼져서 멈췄어요.",
        )
        stops.forEach { (stop, words) ->
            val stopped = reported("not_run", "stopped", stoppedBy = stop)
            assertEquals(stop, words, stopped.detail)
            assertEquals(stop, emptyList<CompletionCheckRow>(), stopped.cost)
        }
        assertEquals(cost("2번", "모름"), reported("not_run", "interrupted", returned = 2).cost)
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
        unknown.forEach { assertEquals(CompletionCheckPresentation("실행하지 못함"), it) }
        assertEquals("안 함", unknown.first().badge)
    }

    @Test
    fun anAutomaticLineNamesItsTurnOnlyWhenTheOrderIsKnown() {
        assertEquals("검사 결과를 봇에게 저절로 돌려줬어요 · 2번째", automaticReturnText(AutomaticReturn("u-3", 2)))
        assertEquals("검사 결과를 봇에게 저절로 돌려줬어요", automaticReturnText(AutomaticReturn("u-3")))
    }

    @Test
    fun resultsKeepTheirPlaceBetweenTheMessages() {
        val messages = listOf("u-1", "a-1", "a-2").map { ProjectSessionMessage(it, BotChatRole.ASSISTANT, it) }
        val checks = listOf(
            CompletionCheck("cc_0"),
            CompletionCheck("cc_1", afterMessageId = "a-1"),
            CompletionCheck("cc_2", afterMessageId = "gone"),
        )
        val returns = listOf(AutomaticReturn("u-2", 1, "a-1"), AutomaticReturn("u-3", 2, "a-2"), AutomaticReturn("u-9"))
        val rows = sessionTranscriptRows(messages, checks, returns)
        assertEquals(
            listOf(
                "completion-check-cc_0",
                "automatic-return-u-9",
                "u-1",
                "a-1",
                "completion-check-cc_1",
                "automatic-return-u-2",
                "a-2",
                "automatic-return-u-3",
                "completion-check-cc_2",
            ),
            rows.map { it.key },
        )
        assertEquals(listOf(0, 1, 2), rows.mapNotNull { it.messageIndex })
        assertEquals(listOf("u-1", "a-1", "a-2"), sessionTranscriptRows(messages, emptyList(), emptyList()).map { it.key })
    }
}
