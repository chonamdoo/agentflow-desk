package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ToolApprovalRiskLevel
import com.agentflow.mobile.core.model.ToolApprovalWait
import com.agentflow.mobile.core.network.dto.InboxItemDto
import com.agentflow.mobile.core.network.dto.SessionToolApprovalsListDto

private val ANSWER_KINDS = setOf("question", "approval", "spec_approval", "setup_change", "conflict", "triage")
private val ACT_NOTIFY = setOf("needs_you", "failure")

internal fun inboxWaitsOnYou(dto: InboxItemDto): Boolean =
    dto.kind in ANSWER_KINDS || (dto.priority == "high" && dto.notify in ACT_NOTIFY)

internal fun toolApprovalWaits(body: SessionToolApprovalsListDto?): List<ToolApprovalWait> =
    (body?.approvals ?: body?.items).orEmpty().mapNotNull { dto ->
        val sessionId = dto.sessionId?.takeIf { it.isNotBlank() } ?: return@mapNotNull null
        if (dto.status != "pending") return@mapNotNull null
        val risk = when (ToolApprovalRiskLevel.fromWire(dto.riskLevel)) {
            ToolApprovalRiskLevel.LOW -> "낮은 위험"
            ToolApprovalRiskLevel.MEDIUM -> "보통 위험"
            ToolApprovalRiskLevel.HIGH -> "높은 위험"
            ToolApprovalRiskLevel.CRITICAL -> "매우 높은 위험"
            ToolApprovalRiskLevel.UNKNOWN -> "위험 확인 필요"
        }
        ToolApprovalWait(
            sessionId = sessionId,
            title = "${dto.toolName?.takeIf { it.isNotBlank() } ?: "도구 승인"} ($risk)",
            createdAtEpochMs = DeskMappers.parseInstantMs(dto.createdAt) ?: 0L,
        )
    }
