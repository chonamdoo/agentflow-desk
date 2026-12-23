package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.GitChange
import com.agentflow.mobile.domain.repository.GitWork
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.SessionPull
import com.agentflow.mobile.domain.repository.SubfolderCommitException
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.checkedOutBranch
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

private const val MAX_COMMIT_MESSAGE_LENGTH = 10_000
private const val SHORT_SHA_LENGTH = 7

internal enum class GitStep { COMMIT, PUSH, MERGE }

internal enum class GitPart { STATUS, DIFF, PULL }

internal data class GitOutcome(val step: GitStep, val succeeded: Boolean, val title: String, val detail: String)

internal data class GitWorkState(
    val status: Loadable<ProjectRecord.Git> = Loadable.Idle,
    val diff: Loadable<List<RunDiffFile>> = Loadable.Idle,
    val pull: Loadable<SessionPull> = Loadable.Idle,
    val loading: Set<GitPart> = emptySet(),
    val excluded: Set<String> = emptySet(),
    val message: String = "",
    val running: GitStep? = null,
    val outcome: GitOutcome? = null,
    val syncNotice: String? = null,
    val subfolder: Boolean = false,
) {
    val changes: List<GitChange>
        get() = (status as? Loadable.Loaded)?.value?.files.orEmpty()

    fun includes(change: GitChange) = change.isStaged || change.path !in excluded

    val included: List<GitChange>
        get() = changes.filter(::includes)

    val pathsToAdd: List<String>
        get() = included.filterNot { it.isStaged }.map { it.path }

    val cannotNameFiles: Boolean
        get() = subfolder && pathsToAdd.isNotEmpty()

    val canCommit: Boolean
        get() = running == null && GitPart.STATUS !in loading && included.isNotEmpty() && message.isNotBlank() && !cannotNameFiles

    val canPush: Boolean
        get() = running == null && GitPart.STATUS !in loading && (status as? Loadable.Loaded)?.value?.checkedOutBranch() != null

    val canMerge: Boolean
        get() {
            val linked = (pull as? Loadable.Loaded)?.value ?: return false
            return running == null && GitPart.PULL !in loading && linked.mergeBlock() == null
        }
}

internal class SessionGitWork(
    private val scope: CoroutineScope,
    private val git: GitWork,
    private val host: HostProfile,
    private val project: String,
    private val session: String,
    private val readStatus: suspend () -> Result<ProjectRecord>,
) {
    private val mutable = MutableStateFlow(GitWorkState())
    val state = mutable.asStateFlow()
    private val jobs = mutableMapOf<GitPart, Job>()

    fun open() {
        open(syncPulls = false)
    }

    fun refresh(syncPulls: Boolean) {
        if (mutable.value.running != null) return
        mutable.update { it.copy(outcome = null, syncNotice = null) }
        open(syncPulls)
    }

    private fun open(syncPulls: Boolean) {
        if (mutable.value.running == null) load(GitPart.entries.toSet() - mutable.value.loading, syncPulls)
    }

    fun write(text: String) {
        mutable.update { it.copy(message = text.take(MAX_COMMIT_MESSAGE_LENGTH)) }
    }

    fun toggle(change: GitChange) {
        if (change.isStaged || mutable.value.running != null) return
        mutable.update {
            it.copy(excluded = if (change.path in it.excluded) it.excluded - change.path else it.excluded + change.path)
        }
    }

    fun commit() {
        val current = mutable.value
        val status = (current.status as? Loadable.Loaded)?.value
        if (!current.canCommit || status == null) return
        val included = current.included
        perform(GitStep.COMMIT, setOf(GitPart.STATUS, GitPart.DIFF), "커밋하지 못했어요") {
            val stale = whyListIsStale(status)
            val sent = if (stale != null) {
                Result.failure(IllegalStateException(stale))
            } else {
                git.commit(host, session, current.message.trim(), current.pathsToAdd)
            }
            if (sent.exceptionOrNull() is SubfolderCommitException) mutable.update { it.copy(subfolder = true) }
            sent.map { sha ->
                mutable.update { it.copy(message = "") }
                "커밋했어요" to listOf(sha.take(SHORT_SHA_LENGTH), "파일 ${included.size}개").filter { it.isNotBlank() }.joinToString(" · ")
            }
        }
    }

    private suspend fun whyListIsStale(shown: ProjectRecord.Git): String? {
        val latest = readStatus().getOrNull() as? ProjectRecord.Git
        return when {
            latest == null -> "바뀐 파일을 다시 읽지 못해 보내지 않았어요. 연결을 확인하고 다시 눌러 주세요."
            latest.files != shown.files -> "그사이 바뀐 파일이 달라져 보내지 않았어요. 새로 읽은 목록을 보고 다시 눌러 주세요."
            else -> null
        }
    }

    fun push(target: String) {
        val current = mutable.value
        val branch = (current.status as? Loadable.Loaded)?.value?.checkedOutBranch()
        if (!current.canPush || branch == null || target.isBlank()) return
        perform(GitStep.PUSH, setOf(GitPart.STATUS, GitPart.PULL), "푸시하지 못했어요") {
            git.push(host, session, branch, target).map { pushed ->
                "올렸어요" to "${pushed.remote.ifBlank { "원격" }}/${pushed.branch}에 올렸어요."
            }
        }
    }

    fun merge() {
        val current = mutable.value
        val pull = (current.pull as? Loadable.Loaded)?.value?.pull
        if (!current.canMerge || pull == null) return
        perform(GitStep.MERGE, setOf(GitPart.STATUS, GitPart.PULL), "병합하지 못했어요") {
            git.pull(host, session).mapCatching { latest ->
                val fresh = latest.pull
                check(
                    fresh != null && fresh.id == pull.id && fresh.headSha == pull.headSha &&
                        fresh.baseBranch == pull.baseBranch && fresh.state == pull.state,
                ) { "그사이 PR이 바뀌어 병합하지 않았어요. 새로 읽은 내용을 보고 다시 눌러 주세요." }
                latest.mergeBlock()?.let { error(it) }
                check(git.merge(host, fresh).getOrThrow()) { "GitHub이 PR #${pull.number}의 병합을 끝내지 않았어요." }
                "병합했어요" to "PR #${pull.number}의 변경을 ${pull.baseBranch}에 병합했어요."
            }
        }
    }

    private fun perform(
        step: GitStep,
        reload: Set<GitPart>,
        failureTitle: String,
        action: suspend () -> Result<Pair<String, String>>,
    ) {
        mutable.update { it.copy(running = step, outcome = null) }
        scope.launch {
            val outcome = action().fold(
                onSuccess = { (title, detail) -> GitOutcome(step, true, title, detail) },
                onFailure = { GitOutcome(step, false, failureTitle, it.message.orEmpty()) },
            )
            mutable.update { it.copy(running = null, outcome = outcome, loading = it.loading + reload) }
            load(reload)
        }
    }

    private fun load(parts: Set<GitPart>, syncPulls: Boolean = false) {
        mutable.update { it.copy(loading = it.loading + parts) }
        parts.forEach { part ->
            jobs.remove(part)?.cancel()
            jobs[part] = scope.launch { read(part, syncPulls) }
        }
    }

    private suspend fun read(part: GitPart, syncPulls: Boolean) {
        when (part) {
            GitPart.STATUS -> {
                val status = readStatus()
                    .mapCatching { it as ProjectRecord.Git }
                    .loadable("Git 상태를 읽지 못했어요.")
                mutable.update { it.copy(status = status, loading = it.loading - part) }
            }
            GitPart.DIFF -> {
                val diff = git.diff(host, session).loadable("바뀐 내용을 읽지 못했어요.")
                mutable.update { it.copy(diff = diff, loading = it.loading - part) }
            }
            GitPart.PULL -> {
                if (syncPulls) {
                    val refused = git.sync(host, project).exceptionOrNull()
                    mutable.update { it.copy(syncNotice = refused?.let { why -> why.message ?: "GitHub에서 PR을 새로 읽지 못했어요." }) }
                }
                val pull = git.pull(host, session).loadable("PR을 읽지 못했어요.")
                mutable.update { it.copy(pull = pull, loading = it.loading - part) }
            }
        }
    }

    private fun <T> Result<T>.loadable(fallback: String): Loadable<T> = fold(
        onSuccess = { Loadable.Loaded(it) },
        onFailure = { Loadable.Failed(it.message?.takeIf(String::isNotBlank) ?: fallback) },
    )
}

@HiltViewModel
class GitWorkViewModel @Inject constructor(
    private val workspace: Workspace,
    private val git: GitWork,
) : ViewModel() {
    private data class Target(val host: HostProfile, val project: String, val session: String)

    private val works = mutableMapOf<Target, SessionGitWork>()

    internal fun of(host: HostProfile, project: String, session: String): SessionGitWork {
        works.keys.removeAll { it.host != host }
        return works.getOrPut(Target(host, project, session)) {
            SessionGitWork(viewModelScope, git, host, project, session) {
                workspace.record(host, project, ProjectQuery.Session(session, git = true))
            }
        }
    }
}
