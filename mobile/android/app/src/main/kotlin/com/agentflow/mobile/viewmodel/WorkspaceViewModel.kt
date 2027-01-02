package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderDiscoveryFormatter
import com.agentflow.mobile.core.model.ProviderDiscoveryInfo
import com.agentflow.mobile.core.model.SessionCheckpoint
import com.agentflow.mobile.core.model.SessionDerivedContext
import com.agentflow.mobile.core.model.SessionPromoteOutcome
import com.agentflow.mobile.core.model.SessionPromoteRequest
import com.agentflow.mobile.core.model.SessionRestoreOutcome
import com.agentflow.mobile.core.model.SessionRestoreRequest
import com.agentflow.mobile.core.model.StarterIssueRevalidationResult
import com.agentflow.mobile.core.model.StarterIssueRevalidationStatus
import com.agentflow.mobile.core.model.StarterIssuesListResult
import com.agentflow.mobile.core.model.StarterIssuesStatus
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.DeliveryAction
import com.agentflow.mobile.domain.repository.QueuedSummary
import com.agentflow.mobile.domain.repository.SessionArchive
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.starter.StarterIssuesRepository
import com.agentflow.mobile.prefs.DevicePrefs
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex

private object UnavailableStarterIssuesRepository : StarterIssuesRepository {
    override suspend fun listStarterIssues(projectId: String, limit: Int): StarterIssuesListResult =
        StarterIssuesListResult(
            status = StarterIssuesStatus.UNSUPPORTED,
            items = emptyList(),
            errorCode = "starter_issues_unavailable",
        )

    override suspend fun revalidateStarterIssue(
        projectId: String,
        number: Long,
        expectedRepo: String?,
        forSend: Boolean,
    ): StarterIssueRevalidationResult =
        StarterIssueRevalidationResult(
            valid = false,
            status = StarterIssueRevalidationStatus.UNSUPPORTED,
            number = number,
            errorCode = "starter_issues_unavailable",
        )
}

@HiltViewModel
class WorkspaceViewModel @Inject constructor(
    private val repository: Workspace,
    private val prefs: DevicePrefs,
    private val starterIssuesRepository: StarterIssuesRepository,
) : ViewModel() {
    constructor(
        repository: Workspace,
        prefs: DevicePrefs,
    ) : this(repository, prefs, UnavailableStarterIssuesRepository)

    private val mutation = Mutex()
    internal val pinCoordinator = SessionPinCoordinator()
    private val messageChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = messageChannel.receiveAsFlow()
    private val mutableProviderDiscovery = MutableStateFlow<Map<String, ProviderDiscoveryInfo>>(emptyMap())
    val providerDiscovery: StateFlow<Map<String, ProviderDiscoveryInfo>> = mutableProviderDiscovery.asStateFlow()
    private var providerDiscoveryGeneration: Long = 0L

    internal val mutationScope: CoroutineScope
        get() = viewModelScope

    fun reportBudgetSaveError(message: String) {
        messageChannel.trySend(message)
    }

    private val editors = mutableMapOf<Pair<HostProfile, String>, ProjectNoteEditor>()

    internal fun noteEditor(host: HostProfile, project: String) = editors.getOrPut(host to project) {
        ProjectNoteEditor(viewModelScope) { query -> repository.record(host, project, query) }
    }

    internal fun forgetNotesOutside(host: HostProfile?) {
        editors.keys.filter { it.first != host }.forEach { editors.remove(it)?.clear() }
    }

    internal fun clearProviderDiscovery() {
        providerDiscoveryGeneration += 1L
        mutableProviderDiscovery.value = emptyMap()
    }

    fun pins(host: HostProfile) = prefs.pinnedSessions(host.id)

    fun pin(host: HostProfile, id: String, pinned: Boolean): Set<String> {
        val updated = if (pinned) pins(host) + id else pins(host) - id
        prefs.setPinnedSessions(host.id, updated)
        return updated
    }

    fun prunePins(host: HostProfile, validSessionIds: Set<String>) {
        prefs.prunePinnedSessions(host.id, validSessionIds)
    }

    suspend fun record(host: HostProfile, project: String, query: ProjectQuery) = repository.record(host, project, query)

    suspend fun search(
        host: HostProfile,
        query: String,
        project: String?,
        cursor: String?,
        speaker: String? = null,
        includeArchived: Boolean? = null,
    ) = repository.search(host, query, project, cursor, speaker, includeArchived)

    suspend fun setSessionPinned(
        host: HostProfile,
        sessionId: String,
        pinned: Boolean,
    ): Result<String?> = repository.setSessionPinned(host, sessionId, pinned)

    suspend fun archive(host: HostProfile, project: String, cursor: String?) = repository.archive(host, project, cursor)

    suspend fun vision(host: HostProfile, project: String) = repository.vision(host, project)

    suspend fun catalog(host: HostProfile) = repository.catalog(host)

    suspend fun installs(host: HostProfile) = repository.installs(host)

    suspend fun connectors(host: HostProfile) = repository.connectors(host)

    suspend fun connectionsCapabilities(host: HostProfile) = repository.connectionsCapabilities(host)

    suspend fun tickets(host: HostProfile) = repository.tickets(host)

    suspend fun channelPairings(host: HostProfile) = repository.channelPairings(host)

    suspend fun flowRuns(host: HostProfile) = repository.flowRuns(host)
    suspend fun flowRunSteps(host: HostProfile, runId: String) = repository.flowRunSteps(host, runId)
    suspend fun providerModelsDiscovery(host: HostProfile): Result<Map<String, ProviderDiscoveryInfo>> {
        val expectedGen = providerDiscoveryGeneration
        return repository.providerModelsDiscovery(host).onSuccess { map ->
            if (expectedGen == providerDiscoveryGeneration) {
                mutableProviderDiscovery.value = map
            }
        }
    }
    suspend fun codingFlows(host: HostProfile, project: String) = repository.codingFlows(host, project)
    suspend fun saveCodingFlow(host: HostProfile, project: String, id: String, yaml: String, expectedSha256: String?) =
        repository.saveCodingFlow(host, project, id, yaml, expectedSha256)
    suspend fun startCodingFlow(host: HostProfile, project: String, title: String, task: String, selector: String, requestId: String) =
        repository.startCodingFlow(host, project, title, task, selector, requestId)
    suspend fun pullRequests(host: HostProfile, project: String) = repository.pullRequests(host, project)
    suspend fun pullRequest(host: HostProfile, project: String, id: String) = repository.pullRequest(host, project, id)
    suspend fun deliver(host: HostProfile, action: DeliveryAction) = repository.deliver(host, action)

    suspend fun flows(host: HostProfile, bot: String) = repository.flows(host, bot)

    suspend fun imageEngines(host: HostProfile) = repository.imageEngines(host)

    suspend fun starterIssues(projectId: String): StarterIssuesListResult =
        starterIssuesRepository.listStarterIssues(projectId = projectId)

    suspend fun revalidateStarterIssue(
        projectId: String,
        number: Long,
        repo: String,
    ): StarterIssueRevalidationResult =
        starterIssuesRepository.revalidateStarterIssue(
            projectId = projectId,
            number = number,
            expectedRepo = repo,
            forSend = true,
        )

    suspend fun refreshProviderModels(
        host: HostProfile,
        providerIds: List<String>,
        providerNames: Map<String, String>,
    ): List<Pair<String, String?>> {
        val expectedGen = providerDiscoveryGeneration
        return coroutineScope {
            providerIds.map { it.trim().lowercase() }.filter { it.isNotEmpty() }.distinct().map { id ->
                async {
                    val result = repository.refreshProviderModelsDetail(host, id)
                    val info = result.getOrNull()
                    if (info != null) {
                        if (expectedGen == providerDiscoveryGeneration) {
                            mutableProviderDiscovery.update { it + (id to info) }
                        }
                        if (info.status == "failed") {
                            val notice = ProviderDiscoveryFormatter.resolveNotice(info)
                            (providerNames[id] ?: id) to (notice.lineKo.takeIf { it.isNotBlank() } ?: info.error)
                        } else {
                            null
                        }
                    } else {
                        result.exceptionOrNull()?.let { (providerNames[id] ?: id) to it.message?.trim()?.ifEmpty { null } }
                    }
                }
            }.awaitAll().filterNotNull()
        }
    }

    suspend fun generalSettings(host: HostProfile) = repository.generalSettings(host)

    suspend fun queuedSummary(host: HostProfile, session: String): Result<QueuedSummary> =
        repository.queuedSummary(host, session)

    suspend fun sessionDerivedContext(host: HostProfile): Result<SessionDerivedContext> =
        repository.sessionDerivedContext(host)

    suspend fun sessionCheckpoints(host: HostProfile, sessionId: String): Result<List<SessionCheckpoint>> =
        repository.sessionCheckpoints(host, sessionId)

    suspend fun restoreSessionFiles(
        host: HostProfile,
        sessionId: String,
        request: SessionRestoreRequest,
    ): Result<SessionRestoreOutcome> = repository.restoreSessionFiles(host, sessionId, request)

    suspend fun promoteSession(
        host: HostProfile,
        sessionId: String,
        request: SessionPromoteRequest,
    ): Result<SessionPromoteOutcome> = repository.promoteSession(host, sessionId, request)

    suspend fun apply(host: HostProfile, change: WorkspaceEdit, onArchived: (SessionArchive) -> Unit = {}): Result<String> {
        if (!mutation.tryLock()) return Result.failure(IllegalStateException("이전 요청을 처리 중입니다."))
        return try {
            if (change is WorkspaceEdit.Archive && !change.restore) {
                repository.archiveSession(host, change.session).onSuccess(onArchived).map { it.session }
            } else {
                repository.edit(host, change)
            }
        } finally {
            mutation.unlock()
        }
    }
}
