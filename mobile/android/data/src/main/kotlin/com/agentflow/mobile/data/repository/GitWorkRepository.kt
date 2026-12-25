package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.UnifiedPatchParser
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.network.api.GitCommitRequestDto
import com.agentflow.mobile.core.network.api.GitPushRequestDto
import com.agentflow.mobile.core.network.api.GitWorkApi
import com.agentflow.mobile.core.network.api.GithubSyncRequestDto
import com.agentflow.mobile.core.network.api.MergePullRequestDto
import com.agentflow.mobile.core.network.api.PullRequestDto
import com.agentflow.mobile.core.network.dto.ApiErrorEnvelopeDto
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.GitPushed
import com.agentflow.mobile.domain.repository.GitWork
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.PullChecks
import com.agentflow.mobile.domain.repository.PullFile
import com.agentflow.mobile.domain.repository.PullRequest
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SessionPull
import com.agentflow.mobile.domain.repository.SubfolderCommitException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import javax.inject.Inject
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import retrofit2.Response

private const val MAX_CAUSE_LENGTH = 4_000
private const val MERGE_METHOD = "squash"
private const val REPOSITORY_ROOT_MARKER = ".git"
private const val UNCERTAIN_WRITE = "결과를 확인하지 못했어요. 이미 처리됐을 수 있으니 새로 고친 내용을 먼저 확인해 주세요."

private val gitErrorJson = Json { ignoreUnknownKeys = true }

private val GIT_REASONS = mapOf(
    "not_a_repo" to "이 대화의 작업 폴더는 Git 저장소가 아니에요.",
    "workdir_not_found" to "이 대화의 작업 폴더를 찾을 수 없어요.",
    "worktree_retiring" to "작업 폴더를 정리하는 중이라 할 수 없어요.",
    "invalid_path" to "커밋할 수 없는 파일 이름이 있어요.",
    "invalid_git_ref" to "브랜치 이름이 올바르지 않아요.",
    "git_commit_failed" to "Git이 커밋을 거절했어요.",
    "git_push_failed" to "Git이 푸시를 거절했어요.",
    "git_diff_failed" to "바뀐 내용을 읽지 못했어요.",
    "unregistered_remote" to "이 저장소에 등록되지 않은 원격이라 보내지 않았어요.",
    "detached_head" to "브랜치가 없는 상태라 푸시하지 않았어요.",
    "github_repo_not_configured" to "이 프로젝트에 GitHub 저장소가 연결되지 않았어요.",
    "head_sha_mismatch" to "PR에 새 커밋이 올라와 병합하지 않았어요. 바뀐 내용을 다시 확인해 주세요.",
    "github_merge_conflict" to "GitHub이 병합을 거절했어요.",
    "github_not_found" to "GitHub에서 PR을 찾지 못했어요.",
    "github_cli_failed" to "GitHub 요청이 실패했어요.",
    "gh_not_found" to "컴퓨터에 GitHub CLI(gh)가 설치되지 않았어요.",
    "gh_unauthenticated" to "컴퓨터의 GitHub 로그인이 풀렸어요. 컴퓨터에서 다시 로그인해 주세요.",
)

private const val PATHS_NOT_FOUND = "고른 파일을 찾지 못했어요. 새로 고친 목록을 보고 다시 골라 주세요."

private fun gitError(rawBody: String?) =
    runCatching { gitErrorJson.decodeFromString<ApiErrorEnvelopeDto>(rawBody.orEmpty()).error }.getOrNull()

private fun missesRepositoryRoot(rawBody: String?): Boolean {
    val error = gitError(rawBody)
    return error?.code == "git_commit_failed" &&
        "pathspec '$REPOSITORY_ROOT_MARKER' did not match any files" in error.message.orEmpty()
}

internal fun gitRefusal(status: Int, rawBody: String?): String {
    val error = gitError(rawBody)
    val headline = PATHS_NOT_FOUND.takeIf { error?.code == "git_commit_failed" && "did not match any files" in error.message.orEmpty() }
        ?: GIT_REASONS[error?.code]
        ?: serverErrorMessageKo(error?.code, error?.message)
        ?: "요청을 처리하지 못했어요 (HTTP $status)."
    val cause = error?.message?.trim().orEmpty().take(MAX_CAUSE_LENGTH)
    return if (cause.isEmpty() || cause == headline) headline else "$headline\n$cause"
}

internal fun PullRequestDto.toPullRequest() = PullRequest(
    id = id,
    number = number,
    title = title,
    state = state,
    headBranch = headBranch,
    baseBranch = baseBranch,
    headSha = headSha,
    checks = PullChecks(checks.state, checks.total, checks.passed, checks.failed, checks.pending),
    reviewDecision = reviewDecision,
    approvals = reviews.filter { it.state != "commented" }.groupBy { it.author }.values.count { it.last().state == "approved" },
    mergeable = mergeable,
    linkedIssues = linkedIssues,
    additions = additions,
    deletions = deletions,
    changedFiles = changedFiles,
    files = files.map { PullFile(it.path, it.additions, it.deletions) },
)

class GitWorkRepository @Inject constructor(
    private val profiles: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val api: GitWorkApi,
    private val sessionExpiry: SessionExpiry,
) : GitWork {
    private class Refused(message: String) : Exception(message)

    private suspend fun <T> request(host: HostProfile, write: Boolean, call: suspend (HostBinding) -> T): Result<T> {
        val endpoint = registry.snapshot()
        if (endpoint == null || endpoint.baseUrl != host.baseUrl || endpoint.hostId != host.id ||
            endpoint.pairedAtEpochMs != host.pairedAtEpochMs || profiles.activeProfile.value != host
        ) {
            return Result.failure(Refused("연결을 확인하고 다시 시도해 주세요."))
        }
        if (sessionExpiry.isExpired(host)) return Result.failure(UnauthorizedSessionException())
        if (write && !MobileScope.isMobileOwner(host.scope)) return Result.failure(Refused("보기만 권한으로 연결돼 있어 할 수 없어요."))
        return try {
            val result = call(endpoint.binding)
            if (!write && (registry.snapshot() !== endpoint || profiles.activeProfile.value != host)) {
                throw Refused("연결된 기기가 바뀌었어요. 새로 고쳐 주세요.")
            }
            Result.success(result)
        } catch (error: UnauthorizedSessionException) {
            if (registry.snapshot() === endpoint && profiles.activeProfile.value == host) sessionExpiry.expire(host)
            Result.failure(error)
        } catch (error: Refused) {
            Result.failure(error)
        } catch (error: SubfolderCommitException) {
            Result.failure(error)
        } catch (_: SerializationException) {
            Result.failure(Refused(if (write) UNCERTAIN_WRITE else "서버 응답을 읽지 못했어요. 새로 고쳐 주세요."))
        } catch (_: IOException) {
            Result.failure(Refused(if (write) "연결이 끊겨 $UNCERTAIN_WRITE" else "연결이 끊겼어요. 새로 고쳐 주세요."))
        }
    }

    private fun <T> Response<T>.value(): T {
        if (isSuccessful) return body() ?: throw SerializationException("empty response")
        val rawBody = errorBody()?.string()
        if (code() == 401) throw UnauthorizedSessionException()
        if (missesRepositoryRoot(rawBody)) throw SubfolderCommitException()
        throw Refused(gitRefusal(code(), rawBody))
    }

    override suspend fun diff(host: HostProfile, session: String) = request(host, write = false) { binding ->
        api.diff(binding, session, DiffRequestDto("uncommitted")).value().files.map {
            UnifiedPatchParser.parse(it.path, it.patch, it.additions, it.deletions)
        }
    }

    override suspend fun pull(host: HostProfile, session: String) = request(host, write = false) { binding ->
        val github = api.github(binding, session).value()
        val connection = github.connection
        SessionPull(
            pull = github.pr?.let { api.pull(binding, it.id).value().toPullRequest() },
            notice = connection.message?.takeUnless { connection.connected },
            connected = connection.connected,
        )
    }

    override suspend fun sync(host: HostProfile, project: String): Result<Unit> = request(host, write = true) { binding ->
        if (!api.sync(binding, project, GithubSyncRequestDto()).value().ok) throw Refused("GitHub에서 PR을 새로 읽지 못했어요.")
    }

    override suspend fun commit(host: HostProfile, session: String, message: String, paths: List<String>) =
        request(host, write = true) { binding ->
            val named = if (paths.isEmpty()) null else listOf(REPOSITORY_ROOT_MARKER) + paths
            val body = GitCommitRequestDto(message, named, stageAll = false)
            api.commit(binding, session, body).value().sha
        }

    override suspend fun push(host: HostProfile, session: String, branch: String, target: String) =
        request(host, write = true) { binding ->
            val refspec = if (target == branch) branch else "$branch:refs/heads/$target"
            GitPushed(api.push(binding, session, GitPushRequestDto(refspec)).value().remote, target)
        }

    override suspend fun merge(host: HostProfile, pull: PullRequest) = request(host, write = true) { binding ->
        api.merge(binding, pull.id, MergePullRequestDto(MERGE_METHOD, pull.headSha)).value().merged
    }
}
