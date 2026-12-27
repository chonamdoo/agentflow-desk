package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

enum class SessionPromoteTarget(val wire: String) {
    NOTE("note"),
    PRD("prd"),
    PROJECT("project");

    companion object {
        fun fromWire(raw: String?): SessionPromoteTarget? =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() }
    }
}

@Immutable
data class SessionPromoteRequest(
    val target: SessionPromoteTarget,
    val title: String? = null,
    val filename: String? = null,
    val projectId: String? = null,
) {
    val cleanTitle: String? = title?.trim()?.takeIf { it.isNotEmpty() }
    val cleanFilename: String? = filename?.trim()?.takeIf { it.isNotEmpty() }
    val cleanProjectId: String? = projectId?.trim()?.takeIf { it.isNotEmpty() }
}

@Immutable
data class SessionPromoteOutcome(
    val target: SessionPromoteTarget,
    val fileName: String? = null,
    val path: String? = null,
    val markdown: String? = null,
    val action: String? = null,
    val projectId: String? = null,
    val projectPath: String? = null,
    val title: String? = null,
    val prdMarkdown: String? = null,
    val prdPath: String? = null,
)

@Immutable
data class SessionCheckpoint(
    val sessionId: String,
    val index: Int,
    val ref: String,
    val commit: String,
    val turnId: String? = null,
    val createdAt: String? = null,
) {
    val id: String get() = "$sessionId#$index"
    val shortCommit: String get() = commit.take(7)
}

@Immutable
data class SessionRestoreRequest(
    val turnId: String? = null,
    val index: Int? = null,
    val paths: List<String> = emptyList(),
) {
    val cleanTurnId: String? = turnId?.trim()?.takeIf { it.isNotEmpty() }
    val cleanIndex: Int? = index?.takeIf { it >= 0 }
    val cleanPaths: List<String> = paths.map { it.trim() }.filter { it.isNotEmpty() }
    val isValid: Boolean get() = (cleanTurnId != null) != (cleanIndex != null)

    companion object {
        fun forIndex(index: Int, paths: List<String> = emptyList()) =
            SessionRestoreRequest(index = index, paths = paths)

        fun forTurn(turnId: String, paths: List<String> = emptyList()) =
            SessionRestoreRequest(turnId = turnId, paths = paths)
    }
}

@Immutable
data class SessionRestoreOutcome(
    val index: Int,
    val restored: List<String> = emptyList(),
    val deleted: List<String> = emptyList(),
    val lessonCaptureFailed: Boolean = false,
) {
    val changedCount: Int get() = restored.size + deleted.size
}

@Immutable
data class SessionDerivedCapabilities(
    val supportsCheckpoints: Boolean = false,
    val supportsPromote: Boolean = false,
) {
    companion object {
        const val SCHEMA_VERSION = 1
        const val CAPABILITY_CHECKPOINTS = "sessions.checkpoints"
        const val CAPABILITY_PROMOTE = "sessions.promote"
    }
}

@Immutable
data class SessionDerivedContext(
    val capabilities: SessionDerivedCapabilities = SessionDerivedCapabilities(),
    val everydaySessions: List<ProjectSessionSummary> = emptyList(),
)

object SessionPromoteGate {
    fun blockReasonKo(
        scope: String?,
        capabilities: SessionDerivedCapabilities?,
        isDisconnected: Boolean,
        session: ProjectSessionSummary?,
    ): String? {
        if (isDisconnected) return "서버 연결이 끊겨 메모를 저장할 수 없어요."
        val resolved = MobileScope.fromWire(scope)
        if (resolved == MobileScope.MOBILE_READONLY) {
            return "보기 전용 연결에서는 생각 메모를 서버에 저장할 수 없어요."
        }
        if (resolved != MobileScope.MOBILE_STANDARD) {
            return "권한을 확인한 뒤 서버에 저장하세요."
        }
        if (capabilities?.supportsPromote != true) {
            return "현재 서버에서 메모 승격 기능을 지원하지 않아요."
        }
        if (session == null) {
            return "노트나 PRD로 저장할 일반·아이디어·문서 대화가 없어요."
        }
        if (session.isArchived) {
            return "보관된 대화는 서버 노트로 저장할 수 없어요."
        }
        if (!session.isEverydayMode) {
            return "일반·아이디어·문서 대화만 서버 노트나 PRD로 저장할 수 있어요."
        }
        return null
    }

    fun successMessageKo(outcome: SessionPromoteOutcome): Pair<String, String?> = when (outcome.target) {
        SessionPromoteTarget.NOTE -> "노트를 저장했어요: ${outcome.fileName ?: "메모"}" to outcome.path
        SessionPromoteTarget.PRD -> "PRD를 저장했어요: ${outcome.fileName ?: "PRD"}" to outcome.path
        SessionPromoteTarget.PROJECT -> "프로젝트 PRD 초안을 만들었어요: ${outcome.title ?: "초안"}" to outcome.prdPath
    }

    fun errorMessageKo(code: String?, serverMessage: String?): String {
        val normalized = code?.trim()?.lowercase()
        val trimmed = serverMessage?.trim()?.takeIf { it.isNotEmpty() }
        return when (normalized) {
            "mobile_readonly", "readonly_forbidden", "mobile_scope_denied", "forbidden", "owner_required" ->
                "보기 전용 연결에서는 생각 메모를 서버에 저장할 수 없어요."
            "af_session_unsupported" -> "실행 관리 대화는 노트로 저장할 수 없어요."
            "invalid_session_mode" -> "일반·아이디어·문서 대화만 서버 노트나 PRD로 저장할 수 있어요."
            "file_already_exists" -> "같은 이름의 파일이 이미 있어요."
            "project_archived" -> "보관된 프로젝트에는 저장할 수 없어요."
            else -> trimmed ?: "서버에 저장하지 못했어요."
        }
    }
}

object SessionRestoreGate {
    fun blockReasonKo(
        scope: String?,
        capabilities: SessionDerivedCapabilities?,
        isDisconnected: Boolean,
        session: ProjectSessionSummary?,
    ): String? {
        if (isDisconnected) return "서버 연결이 끊겨 파일을 되돌릴 수 없어요."
        val resolved = MobileScope.fromWire(scope)
        if (resolved == MobileScope.MOBILE_READONLY) {
            return "보기 전용 연결에서는 파일을 되돌릴 수 없어요."
        }
        if (resolved != MobileScope.MOBILE_STANDARD) {
            return "권한을 확인한 뒤 파일을 되돌리세요."
        }
        if (capabilities?.supportsCheckpoints != true) {
            return "현재 서버에서 체크포인트 복원을 지원하지 않아요."
        }
        if (session == null) return "확인할 대화를 선택하세요."
        if (session.isEverydayMode) return "Git 저장소가 없는 대화라 파일을 되돌릴 수 없어요."
        if (session.sessionId.startsWith("af:") || !session.afRun.isNullOrBlank()) {
            return "실행 관리 대화는 직접 되돌릴 수 없어요."
        }
        if (session.isSideChat) return "곁가지 대화에서는 파일을 되돌릴 수 없어요."
        if (session.forkKind.equals("review", ignoreCase = true)) {
            return "리뷰 대화에서는 파일을 되돌릴 수 없어요."
        }
        if (session.isArchived) return "보관된 대화에서는 파일을 되돌릴 수 없어요."
        if (!session.worktreeRemovedAt.isNullOrBlank()) return "작업 폴더가 삭제되어 되돌릴 수 없어요."
        if (session.isActiveTurn || session.status.trim().lowercase() == "waiting") {
            return "답변이 진행 중이에요. 멈추거나 끝난 뒤에 되돌리세요."
        }
        val effective = session.effectiveAutonomy?.trim()?.lowercase()
        val requested = session.autonomy?.trim()?.lowercase()
        if (effective == "read_only" || requested == "read_only") {
            return "읽기 전용 대화에서는 파일을 되돌릴 수 없어요."
        }
        return null
    }

    fun successMessageKo(outcome: SessionRestoreOutcome): String {
        val base = when (val count = outcome.changedCount) {
            0 -> "되돌릴 파일이 없어요"
            1 -> "파일 1개를 되돌렸어요"
            else -> "파일 ${count}개를 되돌렸어요"
        }
        return if (outcome.lessonCaptureFailed) "$base (기록 저장은 실패했어요)" else base
    }

    fun listErrorMessageKo(code: String?, serverMessage: String?): String {
        val normalized = code?.trim()?.lowercase()
        val trimmed = serverMessage?.trim()?.takeIf { it.isNotEmpty() }
        return when (normalized) {
            "mobile_readonly", "readonly_forbidden", "mobile_scope_denied", "forbidden", "owner_required" ->
                "보기 전용 연결에서는 체크포인트 목록을 볼 수 없어요."
            "session_read_only", "session_archived", "turn_running",
            "af_session_unsupported", "everyday_session_no_git", "not_a_git_repo", "worktree_removed", ->
                errorMessageKo(normalized, trimmed)
            else -> if (trimmed == null) "체크포인트 목록을 불러오지 못했습니다" else "체크포인트 목록을 불러오지 못했습니다: $trimmed"
        }
    }

    fun errorMessageKo(code: String?, serverMessage: String?): String {
        val normalized = code?.trim()?.lowercase()
        val trimmed = serverMessage?.trim()?.takeIf { it.isNotEmpty() }
        return when (normalized) {
            "mobile_readonly", "readonly_forbidden", "mobile_scope_denied", "forbidden", "owner_required" ->
                "보기 전용 연결에서는 파일을 되돌릴 수 없어요."
            "session_read_only" -> "읽기 전용 대화에서는 파일을 되돌릴 수 없어요."
            "session_archived" -> "보관된 대화에서는 파일을 되돌릴 수 없어요."
            "turn_running" -> "답변이 진행 중이에요. 멈추거나 끝난 뒤에 되돌리세요."
            "af_session_unsupported" -> "실행 관리 대화는 직접 되돌릴 수 없어요."
            "everyday_session_no_git", "not_a_git_repo" -> "Git 저장소가 없는 대화라 파일을 되돌릴 수 없어요."
            "worktree_removed" -> "작업 폴더가 삭제되어 되돌릴 수 없어요."
            "checkpoint_not_found" -> "선택한 체크포인트를 찾지 못했어요."
            "no_baseline" -> "이 답변 이전의 기준 시점이 없어요."
            "invalid_path", "invalid_request" -> "되돌릴 경로 또는 요청을 확인하세요."
            "restore_failed" -> if (trimmed == null) "되돌리기 실패" else "되돌리기 실패: $trimmed"
            else -> if (trimmed == null) "되돌리기 실패" else "되돌리기 실패: $trimmed"
        }
    }
}
