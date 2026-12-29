package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.domain.mvi.HomeUiState
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.toImmutableList

internal fun HomeUiState.hasAuthoritativeApprovals(): Boolean =
    approvalReadState() is ApprovalScreenReadState.Authoritative

internal fun DeskSnapshot.confirmedApprovalIds(approvalsAuthoritative: Boolean): Set<String>? =
    (approvalFeedState as? ApprovalFeedState.Loaded)
        ?.takeIf { approvalsAuthoritative }
        ?.items?.mapTo(mutableSetOf()) { it.approvalId }

private fun BoardCard.isVisible(confirmedApprovalIds: Set<String>?): Boolean =
    approvalId == null || approvalId in confirmedApprovalIds.orEmpty()

internal fun visibleBoardCards(
    cards: List<BoardCard>,
    confirmedApprovalIds: Set<String>?,
): List<BoardCard> = cards.filter { it.isVisible(confirmedApprovalIds) }

internal fun visibleApprovals(
    approvals: List<BotApprovalItem>,
    confirmedApprovalIds: Set<String>?,
): List<BotApprovalItem> = approvals.filter { it.approvalId in confirmedApprovalIds.orEmpty() }

internal fun HomeUiState.visibleApprovals(): List<BotApprovalItem> =
    visibleApprovals(snapshot?.approvals.orEmpty(), snapshot?.confirmedApprovalIds(hasAuthoritativeApprovals()))

internal fun HomeUiState.visibleBotApprovals(botId: String): ImmutableList<BotApprovalItem> =
    visibleApprovals().filter { it.botId == botId }.toImmutableList()

internal fun visiblePendingConfirmCount(
    cards: List<BoardCard>,
    confirmedApprovalIds: Set<String>?,
): Int = if (confirmedApprovalIds != null) {
    cards.count { it.isVisible(confirmedApprovalIds) && BoardProjection.isAttention(it) }
} else {
    0
}

internal fun HomeUiState.visiblePendingConfirmCount(): Int =
    visiblePendingConfirmCount(snapshot?.boardCards.orEmpty(), snapshot?.confirmedApprovalIds(hasAuthoritativeApprovals()))
