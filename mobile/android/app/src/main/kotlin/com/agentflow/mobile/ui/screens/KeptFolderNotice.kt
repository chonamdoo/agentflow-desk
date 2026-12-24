package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.domain.repository.KeptFolder

private val NOTHING_KEPT = setOf("none", "removed")
private val EXPLAINED_BY_MESSAGE = setOf("unsafe_worktree", "inspection_failed", "open_handles", "cleanup_busy")

internal fun keptFolderNotice(folder: KeptFolder): String? {
    if (folder.status in NOTHING_KEPT) return null
    val reason = folder.reason?.trim()?.takeIf { it.isNotEmpty() }
    val message = folder.message?.trim()?.takeIf { it.isNotEmpty() }
    val known = reason?.let(::keptFolderReason)
    val detail = when {
        known == null -> message ?: reason?.let { "까닭 코드: $it" } ?: reasonTheStatusImplies(folder.status)
        reason in EXPLAINED_BY_MESSAGE && message != null -> "$known\n$message"
        else -> known
    }
    return listOfNotNull(keptFolderStatus(folder.status), detail).joinToString("\n")
}

private fun reasonTheStatusImplies(status: String) = when (status) {
    "kept_changes" -> keptFolderReason("dirty_files")
    "skipped_external" -> keptFolderReason("external_origin")
    else -> null
}

private fun keptFolderStatus(status: String) = when (status) {
    "kept_changes" -> "변경된 작업 폴더 보존됨"
    "skipped_external" -> "외부 작업 폴더 보존됨"
    "failed" -> "작업 폴더 정리 실패"
    else -> "작업 폴더 상태 확인 필요"
}

private fun keptFolderReason(reason: String): String? = when (reason) {
    "external_origin" -> "외부에서 등록한 폴더를 보존했습니다."
    "unknown_origin" -> "생성 출처를 확인할 수 없어 폴더를 보존했습니다."
    "unapproved_repository", "unsafe_worktree" -> "안전상 워크트리 폴더를 보존했습니다."
    "identity_unavailable" -> "등록 지문을 확인할 수 없어 폴더를 보존했습니다."
    "identity_mismatch", "path_changed" -> "경로나 워크트리가 바뀌어 폴더를 보존했습니다."
    "active_session" -> "이 경로를 사용하는 실행 중인 세션이나 턴이 있어 폴더를 보존했습니다."
    "open_terminal" -> "터미널이 열려 있어 폴더를 보존했습니다."
    "dirty_files" -> "커밋되지 않은 변경이나 추적되지 않은 파일이 있어 폴더를 보존했습니다."
    "ignored_files" -> "Git이 무시하는 파일이 있어 폴더를 보존했습니다."
    "git_locked", "cleanup_busy" -> "Git 잠금 또는 다른 정리 작업이 진행 중이어서 폴더를 보존했습니다."
    "open_handles" -> "폴더를 사용 중인 프로그램이 있어 폴더를 보존했습니다."
    "missing" -> "등록된 워크트리 폴더를 찾을 수 없습니다."
    "inspection_failed" -> "워크트리 안전 검사를 완료할 수 없어 폴더를 보존했습니다."
    "session_unarchived" -> "보관이 해제되어 폴더를 보존했습니다."
    "already_removed" -> "이미 삭제가 완료된 워크트리입니다."
    else -> null
}
