package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RunDiffFile

private const val DETACHED_HEAD = "HEAD (no branch)"
private val UNMERGED_STATUSES = setOf("DD", "AU", "UD", "UA", "DU", "AA", "UU")

data class GitChange(val status: String, val path: String) {
    val isConflicted: Boolean
        get() = status in UNMERGED_STATUSES

    val isStaged: Boolean
        get() = !isConflicted && status.isNotEmpty() && status[0] !in " ?"

    val isPartlyStaged: Boolean
        get() = isStaged && status.getOrElse(1) { ' ' } != ' '
}

class SubfolderCommitException : Exception(
    "저장소의 하위 폴더에서 시작한 대화라 고른 파일을 정확히 가리킬 수 없어요. 아무것도 커밋하지 않았어요. 컴퓨터에서 커밋해 주세요.",
)

fun ProjectRecord.Git.checkedOutBranch(): String? = branch?.takeUnless { it.isBlank() || it == DETACHED_HEAD }

data class GitPushed(val remote: String, val branch: String)

data class PullChecks(val state: String, val total: Int, val passed: Int, val failed: Int, val pending: Int)

data class PullFile(val path: String, val additions: Int, val deletions: Int)

data class PullRequest(
    val id: String,
    val number: Int,
    val title: String,
    val state: String,
    val headBranch: String,
    val baseBranch: String,
    val headSha: String?,
    val checks: PullChecks,
    val reviewDecision: String,
    val approvals: Int,
    val mergeable: String,
    val linkedIssues: List<Int>,
    val additions: Int,
    val deletions: Int,
    val changedFiles: Int,
    val files: List<PullFile>,
) {
    fun mergeBlock(): String? = when {
        state == "draft" -> "초안이라 병합할 수 없어요. GitHub에서 초안을 풀어 주세요."
        state == "merged" -> "이미 병합된 PR이에요."
        state == "closed" -> "닫힌 PR이라 병합할 수 없어요."
        state != "open" -> "PR 상태를 알 수 없어 병합할 수 없어요 ($state)."
        mergeable == "conflicting" -> "$baseBranch 브랜치와 충돌이 있어요. 충돌을 먼저 풀어 주세요."
        checks.state == "failure" -> "실패한 검사가 있어요. 검사를 고친 뒤 병합해 주세요."
        checks.state == "pending" -> "검사가 아직 끝나지 않았어요. 끝난 뒤 새로 고쳐 주세요."
        headSha.isNullOrBlank() -> "PR의 마지막 커밋을 확인하지 못해 병합할 수 없어요."
        else -> null
    }
}

data class SessionPull(val pull: PullRequest?, val notice: String?, val connected: Boolean = notice == null) {
    fun mergeBlock(): String? = when {
        pull == null -> "병합할 PR이 없어요."
        pull.mergeBlock() != null -> pull.mergeBlock()
        connected -> null
        else -> notice ?: "컴퓨터의 GitHub 연결을 확인해 주세요."
    }
}

interface GitWork {
    suspend fun diff(host: HostProfile, session: String): Result<List<RunDiffFile>>
    suspend fun pull(host: HostProfile, session: String): Result<SessionPull>
    suspend fun sync(host: HostProfile, project: String): Result<Unit>
    suspend fun commit(host: HostProfile, session: String, message: String, paths: List<String>): Result<String>
    suspend fun push(host: HostProfile, session: String, branch: String, target: String): Result<GitPushed>
    suspend fun merge(host: HostProfile, pull: PullRequest): Result<Boolean>
}
