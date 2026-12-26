package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.network.dto.BotApprovalDto
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.NeedsYouCardDto

internal object OutboundSendMapper {
    fun approvedButUnsent(body: BotApprovalsResponseDto): List<BotApprovalItem> {
        val pendingIds = body.approvals.mapTo(mutableSetOf()) { it.approvalId }
        return body.cards
            .filter { it.approvalId.isNotBlank() && it.approvalId !in pendingIds }
            .filter { it.status == "approved" && it.sendPreview != null }
            .map { card -> DeskMappers.mapApproval(card.asApproval(), card).copy(awaitingSend = true) }
    }

    private fun NeedsYouCardDto.asApproval() = BotApprovalDto(
        approvalId = approvalId,
        cardId = cardId,
        botId = botId,
        botName = botName,
        runId = runId,
        actionId = actionId,
        actionClass = actionClass,
        reversible = reversible,
        tainted = tainted,
        payloadSha256 = payloadSha256,
        policyEpoch = policyEpoch,
        status = status,
        createdAt = createdAt,
        expiresAt = expiresAt,
    )
}
