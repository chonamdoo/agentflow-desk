package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DurationLabel
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.NeedsYouCardDto

private const val STOPPED_SOURCE = "needs_you_run"
private const val STOPPED_ACTION = "resume_run"

private val NeedsYouCardDto.isStoppedRun: Boolean
    get() = source == STOPPED_SOURCE && descriptor?.actionClass == STOPPED_ACTION

fun approvalsWithStoppedRuns(body: BotApprovalsResponseDto): List<BotApprovalItem> {
    val stopped = body.cards
        .filter { it.isStoppedRun && it.approvalId.isNotBlank() && it.botId.isNotBlank() && it.runId.isNotBlank() }
        .distinctBy { it.runId }
        .map(::mapStoppedRun)
    val ids = stopped.mapTo(HashSet()) { it.approvalId }
    val runs = stopped.mapTo(HashSet()) { it.runId }
    val cardsById = body.cards.associateBy { it.approvalId }
    return body.approvals
        .filterNot { it.approvalId in ids || (it.actionClass == STOPPED_ACTION && it.runId in runs) }
        .map { DeskMappers.mapApproval(it, cardsById[it.approvalId]) } + stopped
}

private fun mapStoppedRun(card: NeedsYouCardDto) = BotApprovalItem(
    approvalId = card.approvalId,
    botId = card.botId,
    botDisplayName = card.botName.ifBlank { card.botId },
    runId = card.runId,
    actionId = card.approvalId,
    descriptor = ActionDescriptor(
        toolName = card.descriptor?.tool.orEmpty(),
        actionClass = ActionClass.fromWire(STOPPED_ACTION),
        target = card.runId,
        payloadSha256 = "",
        policyEpoch = card.policyEpoch,
        reversible = true,
        tainted = false,
    ),
    botProseNote = card.botExplanation,
    createdAtEpochMs = DeskMappers.parseWireTimestampMs(card.createdAt) ?: 0L,
    expiresAtEpochMs = 0L,
    cardId = card.cardId,
    stoppedRun = true,
)

internal fun stoppedRunBoardCard(item: BotApprovalItem, nowMs: Long) = BoardCard(
    id = "approval:${item.approvalId}",
    title = item.botDisplayName,
    meta = if (item.createdAtEpochMs > 0) {
        "${DurationLabel.minutes(((nowMs - item.createdAtEpochMs) / 60_000L).coerceAtLeast(0))} 대기"
    } else {
        ""
    },
    cardState = CardState.NEEDS_YOU,
    waitingKind = WaitingKind.HUMAN,
    source = "확인",
    runId = item.runId,
    approvalId = item.approvalId,
    avatarSeed = item.botId,
)
