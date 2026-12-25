package com.agentflow.mobile.domain.mvi

import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.EvidenceTarget

enum class WorkActionWait { NONE, CONFIRMING, UNCONFIRMED, ASKED }

@Immutable
data class WorkActionAttempt(
    val action: AfActionRef,
    val cardState: CardState,
    val button: ActionButtonState = ActionButtonState.Submitting,
    val wait: WorkActionWait = WorkActionWait.NONE,
) {
    val isWaiting: Boolean
        get() = button is ActionButtonState.Submitting || wait != WorkActionWait.NONE

    fun isReflectedIn(target: EvidenceTarget?): Boolean =
        target != null && (target.cardState != cardState || target.actions.none { it.actionKey == action.actionKey })
}

object WorkActionReducer {
    fun submit(
        attempts: Map<String, WorkActionAttempt>,
        target: EvidenceTarget,
        action: AfActionRef,
    ): Map<String, WorkActionAttempt>? {
        if (attempts[target.runId]?.isWaiting == true) return null
        return attempts + (target.runId to WorkActionAttempt(action, target.cardState))
    }

    fun answered(attempts: Map<String, WorkActionAttempt>, runId: String, outcome: ApprovalOutcome) =
        attempts.change(runId) {
            it.copy(
                button = ActionButtonReducer.outcome(outcome),
                wait = if (outcome.accepted || outcome.awaitingSnapshot) WorkActionWait.CONFIRMING else WorkActionWait.NONE,
            )
        }

    fun failed(attempts: Map<String, WorkActionAttempt>, runId: String, message: String) =
        attempts.change(runId) {
            it.copy(button = ActionButtonReducer.failure(message), wait = WorkActionWait.CONFIRMING)
        }

    fun gaveUp(attempts: Map<String, WorkActionAttempt>, runId: String) =
        attempts.change(runId) {
            if (it.wait == WorkActionWait.CONFIRMING) it.copy(wait = WorkActionWait.UNCONFIRMED) else it
        }

    fun asked(attempts: Map<String, WorkActionAttempt>, runId: String) =
        attempts.change(runId) {
            if (it.wait == WorkActionWait.UNCONFIRMED) it.copy(wait = WorkActionWait.ASKED) else it
        }

    fun onSnapshot(
        attempts: Map<String, WorkActionAttempt>,
        evidence: List<EvidenceTarget>,
    ): Map<String, WorkActionAttempt> = attempts.mapNotNull { (runId, attempt) ->
        val reflected = attempt.isReflectedIn(evidence.firstOrNull { it.runId == runId })
        val settled = when (attempt.wait) {
            WorkActionWait.NONE -> false
            WorkActionWait.ASKED -> true
            WorkActionWait.CONFIRMING, WorkActionWait.UNCONFIRMED -> reflected
        }
        if (!settled) return@mapNotNull runId to attempt
        val button = ActionButtonReducer.onSnapshot(attempt.button)
        if (button is ActionButtonState.Idle) null else runId to attempt.copy(button = button, wait = WorkActionWait.NONE)
    }.toMap()

    fun leave(attempts: Map<String, WorkActionAttempt>, runId: String?): Map<String, WorkActionAttempt> =
        if (runId == null || attempts[runId]?.isWaiting != false) attempts else attempts - runId

    private fun Map<String, WorkActionAttempt>.change(
        runId: String,
        edit: (WorkActionAttempt) -> WorkActionAttempt,
    ): Map<String, WorkActionAttempt> = this[runId]?.let { this + (runId to edit(it)) } ?: this
}
