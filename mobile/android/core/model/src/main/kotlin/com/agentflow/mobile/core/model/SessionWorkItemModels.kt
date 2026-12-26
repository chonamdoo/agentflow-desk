package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

enum class SessionWorkItemStatus(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
    val isTerminal: Boolean,
) {
    OPEN("open", "열림", StatusTone.IDLE, false),
    IN_PROGRESS("in_progress", "진행 중", StatusTone.RUNNING, false),
    BLOCKED("blocked", "차단", StatusTone.NEEDS, false),
    VERIFIED_DONE("verified_done", "완료 확인", StatusTone.DONE, true),
    DROPPED_BY_USER("dropped_by_user", "사용자 제외", StatusTone.IDLE, true);

    companion object {
        fun fromWire(raw: String?): SessionWorkItemStatus =
            entries.firstOrNull { it.wire.equals(raw?.trim(), ignoreCase = true) } ?: OPEN
    }
}

@Immutable
data class SessionWorkItem(
    val id: String,
    val sessionId: String,
    val projectId: String? = null,
    val originTurnSeq: Long = 0L,
    val title: String,
    val assignee: String? = null,
    val dependsOn: List<String> = emptyList(),
    val verbatimConstraint: String? = null,
    val status: SessionWorkItemStatus = SessionWorkItemStatus.OPEN,
    val evidenceRef: String? = null,
    val revision: Long = 1L,
    val createdAt: String = "",
    val updatedAt: String = "",
    val pinned: Boolean = false,
    val humanProtected: Boolean = false,
    val lastEditor: WorkItemActor? = null,
) {
    val isProtectedFromAgent: Boolean
        get() = pinned || humanProtected || lastEditor == WorkItemActor.HUMAN
}

@Immutable
data class SessionWorkItemHistoryEntry(
    val id: Long,
    val sessionId: String,
    val workItemId: String,
    val revision: Long,
    val action: String,
    val actor: String,
    val fromStatus: SessionWorkItemStatus? = null,
    val toStatus: SessionWorkItemStatus,
    val title: String,
    val assignee: String? = null,
    val dependsOn: List<String> = emptyList(),
    val verbatimConstraint: String? = null,
    val evidenceRef: String? = null,
    val idempotencyKey: String? = null,
    val createdAt: String = "",
) {
    val actorLabelKo: String
        get() = when (actor.trim().lowercase()) {
            "user_host" -> "사용자·호스트"
            "agent_mcp" -> "에이전트 MCP"
            "system" -> "시스템"
            else -> actor.ifBlank { "시스템" }
        }

    val actionLabelKo: String
        get() = when (action.trim().lowercase()) {
            "created" -> "생성"
            "updated" -> "수정"
            "transitioned" -> "상태 변경"
            else -> action.ifBlank { "기록" }
        }
}

@Immutable
data class SessionWorkItemsSnapshot(
    val sessionId: String,
    val workItems: List<SessionWorkItem>,
    val completionAuthority: String = DEFAULT_COMPLETION_AUTHORITY,
    val isRunDoneTruth: Boolean = false,
    val deduplicated: Boolean = false,
    val seq: Long = 0L,
) {
    companion object {
        const val DEFAULT_COMPLETION_AUTHORITY: String = "session_work_item_ledger"
    }
}

@Immutable
data class SessionWorkItemHistorySnapshot(
    val sessionId: String,
    val workItemId: String? = null,
    val history: List<SessionWorkItemHistoryEntry>,
    val completionAuthority: String = SessionWorkItemsSnapshot.DEFAULT_COMPLETION_AUTHORITY,
    val isRunDoneTruth: Boolean = false,
)

data class CreateSessionWorkItemRequest(
    val title: String,
    val assignee: String? = null,
    val dependsOn: List<String> = emptyList(),
    val verbatimConstraint: String? = null,
    val idempotencyKey: String? = null,
)

data class TransitionSessionWorkItemRequest(
    val status: SessionWorkItemStatus,
    val expectedRevision: Long,
    val evidenceRef: String? = null,
    val idempotencyKey: String? = null,
    val allowReopen: Boolean? = null,
)

class SessionWorkItemConflictException(
    val errorCode: String? = null,
    override val message: String,
) : IllegalStateException(message)

class SessionWorkItemForbiddenException(
    val errorCode: String? = null,
    override val message: String,
) : IllegalStateException(message)
