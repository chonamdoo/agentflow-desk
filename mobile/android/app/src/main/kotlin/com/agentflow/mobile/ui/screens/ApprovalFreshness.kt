package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.domain.mvi.HomeUiState
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.toImmutableList

internal fun HomeUiState.hasAuthoritativeApprovals(): Boolean =
    approvalReadState() is ApprovalScreenReadState.Authoritative

internal fun visibleBoardCards(
    cards: List<BoardCard>,
    approvalsAuthoritative: Boolean,
): List<BoardCard> = if (approvalsAuthoritative) cards else cards.filter { it.approvalId == null }

internal fun visibleApprovals(
    approvals: List<BotApprovalItem>,
    approvalsAuthoritative: Boolean,
): List<BotApprovalItem> = if (approvalsAuthoritative) approvals else emptyList()

internal fun HomeUiState.visibleApprovals(): List<BotApprovalItem> =
    visibleApprovals(snapshot?.approvals.orEmpty(), hasAuthoritativeApprovals())

internal fun HomeUiState.visibleBotApprovals(botId: String): ImmutableList<BotApprovalItem> =
    visibleApprovals().filter { it.botId == botId }.toImmutableList()

internal fun visiblePendingConfirmCount(
    cards: List<BoardCard>,
    approvalsAuthoritative: Boolean,
): Int = if (approvalsAuthoritative) {
    BoardProjection.project(cards, BoardFilter.ALL).titleCount
} else {
    0
}

internal fun HomeUiState.visiblePendingConfirmCount(): Int =
    visiblePendingConfirmCount(snapshot?.boardCards.orEmpty(), hasAuthoritativeApprovals())
