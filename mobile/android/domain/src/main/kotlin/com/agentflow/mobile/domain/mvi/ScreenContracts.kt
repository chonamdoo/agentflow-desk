package com.agentflow.mobile.domain.mvi

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.NotificationFilter

@Stable
sealed interface Loadable<out T> {
    @Immutable
    data object Idle : Loadable<Nothing>
    @Immutable
    data object Loading : Loadable<Nothing>
    @Immutable
    data class Loaded<T>(val value: T) : Loadable<T>
    @Immutable
    data class Failed(val message: String) : Loadable<Nothing>
}

enum class DiffMode { UNIFIED, SPLIT }

@Stable
sealed interface ActionButtonState {
    @Immutable
    data object Idle : ActionButtonState
    @Immutable
    data object Submitting : ActionButtonState
    @Immutable
    data class Accepted(val detail: String) : ActionButtonState
    @Immutable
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

@Stable
sealed interface HomeContentState {
    @Immutable
    data object Unpaired : HomeContentState
    @Immutable
    data class AuthExpired(val message: String) : HomeContentState
    @Immutable
    data class Unreachable(val message: String) : HomeContentState
    @Immutable
    data object Loading : HomeContentState
    @Immutable
    data class Loaded(val snapshot: DeskSnapshot) : HomeContentState

    companion object {
        fun from(home: HomeUiState): HomeContentState {
            if (home.activeHost == null) return Unpaired
            if (home.authExpired) {
                return AuthExpired(
                    home.errorMessage?.takeIf { it.isNotBlank() }
                        ?: "기기 인증이 만료됐거나 해제됐습니다. 기기를 다시 연결해 주세요.",
                )
            }
            val snapshot = home.snapshot
            if (snapshot != null) return Loaded(snapshot)
            val error = home.errorMessage
            if (!error.isNullOrBlank()) return Unreachable(error)
            return Loading
        }
    }
}

enum class HomeChatRole { USER, ASSISTANT }

@Immutable
data class HomeChatMessage(
    val id: String,
    val role: HomeChatRole,
    val text: String,
)

@Immutable
data class BriefingUiState(
    val input: String = "",
    val isSending: Boolean = false,
    val pendingPrompt: String? = null,
    val resultMessage: String? = null,
    val resultIsError: Boolean = false,
    val messages: List<HomeChatMessage> = emptyList(),
)

object BriefingReducer {
    fun edit(state: BriefingUiState, text: String) =
        state.copy(input = text, resultMessage = null, resultIsError = false)

    fun canSend(state: BriefingUiState, sessionId: String?): Boolean =
        sessionId != null && state.input.isNotBlank() && !state.isSending

    fun sending(state: BriefingUiState) =
        state.copy(
            isSending = true,
            pendingPrompt = state.input.trim().takeIf { it.isNotEmpty() },
            resultMessage = null,
            resultIsError = false,
        )

    fun sent(state: BriefingUiState, status: String): BriefingUiState {
        val reply = when (status) {
            "queued" -> "진행 중인 턴이 끝나면 지시를 처리합니다."
            "steered" -> "진행 중인 턴에 지시를 전달했습니다."
            else -> "지시를 보냈습니다."
        }
        val prompt = (state.pendingPrompt ?: state.input).trim()
        val nextMessages = buildList {
            addAll(state.messages)
            if (prompt.isNotEmpty()) {
                add(HomeChatMessage(id = "u-${state.messages.size}", role = HomeChatRole.USER, text = prompt))
            }
            add(HomeChatMessage(id = "a-${state.messages.size + 1}", role = HomeChatRole.ASSISTANT, text = reply))
        }
        return BriefingUiState(
            resultMessage = reply,
            messages = nextMessages,
        )
    }

    fun failed(state: BriefingUiState, message: String) =
        state.copy(
            isSending = false,
            pendingPrompt = null,
            resultMessage = message,
            resultIsError = true,
        )
}

@Stable
sealed interface FormSubmitState {
    @Immutable
    data object Idle : FormSubmitState
    @Immutable
    data object Submitting : FormSubmitState
    @Immutable
    data class Accepted(val approvalId: String) : FormSubmitState
    @Immutable
    data class Failed(val message: String) : FormSubmitState
}
