package com.agentflow.mobile.domain.mvi

import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.OutboundSendCard
import com.agentflow.mobile.core.model.OutboundSendPhase
import com.agentflow.mobile.core.model.OutboundSendResult

fun InboxUiState.hasLeftSendList(item: BotApprovalItem, latest: List<BotApprovalItem> = approvals): Boolean {
    val card = outboundSends[item.approvalId] ?: return false
    return card.approved && card.item == item &&
        !isLoading && readState == ApprovalScreenReadState.Authoritative &&
        (approvals + latest).none { it.approvalId == item.approvalId }
}

internal object OutboundSendReducer {
    fun handles(intent: InboxUiIntent.RequestDecision): Boolean =
        intent.scope != ApprovalScopeChoice.REJECT && intent.item.sendPreview != null

    fun request(state: InboxUiState, item: BotApprovalItem): Reduction<InboxUiState, InboxUiEffect> {
        val id = item.approvalId
        val card = state.outboundSends[id]
        val settledElsewhere = id in state.terminalApprovalIds && card == null && !item.awaitingSend
        if (id in state.pendingApprovalIds || id in state.awaitingSnapshotIds || settledElsewhere) return Reduction(state)
        if (card != null && card.result !is OutboundSendResult.Refused) return Reduction(state)
        if (!state.hasLeftSendList(item) && !InboxReducer.matchesCurrentApproval(state, item)) {
            return Reduction(
                state,
                listOf(InboxUiEffect.ShowMessage("승인 요청이 바뀌었습니다. 목록에서 다시 확인하세요.", isRefusal = true)),
            )
        }
        val approved = item.awaitingSend || card?.approved == true
        return Reduction(
            state.copy(
                pendingApprovalIds = state.pendingApprovalIds + id,
                outboundSends = state.outboundSends.filterValues { it.result !is OutboundSendResult.Sent } +
                    (id to started(item, approved)),
                lastOutcome = state.lastOutcome?.takeIf { it.approvalId != id },
            ),
            listOf(InboxUiEffect.ExecuteOutboundSend(item, needsApproval = !approved)),
        )
    }

    fun approved(state: InboxUiState, approvalId: String): Reduction<InboxUiState, InboxUiEffect> {
        val card = state.outboundSends[approvalId]?.takeIf { it.isBusy } ?: return Reduction(state)
        return Reduction(state.with(card.copy(approved = true, phase = OutboundSendPhase.Sending)))
    }

    fun settled(
        state: InboxUiState,
        approvalId: String,
        result: OutboundSendResult,
    ): Reduction<InboxUiState, InboxUiEffect> {
        val card = state.outboundSends[approvalId]?.takeIf { it.isBusy } ?: return Reduction(state)
        if (result is OutboundSendResult.ApprovalRefused) {
            return InboxReducer.reduce(
                state.copy(outboundSends = state.outboundSends - approvalId),
                InboxUiIntent.DecisionCompleted(result.outcome),
            )
        }
        val isError = result !is OutboundSendResult.Sent
        return Reduction(
            state.with(card.copy(phase = OutboundSendPhase.Settled(result)))
                .copy(pendingApprovalIds = state.pendingApprovalIds - approvalId),
            listOf(
                InboxUiEffect.ShowMessage(message(result), isRefusal = false, isError = isError),
                InboxUiEffect.RefreshApprovals,
            ),
        )
    }

    fun checkAgain(state: InboxUiState, approvalId: String): Reduction<InboxUiState, InboxUiEffect> {
        val card = state.outboundSends[approvalId] ?: return Reduction(state)
        if (card.result != OutboundSendResult.Unanswered) return Reduction(state)
        return Reduction(
            state.with(card.copy(phase = OutboundSendPhase.Sending))
                .copy(pendingApprovalIds = state.pendingApprovalIds + approvalId),
            listOf(InboxUiEffect.CheckOutboundSend(card.item)),
        )
    }

    fun openRetry(state: InboxUiState, approvalId: String): Reduction<InboxUiState, InboxUiEffect> {
        val result = state.outboundSends[approvalId]?.result as? OutboundSendResult.NotSent
        val retryId = result?.retryApprovalId ?: return Reduction(state)
        return Reduction(state, listOf(InboxUiEffect.OpenApproval(retryId)))
    }

    private fun started(item: BotApprovalItem, approved: Boolean) = OutboundSendCard(
        item = item.copy(awaitingSend = false),
        approved = approved,
        phase = if (approved) OutboundSendPhase.Sending else OutboundSendPhase.Approving,
    )

    private fun InboxUiState.with(card: OutboundSendCard): InboxUiState =
        copy(outboundSends = outboundSends + (card.item.approvalId to card))

    private fun message(result: OutboundSendResult): String = when (result) {
        is OutboundSendResult.Sent -> "메시지를 보냈어요"
        is OutboundSendResult.NotSent -> "메시지를 보내지 못했어요"
        is OutboundSendResult.Refused, is OutboundSendResult.ApprovalRefused -> "메시지를 보내지 않았어요"
        is OutboundSendResult.Unknown, OutboundSendResult.Unanswered -> "보냈는지 확인하지 못했어요"
    }
}
