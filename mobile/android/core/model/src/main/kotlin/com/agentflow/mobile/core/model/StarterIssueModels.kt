package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

enum class StarterIssuesStatus {
    OK,
    STALE,
    UNLINKED,
    SYNC_FAILED,
    NEVER_SYNCED,
    NOT_FOUND,
    UNSUPPORTED,
    OFFLINE,
    FORBIDDEN,
    UNAUTHORIZED,
    CONFLICT,
}

enum class StarterIssueRevalidationStatus {
    OK,
    STALE,
    UNLINKED,
    SYNC_FAILED,
    NEVER_SYNCED,
    REPO_MISMATCH,
    CLOSED,
    NOT_FOUND,
    NOT_LINKED,
    UNSUPPORTED,
    OFFLINE,
    FORBIDDEN,
    UNAUTHORIZED,
    CONFLICT,
}

enum class StarterIssueConflictKind {
    HOST_BOOT_HOLD,
    QUARANTINE,
    ADOPTING,
    ESTOP_ACTIVE,
    OTHER,
}

enum class StarterIssueForbiddenKind {
    READONLY_SCOPE,
    PROJECT_FORBIDDEN,
    QA_NODE_FORBIDDEN,
    OTHER,
}

enum class StarterIssueReasonKind {
    NEEDS_CONFIRMATION,
    FAILED_WORK,
    LINKED_OPEN,
}

enum class StarterIssueLinkSource {
    SESSION,
    WORK_ITEM,
    SESSION_AND_WORK_ITEM,
}

@Immutable
data class StarterIssueItem(
    val repo: String,
    val number: Long,
    val title: String,
    val state: String,
    val reasonKind: StarterIssueReasonKind,
    val lastActivityAt: String,
    val latestSessionId: String? = null,
    val latestSessionTitle: String? = null,
    val linkedSessionCount: Int = 0,
    val linkSource: StarterIssueLinkSource = StarterIssueLinkSource.SESSION,
)

@Immutable
data class StarterIssueRef(
    val projectId: String,
    val repo: String,
    val number: Long,
)

@Immutable
data class StarterIssuesListResult(
    val status: StarterIssuesStatus,
    val repo: String? = null,
    val syncedAt: String? = null,
    val staleAfterSec: Long = DEFAULT_STALE_AFTER_SEC,
    val items: List<StarterIssueItem> = emptyList(),
    val errorCode: String? = null,
    val errorMessage: String? = null,
    val forbiddenKind: StarterIssueForbiddenKind? = null,
    val conflictKind: StarterIssueConflictKind? = null,
) {
    val safeItems: List<StarterIssueItem>
        get() = if (status == StarterIssuesStatus.OK) items else emptyList()

    companion object {
        const val DEFAULT_LIMIT: Int = 3
        const val MAX_LIMIT: Int = 3
        const val DEFAULT_STALE_AFTER_SEC: Long = 900L
        const val MAX_TITLE_CHARS: Int = 140
    }
}

@Immutable
data class StarterIssueRevalidationResult(
    val valid: Boolean,
    val status: StarterIssueRevalidationStatus,
    val repo: String? = null,
    val number: Long,
    val syncedAt: String? = null,
    val staleAfterSec: Long = StarterIssuesListResult.DEFAULT_STALE_AFTER_SEC,
    val item: StarterIssueItem? = null,
    val errorCode: String? = null,
    val errorMessage: String? = null,
    val forbiddenKind: StarterIssueForbiddenKind? = null,
    val conflictKind: StarterIssueConflictKind? = null,
)
