package com.agentflow.mobile.domain.mvi

import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.NotificationFilter

sealed interface Loadable<out T> {
    data object Idle : Loadable<Nothing>
    data object Loading : Loadable<Nothing>
    data class Loaded<T>(val value: T) : Loadable<T>
    data class Failed(val message: String) : Loadable<Nothing>
}

enum class DiffMode { UNIFIED, SPLIT }

/**
 * What an action button shows. The phone never shows success before the server answers:
 * Idle -> Submitting -> Accepted (waiting for the next snapshot) or Refused (with the server's reason).
 */
sealed interface ActionButtonState {
    data object Idle : ActionButtonState
    data object Submitting : ActionButtonState
    /** The server accepted the request; the ledger has not confirmed it yet. */
    data class Accepted(val detail: String) : ActionButtonState
    data class Refused(val detail: String, val exitCode: AfExitCode) : ActionButtonState
}

object ActionButtonReducer {
    fun submit(state: ActionButtonState): ActionButtonState =
        if (state is ActionButtonState.Submitting || state is ActionButtonState.Accepted) state else ActionButtonState.Submitting

    fun outcome(outcome: ApprovalOutcome): ActionButtonState =
        if (outcome.accepted) {
            ActionButtonState.Accepted(outcome.detail)
        } else {
            ActionButtonState.Refused(outcome.detail, outcome.exitCode)
        }

    fun failure(message: String): ActionButtonState = ActionButtonState.Refused(message, AfExitCode.IO_OR_CORRUPT)

    /** A fresh snapshot clears Accepted: the ledger, not the button, decides what is true now. */
    fun onSnapshot(state: ActionButtonState): ActionButtonState =
        if (state is ActionButtonState.Accepted) ActionButtonState.Idle else state
}

data class NotificationsUiState(val filter: NotificationFilter = NotificationFilter.ALL)

sealed interface HomeContentState {
    data object Unpaired : HomeContentState
    data class Unreachable(val message: String) : HomeContentState
    data object Loading : HomeContentState
    data class Loaded(val snapshot: DeskSnapshot) : HomeContentState

    companion object {
        fun from(home: HomeUiState): HomeContentState {
            if (home.activeHost == null) return Unpaired
            val snapshot = home.snapshot
            if (snapshot != null) return Loaded(snapshot)
            val error = home.errorMessage
            if (!error.isNullOrBlank()) return Unreachable(error)
            return Loading
        }
    }
}

data class BriefingUiState(
    val input: String = "",
    val isSending: Boolean = false,
    val resultMessage: String? = null,
    val resultIsError: Boolean = false,
)

object BriefingReducer {
    fun edit(state: BriefingUiState, text: String) = state.copy(input = text, resultMessage = null)

    fun canSend(state: BriefingUiState, sessionId: String?): Boolean =
        sessionId != null && state.input.isNotBlank() && !state.isSending

    fun sending(state: BriefingUiState) = state.copy(isSending = true, resultMessage = null)

    fun sent(state: BriefingUiState, status: String) = BriefingUiState(
        resultMessage = when (status) {
            "queued" -> "진행 중인 턴이 끝나면 지시를 처리합니다."
            "steered" -> "진행 중인 턴에 지시를 전달했습니다."
            else -> "지시를 보냈습니다."
        },
    )

    fun failed(state: BriefingUiState, message: String) =
        state.copy(isSending = false, resultMessage = message, resultIsError = true)
}

/** A GenUI form submission. 접수 is shown only after the server answered. */
sealed interface FormSubmitState {
    data object Idle : FormSubmitState
    data object Submitting : FormSubmitState
    /** The host created this pending approval from the form; it is decided in the normal approval path. */
    data class Accepted(val approvalId: String) : FormSubmitState
    data class Failed(val message: String) : FormSubmitState
}
