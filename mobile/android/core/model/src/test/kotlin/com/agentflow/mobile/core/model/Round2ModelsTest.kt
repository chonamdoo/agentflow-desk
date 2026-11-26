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
    fun actionClassKindLabels() {
        assertEquals("결제", ActionClass.FINANCIAL.kindLabelKo)
        assertEquals("영구 삭제", ActionClass.DESTRUCTIVE.kindLabelKo)
        assertEquals("외부 전송", ActionClass.WRITE_EXTERNAL.kindLabelKo)
    }

    @Test
    fun biometricPromptNamesTheServerAmountWhenThereIsOne() {
        val summary = ApprovalSummary(
            tool = "pay.invoice", target = "Vendor A",
            amount = ApprovalAmount(420000, "KRW", "₩420,000"),
            actionClass = ActionClass.FINANCIAL, sha256 = "s", epoch = 7, botName = "Finance Recon", createdAtEpochMs = 1,
        )
        val withAmount = approval("a1").copy(summary = summary)
        assertEquals("₩420,000 결제를 승인합니다", ApprovalPromptText.subtitle(withAmount, ApprovalScopeChoice.ONCE))
        assertEquals("pay.invoice → Vendor A 거절", ApprovalPromptText.subtitle(withAmount, ApprovalScopeChoice.REJECT))
        val noAmount = approval("a2").copy(summary = summary.copy(amount = null))
        assertEquals("pay.invoice → Vendor A 승인", ApprovalPromptText.subtitle(noAmount, ApprovalScopeChoice.ONCE))
        val other = withAmount.copy(descriptor = withAmount.descriptor.copy(actionClass = ActionClass.DESTRUCTIVE))
        assertEquals("₩420,000 pay.invoice 작업을 승인합니다", ApprovalPromptText.subtitle(other, ApprovalScopeChoice.ONCE))
    }
}
