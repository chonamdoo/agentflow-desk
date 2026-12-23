package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

@Immutable
sealed interface OutboundSendResult {
    @Immutable
    data class Sent(val deliveredAt: String? = null) : OutboundSendResult

    @Immutable
    data class NotSent(val reason: String, val retryApprovalId: String? = null) : OutboundSendResult

    @Immutable
    data class Unknown(val reason: String? = null) : OutboundSendResult

    data object Unanswered : OutboundSendResult

    @Immutable
    data class Refused(val reason: String) : OutboundSendResult

    @Immutable
    data class ApprovalRefused(val outcome: ApprovalOutcome) : OutboundSendResult
}

@Immutable
sealed interface OutboundSendPhase {
    data object Approving : OutboundSendPhase
    data object Sending : OutboundSendPhase

    @Immutable
    data class Settled(val result: OutboundSendResult) : OutboundSendPhase
}

@Immutable
data class OutboundSendCard(
    val item: BotApprovalItem,
    val approved: Boolean,
    val phase: OutboundSendPhase,
) {
    val result: OutboundSendResult?
        get() = (phase as? OutboundSendPhase.Settled)?.result

    val isBusy: Boolean
        get() = phase !is OutboundSendPhase.Settled
}
