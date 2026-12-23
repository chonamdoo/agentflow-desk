package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.AnswerTone
import com.agentflow.mobile.domain.repository.CompactionChange
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.SessionArchive
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.LastChat
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.async
import kotlinx.coroutines.sync.Mutex

@HiltViewModel
class WorkspaceViewModel @Inject constructor(
    private val repository: Workspace,
    private val prefs: DevicePrefs,
) : ViewModel() {
    private val mutation = Mutex()

    private val editors = mutableMapOf<Pair<HostProfile, String>, ProjectNoteEditor>()

    internal fun noteEditor(host: HostProfile, project: String) = editors.getOrPut(host to project) {
        ProjectNoteEditor(viewModelScope) { query -> repository.record(host, project, query) }
    }

    internal fun forgetNotesOutside(host: HostProfile?) {
        editors.keys.filter { it.first != host }.forEach { editors.remove(it)?.clear() }
    }

    internal suspend fun <T> outliveScreen(work: suspend () -> T): T = viewModelScope.async { work() }.await()

    fun pins(host: HostProfile) = prefs.pinnedSessions(host.id)

    fun pin(host: HostProfile, id: String, pinned: Boolean): Set<String> {
        val updated = if (pinned) pins(host) + id else pins(host) - id
        prefs.setPinnedSessions(host.id, updated)
        return updated
    }

    fun lastChat(host: HostProfile): LastChat? = prefs.lastChat(host.id)

    fun rememberChat(host: HostProfile, projectId: String, sessionId: String?) =
        prefs.setLastChat(host.id, LastChat(projectId, sessionId))

    suspend fun record(host: HostProfile, project: String, query: ProjectQuery) = repository.record(host, project, query)

    suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?) =
        repository.search(host, query, project, cursor)

    suspend fun archive(host: HostProfile, project: String, cursor: String?) = repository.archive(host, project, cursor)

    suspend fun vision(host: HostProfile, project: String) = repository.vision(host, project)

    suspend fun catalog(host: HostProfile) = repository.catalog(host)

    suspend fun installs(host: HostProfile) = repository.installs(host)

    suspend fun connectors(host: HostProfile) = repository.connectors(host)

    suspend fun tickets(host: HostProfile) = repository.tickets(host)

    suspend fun channelPairings(host: HostProfile) = repository.channelPairings(host)

    suspend fun flowRuns(host: HostProfile) = repository.flowRuns(host)

    suspend fun flows(host: HostProfile, bot: String) = repository.flows(host, bot)

    suspend fun imageEngines(host: HostProfile) = repository.imageEngines(host)

    suspend fun answerTone(host: HostProfile) = repository.answerTone(host)

    suspend fun changeAnswerTone(host: HostProfile, tone: AnswerTone) = exclusively { repository.changeAnswerTone(host, tone) }

    suspend fun limitRetry(host: HostProfile) = repository.limitRetry(host)

    suspend fun changeLimitRetry(host: HostProfile, enabled: Boolean) = exclusively { repository.changeLimitRetry(host, enabled) }

    suspend fun compaction(host: HostProfile) = repository.compaction(host)

    suspend fun changeCompaction(host: HostProfile, change: CompactionChange) =
        exclusively { repository.changeCompaction(host, change) }

    suspend fun apply(host: HostProfile, change: WorkspaceEdit, onArchived: (SessionArchive) -> Unit = {}): Result<String> =
        exclusively {
            if (change is WorkspaceEdit.Archive && !change.restore) {
                repository.archiveSession(host, change.session).onSuccess(onArchived).map { it.session }
            } else {
                repository.edit(host, change)
            }
        }

    private suspend fun <T> exclusively(block: suspend () -> Result<T>): Result<T> {
        if (!mutation.tryLock()) return Result.failure(IllegalStateException("이전 요청을 처리 중입니다."))
        return try {
            block()
        } finally {
            mutation.unlock()
        }
    }
}
