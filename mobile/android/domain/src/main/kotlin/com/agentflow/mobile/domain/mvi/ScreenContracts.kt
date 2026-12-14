package com.agentflow.mobile.domain.mvi

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.parseHomeProjectDirective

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

private const val NETWORK_UNREACHABLE_KO =
    "호스트에 연결할 수 없습니다. 데스크톱 상태를 확인한 뒤 다시 시도해 주세요."

private val RAW_NETWORK_ERROR_PATTERNS = listOf(
    "unexpected end of stream",
    "failed to connect",
    "connection refused",
    "connection reset",
    "unable to resolve host",
    "timed out",
    "sockettimeout",
    "socket timeout",
    "socket closed",
    "socketexception",
    "eofexception",
    "connectexception",
    "unknownhostexception",
    "no route to host",
    "econnrefused",
    "ehostunreach",
    "enetunreach",
    "stream was reset",
    "broken pipe",
    "network is unreachable",
    "cleartext",
    "end of stream",
    "http://127.0.0.1",
    "https://127.0.0.1",
    "http://localhost",
    "https://localhost",
    "127.0.0.1:",
)

fun formatUserFacingNetworkError(raw: String): String {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) {
        return NETWORK_UNREACHABLE_KO
    }
    val lower = trimmed.lowercase()
    if (RAW_NETWORK_ERROR_PATTERNS.any { it in lower }) {
        return NETWORK_UNREACHABLE_KO
    }
    return trimmed
}

fun formatUserFacingUnreachableBody(raw: String): String {
    val formatted = formatUserFacingNetworkError(raw)
    if ("데스크톱" in formatted || "다시 연결" in formatted) {
        return formatted
    }
    return "$formatted\n데스크톱이 켜져 있는지 확인하거나 기기를 다시 연결하세요."
}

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
    val isError: Boolean = false,
)

enum class RecentSessionFailureKind { AUTH_EXPIRED, ERROR }

@Immutable
data class BriefingUiState(
    val sessionId: String? = null,
    val currentModel: String? = null,
    val selectedModel: ChatModelOption? = null,
    val selectedProjectId: String? = null,
    val projectRequestState: HomeProjectRequestUiState = HomeProjectRequestUiState.Idle,
    val input: String = "",
    val isLoading: Boolean = false,
    val isSending: Boolean = false,
    val isAwaitingReply: Boolean = false,
    val pendingPrompt: String? = null,
    val resultMessage: String? = null,
    val resultIsError: Boolean = false,
    val connectionLost: Boolean = false,
    val messages: List<HomeChatMessage> = emptyList(),
    val recentSessionFailures: Map<String, RecentSessionFailureKind> = emptyMap(),
)

object BriefingReducer {
    fun edit(state: BriefingUiState, text: String) =
        state.copy(input = text, resultMessage = null, resultIsError = false)

    fun selectModel(state: BriefingUiState, selection: ChatModelOption?) =
        state.copy(selectedModel = selection)

    fun selectProjectTarget(state: BriefingUiState, projectId: String?) =
        state.copy(selectedProjectId = projectId?.trim()?.takeIf { it.isNotEmpty() })

    fun sessionResolved(state: BriefingUiState, session: ProjectSessionSummary): BriefingUiState {
        val sessionChanged = state.sessionId != null && state.sessionId != session.sessionId
        return state.copy(
            sessionId = session.sessionId,
            currentModel = session.model?.takeIf { it.isNotBlank() } ?: state.currentModel,
            selectedModel = if (sessionChanged) null else state.selectedModel,
            isAwaitingReply = state.isAwaitingReply || session.isActiveTurn,
        )
    }

    fun isProjectTargetedInput(state: BriefingUiState): Boolean =
        state.selectedProjectId != null || parseHomeProjectDirective(state.input) != null

    fun canSend(state: BriefingUiState, sessionId: String? = state.sessionId): Boolean =
        !state.isSending &&
            state.input.isNotBlank() &&
            (isProjectTargetedInput(state) || (sessionId ?: state.sessionId) != null)

    fun sending(state: BriefingUiState) =
        state.copy(
            isSending = true,
            pendingPrompt = state.input.trim().takeIf { it.isNotEmpty() },
            resultMessage = null,
            resultIsError = false,
        )

    fun sent(
        state: BriefingUiState,
        status: String,
        resolvedSessionId: String? = state.sessionId,
    ): BriefingUiState {
        val prompt = (state.pendingPrompt ?: state.input).trim().takeIf { it.isNotEmpty() }
        return state.copy(
            sessionId = resolvedSessionId ?: state.sessionId,
            input = "",
            isSending = false,
            isAwaitingReply = true,
            pendingPrompt = prompt,
            resultMessage = null,
            resultIsError = false,
            connectionLost = false,
        )
    }

    fun messagesLoaded(
        state: BriefingUiState,
        detail: ProjectSessionDetail,
        preSendMessageCount: Int = 0,
    ): BriefingUiState {
        val mapped = detail.messages.map { msg ->
            HomeChatMessage(
                id = msg.messageId,
                role = if (msg.role == BotChatRole.USER) HomeChatRole.USER else HomeChatRole.ASSISTANT,
                text = msg.content,
                isError = msg.isError,
            )
        }
        val pending = state.pendingPrompt?.trim()?.takeIf { it.isNotEmpty() }
        val promptPersisted = pending == null ||
            mapped.drop(preSendMessageCount.coerceAtMost(mapped.size)).any {
                it.role == HomeChatRole.USER && it.text.trim() == pending
            } ||
            mapped.lastOrNull { it.role == HomeChatRole.USER }?.text?.trim() == pending
        val nextPending = if (promptPersisted) null else pending
        val sessionChanged = state.sessionId != null && state.sessionId != detail.session.sessionId
        return state.copy(
            sessionId = detail.session.sessionId,
            currentModel = detail.session.model?.takeIf { it.isNotBlank() },
            selectedModel = if (sessionChanged) null else state.selectedModel,
            isLoading = false,
            isAwaitingReply = detail.session.isActiveTurn || nextPending != null,
            pendingPrompt = nextPending,
            messages = mapped,
            resultMessage = if (state.resultIsError) null else state.resultMessage,
            resultIsError = false,
            connectionLost = false,
        )
    }

    fun failed(state: BriefingUiState, message: String, connectionLost: Boolean = false) =
        state.copy(
            isSending = false,
            isLoading = false,
            isAwaitingReply = false,
            pendingPrompt = null,
            resultMessage = message,
            resultIsError = true,
            connectionLost = connectionLost,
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
