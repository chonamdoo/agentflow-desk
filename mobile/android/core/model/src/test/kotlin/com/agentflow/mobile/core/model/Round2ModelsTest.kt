package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class Round2ModelsTest {
    private fun approval(id: String) = BotApprovalItem(
        approvalId = id, botId = "b", botDisplayName = "B", runId = "r", actionId = "a",
        descriptor = ActionDescriptor("t", ActionClass.FINANCIAL, "x", "sha", 1, false, false),
        botProseNote = "", createdAtEpochMs = 0, expiresAtEpochMs = 0,
    )

    @Test
    fun durationLabelUsesMinutesHoursDays() {
        assertEquals("1분 미만", DurationLabel.minutes(0))
        assertEquals("11분", DurationLabel.minutes(11))
        assertEquals("2시간", DurationLabel.minutes(125))
        assertEquals("3일", DurationLabel.minutes(60 * 24 * 3L))
    }

    @Test
    fun alertPolicyOnlyReturnsUnnotifiedAndDropsResolvedIds() {
        val pending = listOf(approval("a1"), approval("a2"))
        assertEquals(listOf("a2"), ApprovalAlertPolicy.newApprovals(pending, setOf("a1")).map { it.approvalId })
        assertEquals(setOf("a1"), ApprovalAlertPolicy.retain(pending, setOf("a1", "gone")))
    }

    @Test
    fun formPromptListsFilledFieldsOnly() {
        val fields = listOf(
            GenUiFormField("n", "가게 이름", "기본"),
            GenUiFormField("d", "소개"),
        )
        val text = GenUiFormPrompt.compose("가게 정보", fields, mapOf("n" to " 써니 "))
        assertEquals("가게 정보\n- 가게 이름: 써니", text)
        assertTrue(GenUiFormPrompt.compose("", fields, emptyMap()).startsWith("폼 응답"))
    }

    @Test
    fun actionClassKindLabels() {
        assertEquals("결제", ActionClass.FINANCIAL.kindLabelKo)
        assertEquals("영구 삭제", ActionClass.DESTRUCTIVE.kindLabelKo)
        assertEquals("외부 전송", ActionClass.WRITE_EXTERNAL.kindLabelKo)
    }
}
