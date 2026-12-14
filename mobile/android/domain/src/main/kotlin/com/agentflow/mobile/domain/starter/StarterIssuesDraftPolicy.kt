package com.agentflow.mobile.domain.starter

import com.agentflow.mobile.core.model.StarterIssueItem
import com.agentflow.mobile.core.model.StarterIssueRef
import com.agentflow.mobile.core.model.StarterIssueRevalidationResult
import com.agentflow.mobile.core.model.StarterIssueRevalidationStatus
import com.agentflow.mobile.core.model.StarterIssuesListResult
import java.util.concurrent.atomic.AtomicLong

data class StarterDraftComposerState(
    val draftText: String = "",
    val hasAttachments: Boolean = false,
    val isImeComposing: Boolean = false,
    val hasConflict: Boolean = false,
    val isSending: Boolean = false,
    val isRestoring: Boolean = false,
    val selectedIssueRef: StarterIssueRef? = null,
    val isReadOnlyScope: Boolean = false,
    val activeProjectId: String? = null,
    val hostSessionKey: String? = null,
)

enum class StarterDraftPreservationReason {
    NON_EMPTY_DRAFT,
    HAS_ATTACHMENTS,
    IME_COMPOSING,
    CONFLICT_ACTIVE,
    SENDING_IN_PROGRESS,
    RESTORING_IN_PROGRESS,
    MISSING_ACTIVE_PROJECT,
    PROJECT_MISMATCH,
    INVALID_ISSUE_NUMBER,
    INVALID_REPO,
    BLANK_EXAMPLE,
}

sealed interface StarterDraftInsertionOutcome {
    data class Filled(
        val nextState: StarterDraftComposerState,
        val autoSendTriggered: Boolean = false,
    ) : StarterDraftInsertionOutcome

    data class PreservedExisting(
        val currentState: StarterDraftComposerState,
        val reason: StarterDraftPreservationReason,
        val autoSendTriggered: Boolean = false,
    ) : StarterDraftInsertionOutcome
}

sealed interface StarterPreSendOutcome {
    data class Allowed(
        val verifiedRef: StarterIssueRef,
    ) : StarterPreSendOutcome

    data class BlockedPreservingDraft(
        val nextState: StarterDraftComposerState,
        val status: StarterIssueRevalidationStatus,
        val errorCode: String? = null,
    ) : StarterPreSendOutcome
}

object StarterIssuesDraftPolicy {
    private val ansiEscapeRegex = Regex("\u001B\\[[;\\d]*[ -/]*[@-~]")

    fun sanitizePlainTitle(raw: String): String {
        val withoutAnsi = ansiEscapeRegex.replace(raw, "")
        val cleaned = buildString(withoutAnsi.length) {
            var previousWasSpace = false
            for (ch in withoutAnsi) {
                if (ch == '\r' || ch == '\n' || ch == '\t') {
                    if (!previousWasSpace && isNotEmpty()) {
                        append(' ')
                        previousWasSpace = true
                    }
                    continue
                }
                if (Character.isISOControl(ch)) continue
                append(ch)
                previousWasSpace = ch == ' '
            }
        }.trim()
        return if (cleaned.length <= StarterIssuesListResult.MAX_TITLE_CHARS) {
            cleaned
        } else {
            cleaned.take(StarterIssuesListResult.MAX_TITLE_CHARS)
        }
    }

    fun preservationBlocker(state: StarterDraftComposerState): StarterDraftPreservationReason? = when {
        state.isSending -> StarterDraftPreservationReason.SENDING_IN_PROGRESS
        state.isRestoring -> StarterDraftPreservationReason.RESTORING_IN_PROGRESS
        state.hasConflict -> StarterDraftPreservationReason.CONFLICT_ACTIVE
        state.isImeComposing -> StarterDraftPreservationReason.IME_COMPOSING
        state.hasAttachments -> StarterDraftPreservationReason.HAS_ATTACHMENTS
        state.draftText.isNotBlank() -> StarterDraftPreservationReason.NON_EMPTY_DRAFT
        state.activeProjectId.isNullOrBlank() -> StarterDraftPreservationReason.MISSING_ACTIVE_PROJECT
        else -> null
    }

    fun canShowStarterCards(state: StarterDraftComposerState): Boolean =
        preservationBlocker(state) == null

    fun fillFromUsageExample(
        state: StarterDraftComposerState,
        exampleDraft: String,
    ): StarterDraftInsertionOutcome {
        val blocker = preservationBlocker(state)
        if (blocker != null) {
            return StarterDraftInsertionOutcome.PreservedExisting(
                currentState = state,
                reason = blocker,
                autoSendTriggered = false,
            )
        }
        val cleanExample = sanitizePlainTitle(exampleDraft)
        if (cleanExample.isEmpty()) {
            return StarterDraftInsertionOutcome.PreservedExisting(
                currentState = state,
                reason = StarterDraftPreservationReason.BLANK_EXAMPLE,
                autoSendTriggered = false,
            )
        }
        return StarterDraftInsertionOutcome.Filled(
            nextState = state.copy(
                draftText = cleanExample,
                selectedIssueRef = null,
            ),
            autoSendTriggered = false,
        )
    }

    fun fillFromStarterIssue(
        state: StarterDraftComposerState,
        projectId: String,
        item: StarterIssueItem,
    ): StarterDraftInsertionOutcome {
        val blocker = preservationBlocker(state)
        if (blocker != null) {
            return StarterDraftInsertionOutcome.PreservedExisting(
                currentState = state,
                reason = blocker,
                autoSendTriggered = false,
            )
        }
        if (projectId.trim() != state.activeProjectId?.trim()) {
            return StarterDraftInsertionOutcome.PreservedExisting(
                currentState = state,
                reason = StarterDraftPreservationReason.PROJECT_MISMATCH,
                autoSendTriggered = false,
            )
        }
        if (item.number <= 0L) {
            return StarterDraftInsertionOutcome.PreservedExisting(
                currentState = state,
                reason = StarterDraftPreservationReason.INVALID_ISSUE_NUMBER,
                autoSendTriggered = false,
            )
        }
        val cleanRepo = item.repo.trim()
        if (cleanRepo.isEmpty()) {
            return StarterDraftInsertionOutcome.PreservedExisting(
                currentState = state,
                reason = StarterDraftPreservationReason.INVALID_REPO,
                autoSendTriggered = false,
            )
        }
        val ref = StarterIssueRef(
            projectId = projectId.trim(),
            repo = cleanRepo,
            number = item.number,
        )
        return StarterDraftInsertionOutcome.Filled(
            nextState = state.copy(
                draftText = "#${item.number} ",
                selectedIssueRef = ref,
            ),
            autoSendTriggered = false,
        )
    }

    fun applyPreSendRevalidation(
        state: StarterDraftComposerState,
        revalidation: StarterIssueRevalidationResult,
    ): StarterPreSendOutcome {
        val currentRef = state.selectedIssueRef
        if (state.isReadOnlyScope) {
            return StarterPreSendOutcome.BlockedPreservingDraft(
                nextState = state.copy(selectedIssueRef = null),
                status = StarterIssueRevalidationStatus.FORBIDDEN,
                errorCode = "readonly_scope",
            )
        }
        val verifiedItem = revalidation.item
        val verifiedRepo = revalidation.repo
        if (
            currentRef != null &&
            !state.activeProjectId.isNullOrBlank() &&
            state.activeProjectId.trim() == currentRef.projectId &&
            revalidation.valid &&
            revalidation.status == StarterIssueRevalidationStatus.OK &&
            verifiedItem != null &&
            revalidation.number == currentRef.number &&
            verifiedItem.number == currentRef.number &&
            verifiedItem.repo.equals(currentRef.repo, ignoreCase = true) &&
            (verifiedRepo == null || verifiedRepo.equals(currentRef.repo, ignoreCase = true))
        ) {
            return StarterPreSendOutcome.Allowed(currentRef)
        }
        return StarterPreSendOutcome.BlockedPreservingDraft(
            nextState = state.copy(selectedIssueRef = null),
            status = if (revalidation.valid) StarterIssueRevalidationStatus.REPO_MISMATCH else revalidation.status,
            errorCode = revalidation.errorCode,
        )
    }
}

class StarterIssuesRequestGuard {
    private val lock = Any()
    private val generation = AtomicLong(0L)
    private var activeProjectId: String? = null
    private var activeSessionKey: String? = null

    fun beginRequest(projectId: String?, sessionKey: String?): Long = synchronized(lock) {
        activeProjectId = projectId
        activeSessionKey = sessionKey
        generation.incrementAndGet()
    }

    fun invalidate() {
        synchronized(lock) {
            activeProjectId = null
            activeSessionKey = null
            generation.incrementAndGet()
        }
    }

    fun isCurrent(token: Long, projectId: String?, sessionKey: String?): Boolean = synchronized(lock) {
        generation.get() == token &&
            activeProjectId == projectId &&
            activeSessionKey == sessionKey
    }
}
