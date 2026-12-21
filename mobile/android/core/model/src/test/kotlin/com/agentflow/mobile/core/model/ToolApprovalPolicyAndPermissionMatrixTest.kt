package com.agentflow.mobile.core.model

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ToolApprovalPolicyAndPermissionMatrixTest {
    private val validHash = "a".repeat(64)
    private val nowMs = 1_700_000_000_000L
    private val futureIso = "2099-01-01T00:00:00Z"
    private val pastIso = "2020-01-01T00:00:00Z"

    private fun approval(
        risk: ToolApprovalRiskLevel,
        mobileApprovable: Boolean = true,
        status: String = "pending",
        hash: String = validHash,
        expiresAt: String = futureIso,
    ) = SessionToolApproval(
        approvalId = "a1",
        sessionId = "s1",
        turnId = "t1",
        provider = "codex",
        requestId = "r1",
        toolName = "Bash",
        toolInput = null,
        riskLevel = risk,
        mobileApprovable = mobileApprovable,
        actionHash = hash,
        status = status,
        decision = null,
        decisionReason = null,
        decidedBy = null,
        createdAt = "2026-12-22T00:00:00Z",
        expiresAt = expiresAt,
        decidedAt = null,
        consumedAt = null,
    )

    @Test
    fun approvesOnlyLowOrMediumWhenMobileApprovablePendingValidAndUnexpired() {
        assertTrue(ParityPermissionPolicy.canApproveTool("mobile:standard", approval(ToolApprovalRiskLevel.LOW), nowMs))
        assertTrue(ParityPermissionPolicy.canApproveTool("mobile:standard", approval(ToolApprovalRiskLevel.MEDIUM), nowMs))
        assertFalse(ParityPermissionPolicy.canApproveTool("mobile:standard", approval(ToolApprovalRiskLevel.LOW, mobileApprovable = false), nowMs))
        assertFalse(ParityPermissionPolicy.canApproveTool("mobile:standard", approval(ToolApprovalRiskLevel.HIGH), nowMs))
        assertFalse(ParityPermissionPolicy.canApproveTool("mobile:standard", approval(ToolApprovalRiskLevel.CRITICAL), nowMs))
        assertFalse(ParityPermissionPolicy.canApproveTool("mobile:standard", approval(ToolApprovalRiskLevel.UNKNOWN), nowMs))
        assertFalse(ParityPermissionPolicy.canApproveTool("mobile:standard", approval(ToolApprovalRiskLevel.LOW, expiresAt = pastIso), nowMs))
        assertFalse(ParityPermissionPolicy.canApproveTool("mobile:standard", approval(ToolApprovalRiskLevel.LOW, hash = "short"), nowMs))
        assertFalse(ParityPermissionPolicy.canApproveTool("mobile:standard", approval(ToolApprovalRiskLevel.LOW, status = "approved"), nowMs))
        assertFalse(ParityPermissionPolicy.canApproveTool("mobile:readonly", approval(ToolApprovalRiskLevel.LOW), nowMs))
    }

    @Test
    fun deniesKnownRisksOnStandardOnly() {
        assertTrue(ParityPermissionPolicy.canDenyTool("mobile:standard", approval(ToolApprovalRiskLevel.HIGH), nowMs))
        assertTrue(ParityPermissionPolicy.canDenyTool("mobile:standard", approval(ToolApprovalRiskLevel.CRITICAL), nowMs))
        assertFalse(ParityPermissionPolicy.canDenyTool("mobile:standard", approval(ToolApprovalRiskLevel.UNKNOWN), nowMs))
        assertFalse(ParityPermissionPolicy.canDenyTool("mobile:readonly", approval(ToolApprovalRiskLevel.HIGH), nowMs))
    }

    @Test
    fun permissionMatrixCoversStandardReadonlyUnknownQaNode() {
        assertTrue(ParityPermissionPolicy.isWritable("mobile:standard"))
        assertFalse(ParityPermissionPolicy.isWritable("mobile:readonly"))
        assertFalse(ParityPermissionPolicy.isWritable("qa:node"))
        assertFalse(ParityPermissionPolicy.isWritable("unknown"))
        assertFalse(ParityPermissionPolicy.isWritable(null))

        assertTrue(ParityPermissionPolicy.canRead("mobile:standard"))
        assertTrue(ParityPermissionPolicy.canRead("mobile:readonly"))
        assertTrue(ParityPermissionPolicy.canRead("desktop:attach"))
        assertFalse(ParityPermissionPolicy.canRead("qa:node"))
        assertFalse(ParityPermissionPolicy.canRead("unknown"))

        assertTrue(ParityPermissionPolicy.isChecklistAvailable(1, "available"))
        assertFalse(ParityPermissionPolicy.isChecklistAvailable(2, "available"))
        assertFalse(ParityPermissionPolicy.isChecklistAvailable(null, "available"))
        assertFalse(ParityPermissionPolicy.isChecklistAvailable(1, "unavailable"))
        assertFalse(ParityPermissionPolicy.isChecklistAvailable(1, null))

        assertTrue(ParityPermissionPolicy.hasSupportedReviewFloorKit(listOf("afdesk/6")))
        assertTrue(ParityPermissionPolicy.hasSupportedReviewFloorKit(listOf("afdesk/9")))
        assertFalse(ParityPermissionPolicy.hasSupportedReviewFloorKit(listOf("afdesk/1", "af.parallel_review")))
    }
}
