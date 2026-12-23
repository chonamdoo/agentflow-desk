package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.ButtonPhase
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.OutboundSendCard
import com.agentflow.mobile.core.model.OutboundSendPhase
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.toImmutableList

internal fun offersDecision(item: BotApprovalItem, card: OutboundSendCard?): Boolean = when {
    item.awaitingSend -> false
    card == null -> true
    else -> !card.approved && card.result is OutboundSendResult.Refused
}

internal fun offersSend(item: BotApprovalItem, card: OutboundSendCard?): Boolean = when (card) {
    null -> item.awaitingSend
    else -> (card.approved || item.awaitingSend) && card.result is OutboundSendResult.Refused
}

internal fun offersCheck(card: OutboundSendCard?): Boolean = card?.result == OutboundSendResult.Unanswered

internal fun approvalCard(
    approvals: List<BotApprovalItem>,
    inbox: InboxUiState,
    approvalId: String,
): BotApprovalItem? =
    approvals.firstOrNull { it.approvalId == approvalId } ?: inbox.outboundSends[approvalId]?.item

internal fun botApprovalCards(
    approvals: List<BotApprovalItem>,
    inbox: InboxUiState,
    botId: String,
): ImmutableList<BotApprovalItem> {
    val current = approvals.filter { it.botId == botId }
    val shownIds = current.mapTo(mutableSetOf()) { it.approvalId }
    val finished = inbox.outboundSends.values.map { it.item }.filter { it.botId == botId && it.approvalId !in shownIds }
    return (current + finished).toImmutableList()
}

internal fun readableBotApprovals(
    approvals: ImmutableList<BotApprovalItem>,
    inbox: InboxUiState,
): ImmutableList<BotApprovalItem> =
    if (inbox.readState is ApprovalScreenReadState.Authoritative) {
        approvals
    } else {
        approvals.filter { it.approvalId in inbox.outboundSends }.toImmutableList()
    }

internal fun outboundSendReadState(
    base: ApprovalScreenReadState,
    inbox: InboxUiState,
    approvalId: String,
    isRefreshing: Boolean,
    isListed: Boolean,
): ApprovalScreenReadState {
    val isUnavailable = base is ApprovalScreenReadState.Error || base == ApprovalScreenReadState.Loading
    if (approvalId in inbox.outboundSends && isUnavailable) return ApprovalScreenReadState.Authoritative
    val isRetry = inbox.outboundSends.values.any {
        (it.result as? OutboundSendResult.NotSent)?.retryApprovalId == approvalId
    }
    val isWaitingForRetry = isRetry && isRefreshing && !isListed
    return if (isWaitingForRetry && base == ApprovalScreenReadState.Authoritative) ApprovalScreenReadState.Loading else base
}

@Composable
internal fun OutboundSendStatus(
    item: BotApprovalItem,
    card: OutboundSendCard?,
    canAct: Boolean,
    canCheck: Boolean,
    dispatch: (InboxUiIntent) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (card == null && !item.awaitingSend) return
    val approvalId = item.approvalId
    Column(
        modifier = modifier.fillMaxWidth().testTag("outbound-send:$approvalId"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        OutboundSendNotice(item, card)
        if (card?.isBusy == true) {
            PhasedActionButton("보내기", ButtonPhase.SUBMITTING, onClick = {}, modifier = Modifier.fillMaxWidth())
        }
        if (offersSend(item, card)) {
            PrimaryActionButton(
                label = "보내기",
                onClick = { dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.ONCE)) },
                modifier = Modifier.fillMaxWidth(),
                enabled = canAct,
            )
        }
        if (offersCheck(card)) {
            PrimaryActionButton(
                label = "결과 확인",
                onClick = { dispatch(InboxUiIntent.CheckOutboundSend(approvalId)) },
                modifier = Modifier.fillMaxWidth(),
                enabled = canCheck,
            )
        }
        if ((card?.result as? OutboundSendResult.NotSent)?.retryApprovalId != null) {
            SecondaryActionButton(
                label = "다시 보내기",
                onClick = { dispatch(InboxUiIntent.OpenOutboundSendRetry(approvalId)) },
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

@Composable
private fun OutboundSendNotice(item: BotApprovalItem, card: OutboundSendCard?) {
    val copy = outboundSendNotice(item, card)
    NoticeBox(
        title = copy.title,
        body = copy.body,
        modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
        tone = copy.tone,
        icon = when (copy.tone) {
            NoticeTone.DANGER, NoticeTone.WARN -> DsIcons.Warning
            NoticeTone.INFO -> if (card?.isBusy == true) DsIcons.Hourglass else DsIcons.CheckCircle
        },
    )
}

private data class OutboundSendNoticeCopy(val title: String, val body: String, val tone: NoticeTone)

private fun outboundSendNotice(item: BotApprovalItem, card: OutboundSendCard?): OutboundSendNoticeCopy {
    val preview = item.sendPreview
    val destination = listOfNotNull(preview?.channelLabelKo, preview?.recipientsOrTarget?.joinToString(", "))
        .filter { it.isNotBlank() }
        .joinToString(" · ")
    val phase = card?.phase ?: return OutboundSendNoticeCopy(
        "아직 보내지 않았어요",
        "승인은 끝났지만 메시지는 나가지 않았어요. 보내기를 누르면 나가요.",
        NoticeTone.WARN,
    )
    return when (phase) {
        OutboundSendPhase.Approving -> OutboundSendNoticeCopy(
            "승인하고 있어요",
            "승인되면 바로 보내요. 아직 나가지 않았어요.",
            NoticeTone.INFO,
        )
        OutboundSendPhase.Sending -> OutboundSendNoticeCopy(
            "메시지를 보내고 있어요",
            "메신저에 따라 1분 넘게 걸릴 수 있어요.",
            NoticeTone.INFO,
        )
        is OutboundSendPhase.Settled -> settledNotice(phase.result, card.approved, destination)
    }
}

private fun settledNotice(result: OutboundSendResult, approved: Boolean, destination: String): OutboundSendNoticeCopy =
    when (result) {
        is OutboundSendResult.Sent -> OutboundSendNoticeCopy("보냈어요", destination, NoticeTone.INFO)
        is OutboundSendResult.NotSent -> OutboundSendNoticeCopy(
            "메시지를 보내지 못했어요",
            if (result.retryApprovalId == null) result.reason else "${result.reason}\n다시 보내려면 새 카드에서 한 번 더 승인해 주세요.",
            NoticeTone.DANGER,
        )
        is OutboundSendResult.Unknown -> OutboundSendNoticeCopy(
            "보냈는지 확인하지 못했어요",
            listOfNotNull(result.reason, "이미 나갔을 수 있어요. 메신저에서 확인해 주세요.").joinToString("\n"),
            NoticeTone.WARN,
        )
        OutboundSendResult.Unanswered -> OutboundSendNoticeCopy(
            "보냈는지 확인하지 못했어요",
            "서버의 답을 받지 못했어요. 결과 확인을 누르면 결과를 받아 와요. 아직 나가지 않았다면 이때 한 번만 나가요.",
            NoticeTone.WARN,
        )
        is OutboundSendResult.Refused -> OutboundSendNoticeCopy(
            if (approved) "승인했지만 보내지 않았어요" else "메시지를 보내지 않았어요",
            result.reason,
            NoticeTone.DANGER,
        )
        is OutboundSendResult.ApprovalRefused -> OutboundSendNoticeCopy(
            "메시지를 보내지 않았어요",
            result.outcome.detail,
            NoticeTone.DANGER,
        )
    }
