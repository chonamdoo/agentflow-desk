package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.prefs.DevicePrefs
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.sync.Mutex

@HiltViewModel
class WorkspaceViewModel @Inject constructor(
    private val repository: Workspace,
    private val prefs: DevicePrefs,
) : ViewModel() {
    private val mutation = Mutex()

    fun pins(host: HostProfile) = prefs.pinnedSessions(host.id)

    fun pin(host: HostProfile, id: String, pinned: Boolean): Set<String> {
        val updated = if (pinned) pins(host) + id else pins(host) - id
        prefs.setPinnedSessions(host.id, updated)
        return updated
    }

    suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?) =
        repository.search(host, query, project, cursor)

    suspend fun archive(host: HostProfile, project: String, cursor: String?) = repository.archive(host, project, cursor)

    suspend fun vision(host: HostProfile, project: String) = repository.vision(host, project)

    suspend fun catalog(host: HostProfile) = repository.catalog(host)

    suspend fun installs(host: HostProfile) = repository.installs(host)

    suspend fun connectors(host: HostProfile) = repository.connectors(host)

    suspend fun tickets(host: HostProfile) = repository.tickets(host)

    suspend fun flowRuns(host: HostProfile) = repository.flowRuns(host)

    suspend fun flows(host: HostProfile, bot: String) = repository.flows(host, bot)

    suspend fun gitStatus(host: HostProfile, session: String) = repository.gitStatus(host, session)

    suspend fun terminalHistory(host: HostProfile, project: String, session: String) = repository.terminalHistory(host, project, session)

    suspend fun imageEngines(host: HostProfile) = repository.imageEngines(host)

    suspend fun apply(host: HostProfile, change: WorkspaceEdit): Result<String> {
        if (!mutation.tryLock()) return Result.failure(IllegalStateException("이전 요청을 처리 중입니다."))
        return try {
            repository.edit(host, change)
        } finally {
            mutation.unlock()
        }
    }
}
