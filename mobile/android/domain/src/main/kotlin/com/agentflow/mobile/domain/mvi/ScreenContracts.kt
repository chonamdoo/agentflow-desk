package com.agentflow.mobile.domain.mvi

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.parseHomeProjectDirective
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toPersistentMap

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

data class NotificationsUiState(
    val filter: NotificationFilter = NotificationFilter.ALL,
    val dismissedIds: Set<String> = emptySet(),
    val dismissingIds: Set<String> = emptySet(),
    val dismissNotice: String? = null,
    val busyIds: Set<String> = emptySet(),
    val actionError: String? = null,
)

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

fun isConnectivityErrorMessage(raw: String?): Boolean {
    val normalized = raw?.trim()?.lowercase() ?: return false
    if (normalized.isEmpty()) return false
    return RAW_NETWORK_ERROR_PATTERNS.any { it in normalized } ||
        normalized.contains("호스트에 연결할 수 없") ||
        normalized.contains("연결할 수 없") ||
        normalized.contains("연결 끊김") ||
        normalized.contains("네트워크") ||
        normalized.contains("오프라인") ||
        normalized.contains("시간 초과") ||
        normalized.contains("응답 없음")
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
            if (!error.isNullOrBlank()) return Unreachable(formatUserFacingNetworkError(error))
            return Loading
        }
    }
}

enum class HomeChatRole { USER, ASSISTANT }

@Immutable
data class ComposerDraftSnapshot(
    val text: String = "",
    val attachments: ImmutableList<ChatAttachmentDraft> = persistentListOf(),
) {
    val hasContent: Boolean
        get() = text.isNotEmpty() || attachments.isNotEmpty()
}

enum class StarterDraftApplyMode {
    INSERT,
    APPEND,
    OVERWRITE,
}

@Immutable
data class StarterDraftApplyResult(
    val text: String,
    val attachments: ImmutableList<ChatAttachmentDraft>,
    val cursorPosition: Int,
    val previousSnapshot: ComposerDraftSnapshot,
)

object ComposerDraftProtection {
    fun requiresConfirmation(
        text: String,
        attachments: List<ChatAttachmentDraft> = emptyList(),
    ): Boolean = text.isNotEmpty() || attachments.isNotEmpty()

    fun applyStarter(
        existingText: String,
        existingAttachments: List<ChatAttachmentDraft>,
        prompt: String,
        mode: StarterDraftApplyMode,
    ): StarterDraftApplyResult {
        val preservedAttachments = existingAttachments.toImmutableList()
        val previous = ComposerDraftSnapshot(
            text = existingText,
            attachments = preservedAttachments,
        )
        val nextText = when (mode) {
            StarterDraftApplyMode.INSERT -> prompt
            StarterDraftApplyMode.APPEND -> if (existingText.isEmpty()) prompt else "$existingText\n$prompt"
            StarterDraftApplyMode.OVERWRITE -> prompt
        }
        return StarterDraftApplyResult(
            text = nextText,
            attachments = preservedAttachments,
            cursorPosition = nextText.length,
            previousSnapshot = previous,
        )
    }
}

object HomeDraftTargetKey {
    const val HOME = "home"

    fun forProject(projectId: String?): String =
        projectId?.trim()?.takeIf { it.isNotEmpty() }?.let { "project:$it" } ?: HOME
}

@Immutable
data class HomeChatMessage(
    val id: String,
    val role: HomeChatRole,
    val text: String,
    val isError: Boolean = false,
    val genuiBlocks: ImmutableList<GenUiGateResult> = persistentListOf(),
    val displayText: String = text,
)

@Immutable
data class BriefingUiState(
    val sessionId: String? = null,
    val currentModel: String? = null,
    val currentProvider: String? = null,
    val currentAccountId: String? = null,
    val currentHostLoginInUse: Boolean = false,
    val selectedModel: ChatModelOption? = null,
    val selectedProjectId: String? = null,
    val projectRequestState: HomeProjectRequestUiState = HomeProjectRequestUiState.Idle,
    val input: String = "",
    val attachments: ImmutableList<ChatAttachmentDraft> = persistentListOf(),
    val draftsByTarget: ImmutableMap<String, ComposerDraftSnapshot> = persistentMapOf(),
    val undoByTarget: ImmutableMap<String, ComposerDraftSnapshot> = persistentMapOf(),
    val undoExpectedTextByTarget: ImmutableMap<String, String> = persistentMapOf(),
    val cursorToEndRevision: Int = 0,
    val submittedChoiceMessageId: String? = null,
    val isLoading: Boolean = false,
    val isSending: Boolean = false,
    val isAwaitingReply: Boolean = false,
    val pendingPrompt: String? = null,
    val resultMessage: String? = null,
    val resultIsError: Boolean = false,
    val connectionLost: Boolean = false,
    val messages: List<HomeChatMessage> = emptyList(),
) {
    val activeDraftTargetKey: String
        get() = HomeDraftTargetKey.forProject(selectedProjectId)

    val activeUndoSnapshot: ComposerDraftSnapshot?
        get() {
            val key = activeDraftTargetKey
            val snapshot = undoByTarget[key] ?: return null
            val expectedText = undoExpectedTextByTarget[key]
            if (expectedText != null && input != expectedText) return null
            return snapshot
        }

    val canSubmitChoice: Boolean
        get() = !isSending &&
            !isAwaitingReply &&
            messages.lastOrNull()?.let {
                it.role == HomeChatRole.ASSISTANT && !it.isError && it.id != submittedChoiceMessageId
            } == true
}

object BriefingReducer {
    private fun updateDraftMap(
        drafts: ImmutableMap<String, ComposerDraftSnapshot>,
        targetKey: String,
        text: String,
        attachments: ImmutableList<ChatAttachmentDraft>,
    ): ImmutableMap<String, ComposerDraftSnapshot> {
        val snapshot = ComposerDraftSnapshot(text = text, attachments = attachments)
        return if (snapshot.hasContent) {
            (drafts + (targetKey to snapshot)).toPersistentMap()
        } else {
            (drafts - targetKey).toPersistentMap()
        }
    }

    fun edit(state: BriefingUiState, text: String): BriefingUiState {
        val key = state.activeDraftTargetKey
        val textChanged = text != state.input
        return state.copy(
            input = text,
            draftsByTarget = updateDraftMap(state.draftsByTarget, key, text, state.attachments),
            undoByTarget = if (textChanged) (state.undoByTarget - key).toPersistentMap() else state.undoByTarget,
            undoExpectedTextByTarget = if (textChanged) (state.undoExpectedTextByTarget - key).toPersistentMap() else state.undoExpectedTextByTarget,
            resultMessage = null,
            resultIsError = false,
        )
    }

    fun addAttachment(state: BriefingUiState, attachment: ChatAttachmentDraft): BriefingUiState {
        if (state.attachments.size >= ChatAttachmentDraft.MAX_ATTACHMENTS) {
            return state.copy(
                resultMessage = "첨부 파일은 최대 ${ChatAttachmentDraft.MAX_ATTACHMENTS}개까지 보낼 수 있습니다.",
                resultIsError = true,
            )
        }
        val nextTotal = state.attachments.sumOf { it.sizeBytes } + attachment.sizeBytes
        if (nextTotal > ChatAttachmentDraft.MAX_TOTAL_BYTES) {
            return state.copy(
                resultMessage = "전체 첨부 용량은 최대 12MB까지 보낼 수 있습니다.",
                resultIsError = true,
            )
        }
        val nextAttachments = (state.attachments + attachment).toImmutableList()
        val key = state.activeDraftTargetKey
        return state.copy(
            attachments = nextAttachments,
            draftsByTarget = updateDraftMap(state.draftsByTarget, key, state.input, nextAttachments),
            resultMessage = null,
            resultIsError = false,
        )
    }

    fun removeAttachment(state: BriefingUiState, attachmentId: String): BriefingUiState {
        val nextAttachments = state.attachments.filterNot { it.id == attachmentId }.toImmutableList()
        val key = state.activeDraftTargetKey
        return state.copy(
            attachments = nextAttachments,
            draftsByTarget = updateDraftMap(state.draftsByTarget, key, state.input, nextAttachments),
            resultMessage = null,
            resultIsError = false,
        )
    }

    fun applyStarter(
        state: BriefingUiState,
        prompt: String,
        mode: StarterDraftApplyMode,
    ): BriefingUiState {
        val key = state.activeDraftTargetKey
        val applied = ComposerDraftProtection.applyStarter(
            existingText = state.input,
            existingAttachments = state.attachments,
            prompt = prompt,
            mode = mode,
        )
        return state.copy(
            input = applied.text,
            attachments = applied.attachments,
            draftsByTarget = updateDraftMap(state.draftsByTarget, key, applied.text, applied.attachments),
            undoByTarget = (state.undoByTarget + (key to applied.previousSnapshot)).toPersistentMap(),
            undoExpectedTextByTarget = (state.undoExpectedTextByTarget + (key to applied.text)).toPersistentMap(),
            cursorToEndRevision = state.cursorToEndRevision + 1,
            resultMessage = null,
            resultIsError = false,
        )
    }

    fun undoStarter(state: BriefingUiState): BriefingUiState {
        val key = state.activeDraftTargetKey
        val previous = state.activeUndoSnapshot ?: return state.copy(
            undoByTarget = (state.undoByTarget - key).toPersistentMap(),
            undoExpectedTextByTarget = (state.undoExpectedTextByTarget - key).toPersistentMap(),
        )
        return state.copy(
            input = previous.text,
            draftsByTarget = updateDraftMap(state.draftsByTarget, key, previous.text, state.attachments),
            undoByTarget = (state.undoByTarget - key).toPersistentMap(),
            undoExpectedTextByTarget = (state.undoExpectedTextByTarget - key).toPersistentMap(),
            cursorToEndRevision = state.cursorToEndRevision + 1,
            resultMessage = null,
            resultIsError = false,
        )
    }

    fun dismissUndo(state: BriefingUiState): BriefingUiState {
        val key = state.activeDraftTargetKey
        if (key !in state.undoByTarget && key !in state.undoExpectedTextByTarget) return state
        return state.copy(
            undoByTarget = (state.undoByTarget - key).toPersistentMap(),
            undoExpectedTextByTarget = (state.undoExpectedTextByTarget - key).toPersistentMap(),
        )
    }

    fun selectModel(state: BriefingUiState, selection: ChatModelOption?) =
        state.copy(selectedModel = selection)

    fun selectProjectTarget(state: BriefingUiState, projectId: String?): BriefingUiState {
        val normalizedNext = projectId?.trim()?.takeIf { it.isNotEmpty() }
        if (normalizedNext == state.selectedProjectId) {
            return state
        }
        val currentKey = state.activeDraftTargetKey
        val savedDrafts = updateDraftMap(state.draftsByTarget, currentKey, state.input, state.attachments)
        val nextKey = HomeDraftTargetKey.forProject(normalizedNext)
        val restored = savedDrafts[nextKey] ?: ComposerDraftSnapshot()
        return state.copy(
            selectedProjectId = normalizedNext,
            input = restored.text,
            attachments = restored.attachments,
            draftsByTarget = savedDrafts,
            cursorToEndRevision = state.cursorToEndRevision + 1,
            resultMessage = null,
            resultIsError = false,
        )
    }

    fun sessionResolved(state: BriefingUiState, session: ProjectSessionSummary): BriefingUiState {
        val sessionChanged = state.sessionId != null && state.sessionId != session.sessionId
        val nextProvider = session.provider?.takeIf { it.isNotBlank() } ?: if (sessionChanged) null else state.currentProvider
        val nextAccountId = session.accountId?.takeIf { it.isNotBlank() } ?: if (sessionChanged) null else state.currentAccountId
        val nextHostLoginInUse = nextAccountId == null &&
            nextProvider != null &&
            session.hostLoginInUse &&
            session.provider?.trim()?.equals(nextProvider.trim(), ignoreCase = true) == true
        return state.copy(
            sessionId = session.sessionId,
            currentModel = session.model?.takeIf { it.isNotBlank() } ?: if (sessionChanged) null else state.currentModel,
            currentProvider = nextProvider,
            currentAccountId = nextAccountId,
            currentHostLoginInUse = nextHostLoginInUse,
            selectedModel = if (sessionChanged) null else state.selectedModel,
            isAwaitingReply = state.isAwaitingReply || session.isActiveTurn,
        )
    }

    fun isProjectTargetedInput(state: BriefingUiState): Boolean =
        state.selectedProjectId != null || parseHomeProjectDirective(state.input) != null

    fun canSend(state: BriefingUiState, sessionId: String? = state.sessionId): Boolean {
        if (state.isSending) return false
        if (isProjectTargetedInput(state)) {
            return state.input.isNotBlank()
        }
        return (state.input.isNotBlank() || state.attachments.isNotEmpty()) &&
            (sessionId ?: state.sessionId) != null
    }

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
        val key = state.activeDraftTargetKey
        return state.copy(
            sessionId = resolvedSessionId ?: state.sessionId,
            input = "",
            attachments = persistentListOf(),
            draftsByTarget = (state.draftsByTarget - key).toPersistentMap(),
            undoByTarget = (state.undoByTarget - key).toPersistentMap(),
            undoExpectedTextByTarget = (state.undoExpectedTextByTarget - key).toPersistentMap(),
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
                genuiBlocks = msg.genuiBlocks,
                displayText = msg.displayContent,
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
        val nextProvider = detail.session.provider?.takeIf { it.isNotBlank() }
        val nextAccountId = detail.session.accountId?.takeIf { it.isNotBlank() }
        val nextHostLoginInUse = nextAccountId == null && nextProvider != null && detail.session.hostLoginInUse
        return state.copy(
            sessionId = detail.session.sessionId,
            currentModel = detail.session.model?.takeIf { it.isNotBlank() },
            currentProvider = nextProvider,
            currentAccountId = nextAccountId,
            currentHostLoginInUse = nextHostLoginInUse,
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
            resultMessage = formatUserFacingNetworkError(message),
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
    data class AlreadySubmitted(val message: String) : FormSubmitState
    @Immutable
    data class Failed(val message: String) : FormSubmitState
}
