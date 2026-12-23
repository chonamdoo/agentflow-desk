package com.agentflow.mobile.domain.approval

import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import javax.inject.Inject

interface OutboundSendRepository {
    suspend fun send(host: HostProfile, item: BotApprovalItem): OutboundSendResult
    suspend fun isApprovedAndUnsent(host: HostProfile, item: BotApprovalItem): Boolean?
}

class ApproveOutboundSendUseCase @Inject constructor(
    private val resolveApproval: ResolveApprovalUseCase,
    private val sender: OutboundSendRepository,
) {
    suspend operator fun invoke(
        host: HostProfile,
        item: BotApprovalItem,
        decision: ApprovalDecision?,
        onApproved: () -> Unit,
    ): OutboundSendResult {
        if (decision != null) {
            val outcome = resolveApproval(item, decision).getOrElse {
                return OutboundSendResult.Refused(APPROVAL_UNANSWERED_KO)
            }
            if (!outcome.accepted) {
                val approved = if (outcome.errorCode == NOT_PENDING_CODE) sender.isApprovedAndUnsent(host, item) else false
                if (approved == null) return OutboundSendResult.Refused(APPROVAL_UNANSWERED_KO)
                if (!approved) return OutboundSendResult.ApprovalRefused(outcome)
            }
        }
        onApproved()
        return sender.send(host, item)
    }

    private companion object {
        const val NOT_PENDING_CODE = "approval_not_pending"
        const val APPROVAL_UNANSWERED_KO = "연결이 끊겨 승인됐는지 확인하지 못했어요. 메시지는 보내지 않았어요."
    }
}
