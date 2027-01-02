package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PmWorkTasksException
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.WORK_TASK_REQUEST_PREFIX
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskCompletion
import com.agentflow.mobile.core.model.WorkTaskDetailSnapshot
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.WorkTaskListSnapshot
import com.agentflow.mobile.core.model.WorkTaskResultBucket
import com.agentflow.mobile.core.model.WorkTaskResultVerification
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.core.model.resolveWorkTaskDetailResultVerification
import com.agentflow.mobile.core.model.resolveWorkTaskResultBucket
import com.agentflow.mobile.core.model.workTaskScopeKey
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.PmWorkTasksRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import dagger.hilt.android.lifecycle.HiltViewModel
import java.io.IOException
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableMap
import kotlinx.collections.immutable.toImmutableSet
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

enum class WorkTaskListFilter(val labelKo: String) {
    ALL("전체"),
    NEEDS_REVIEW("확인 필요"),
    RUNNING("진행 중"),
    SUCCEEDED("성공"),
    FAILED("실패"),
    DEFERRED("보류"),
    MISSING("누락"),
}

@Immutable
data class PmWorkTasksUiState(
    val hostId: String? = null,
    val hostKey: String? = null,
    val projectId: String? = null,
    val parentSessionId: String? = null,
    val available: Boolean = false,
    val isLoading: Boolean = false,
    val isLoadingDetail: Boolean = false,
    val snapshot: WorkTaskListSnapshot? = null,
    val activeTaskId: String? = null,
    val activeDetail: WorkTaskDetailSnapshot? = null,
    val viewingAttemptSessionId: String? = null,
    val filter: WorkTaskListFilter = WorkTaskListFilter.ALL,
    val newPmAnswerCount: Int = 0,
    val inFlightTaskIds: ImmutableSet<String> = persistentSetOf(),
    val inFlightRequestIds: ImmutableSet<String> = persistentSetOf(),
    val selectedChoiceByRequestId: ImmutableMap<String, String> = persistentMapOf(),
    val scrollPositionsBySessionId: ImmutableMap<String, Pair<Int, Int>> = persistentMapOf(),
    val loadError: String? = null,
    val loadErrorCode: String? = null,
    val loadErrorHttpStatus: Int? = null,
    val detailError: String? = null,
    val actionError: String? = null,
    val actionNotice: String? = null,
    val isContinuingPmTeam: Boolean = false,
    val pmTeamContinueError: String? = null,
    val resultVerificationByTaskKey: ImmutableMap<String, WorkTaskResultVerification> = persistentMapOf(),
    val detailRefreshPendingAfterReconnect: Boolean = false,
) {
    val tasks: ImmutableList<WorkTaskItem>
        get() = snapshot?.tasks ?: persistentListOf()

    val hasVisibleContent: Boolean
        get() = snapshot != null && (tasks.isNotEmpty() || snapshot.pm.hasTeamInfo)

    fun taskResultVerification(task: WorkTaskItem): WorkTaskResultVerification {
        if (task.status != WorkTaskStatus.DONE ||
            task.completion == WorkTaskCompletion.CHECKS ||
            task.completion == WorkTaskCompletion.UNKNOWN
        ) {
            return WorkTaskResultVerification.PRESENT
        }
        val key = workTaskScopeKey(task)
        resultVerificationByTaskKey[key]?.let { return it }
        if (detailRefreshPendingAfterReconnect || detailError != null) {
            return WorkTaskResultVerification.PENDING
        }
        val detail = activeDetail
        if (detail != null && workTaskScopeKey(detail.task) == key) {
            return resolveWorkTaskDetailResultVerification(task, detail)
        }
        return WorkTaskResultVerification.PENDING
    }

    fun isTaskResultMissing(task: WorkTaskItem): Boolean =
        taskResultVerification(task) == WorkTaskResultVerification.MISSING

    val filteredTasks: List<WorkTaskItem>
        get() = filterWorkTasks(tasks, filter, ::taskResultVerification)

    val activeTask: WorkTaskItem?
        get() = activeTaskId?.let { id -> tasks.firstOrNull { it.id == id } } ?: activeDetail?.task

    val isViewingPastAttempt: Boolean
        get() = !viewingAttemptSessionId.isNullOrBlank()
}

fun filterWorkTasks(
    tasks: List<WorkTaskItem>,
    filter: WorkTaskListFilter,
    resultVerification: (WorkTaskItem) -> WorkTaskResultVerification = { WorkTaskResultVerification.PRESENT },
): List<WorkTaskItem> = when (filter) {
    WorkTaskListFilter.ALL -> tasks
    WorkTaskListFilter.NEEDS_REVIEW -> tasks.filter { it.displayStatusTone == StatusTone.NEEDS }
    WorkTaskListFilter.RUNNING -> tasks.filter { it.displayStatusTone == StatusTone.RUNNING }
    WorkTaskListFilter.SUCCEEDED -> tasks.filter {
        resolveWorkTaskResultBucket(it, resultVerification(it)) == WorkTaskResultBucket.SUCCEEDED
    }
    WorkTaskListFilter.FAILED -> tasks.filter {
        resolveWorkTaskResultBucket(it, resultVerification(it)) == WorkTaskResultBucket.FAILED
    }
    WorkTaskListFilter.DEFERRED -> tasks.filter {
        resolveWorkTaskResultBucket(it, resultVerification(it)) == WorkTaskResultBucket.DEFERRED
    }
    WorkTaskListFilter.MISSING -> tasks.filter {
        resolveWorkTaskResultBucket(it, resultVerification(it)) == WorkTaskResultBucket.MISSING
    }
}

fun computeNewPmAnswerCount(answerCount: Int, lastSeen: Int?): Int {
    if (lastSeen == null || answerCount <= lastSeen) return 0
    return answerCount - lastSeen
}

fun canMutateWorkTask(
    writable: Boolean,
    offline: Boolean,
    authExpired: Boolean,
    estopActive: Boolean,
    hostMode: HostMode,
    isPastAttempt: Boolean,
    inFlight: Boolean,
    taskFlag: Boolean,
    isSessionArchived: Boolean = false,
): Boolean = writable &&
    !offline &&
    !authExpired &&
    !estopActive &&
    !isSessionArchived &&
    hostMode == HostMode.NORMAL &&
    !isPastAttempt &&
    !inFlight &&
    taskFlag

fun resolveWorkTaskActionDisabledReason(
    writable: Boolean,
    offline: Boolean,
    authExpired: Boolean,
    estopActive: Boolean,
    hostMode: HostMode,
    isPastAttempt: Boolean,
    isTaskArchived: Boolean,
): String? = when {
    authExpired -> "기기 인증이 만료됐습니다. 다시 연결해 주세요."
    isPastAttempt -> "지난 시도는 읽기 전용입니다."
    estopActive -> "전체 정지 중에는 처리할 수 없습니다."
    hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING -> "호스트 점검 중에는 처리할 수 없습니다."
    hostMode == HostMode.UNKNOWN -> "호스트 상태를 확인할 수 없어 처리할 수 없습니다."
    offline -> "오프라인 상태에서는 처리할 수 없습니다."
    isTaskArchived -> "보관된 대화라 처리할 수 없습니다."
    !writable -> "보기만 권한에서는 처리할 수 없습니다."
    else -> null
}

enum class WorkTaskSessionLock {
    NONE,
    PAST_ATTEMPT,
    UNVERIFIED,
}

fun resolveWorkTaskSessionLock(
    session: com.agentflow.mobile.core.model.ProjectSessionSummary?,
    sessionSynced: Boolean,
    state: PmWorkTasksUiState,
    currentSessionId: String,
): WorkTaskSessionLock {
    if (state.viewingAttemptSessionId == currentSessionId) {
        return WorkTaskSessionLock.PAST_ATTEMPT
    }
    if (!sessionSynced || session == null || !session.isWorkTask) {
        return WorkTaskSessionLock.NONE
    }
    val parentId = session.parentSessionId?.trim()?.takeIf { it.isNotEmpty() }
        ?: return WorkTaskSessionLock.UNVERIFIED
    if (!state.available || state.parentSessionId != parentId) {
        return WorkTaskSessionLock.UNVERIFIED
    }
    val snap = state.snapshot ?: return WorkTaskSessionLock.UNVERIFIED
    if (state.activeDetail?.attempts?.any { it.sessionId == currentSessionId } == true) {
        return WorkTaskSessionLock.PAST_ATTEMPT
    }
    return if (snap.tasks.any { it.sessionId == currentSessionId }) {
        WorkTaskSessionLock.NONE
    } else {
        WorkTaskSessionLock.PAST_ATTEMPT
    }
}

fun canAnswerWorkTaskRequest(
    requestId: String,
    requestSessionId: String?,
    currentSessionId: String,
    writable: Boolean,
    offline: Boolean,
    authExpired: Boolean,
    estopActive: Boolean,
    hostMode: HostMode,
    isPastAttempt: Boolean,
    isTaskArchived: Boolean,
    inFlight: Boolean,
): Boolean = resolveWorkTaskActionDisabledReason(
    writable = writable,
    offline = offline,
    authExpired = authExpired,
    estopActive = estopActive,
    hostMode = hostMode,
    isPastAttempt = isPastAttempt,
    isTaskArchived = isTaskArchived,
) == null &&
    !inFlight &&
    requestId.startsWith(WORK_TASK_REQUEST_PREFIX) &&
    currentSessionId.isNotBlank() &&
    (requestSessionId == null || requestSessionId == currentSessionId)

@HiltViewModel
class PmWorkTasksViewModel @Inject constructor(
    private val repository: PmWorkTasksRepository,
    private val sessionExpiry: SessionExpiry,
) : ViewModel() {
    internal constructor(repository: PmWorkTasksRepository) : this(repository, SessionExpiry())

    private val _state = MutableStateFlow(PmWorkTasksUiState())
    val state: StateFlow<PmWorkTasksUiState> = _state.asStateFlow()

    private var boundHost: HostProfile? = null
    private var boundProjectId: String? = null
    private var boundParentSessionId: String? = null
    private var boundAvailable: Boolean = false
    private var requestedAvailable: Boolean = false
    private var currentlyOnPmSession: Boolean = true
    private var contextGeneration: Long = 0L
    private var listGeneration: Long = 0L
    private var detailGeneration: Long = 0L
    private var refreshJob: Job? = null
    private var detailJob: Job? = null
    private var resultVerifyJob: Job? = null
    private val lastSeenPmAnswerByKey = mutableMapOf<String, Int>()

    init {
        viewModelScope.launch {
            sessionExpiry.epochs.collect {
                val host = boundHost ?: return@collect
                if (sessionExpiry.isExpired(host)) {
                    clearForAuthExpiry(UnauthorizedSessionException().message)
                }
            }
        }
    }

    private fun hostKeyOf(host: HostProfile): String =
        "${host.id}|${host.baseUrl}|${host.pairedAtEpochMs}"

    private fun seenKeyOf(host: HostProfile, parentSessionId: String): String =
        "${hostKeyOf(host)}|$parentSessionId"

    fun bind(
        host: HostProfile?,
        parentSessionId: String?,
        projectId: String?,
        available: Boolean,
        onPmSession: Boolean,
    ) {
        val cleanParent = parentSessionId?.trim()?.takeIf { it.isNotEmpty() }
        val cleanProject = projectId?.trim()?.takeIf { it.isNotEmpty() }
        currentlyOnPmSession = onPmSession

        if (boundHost == host &&
            boundParentSessionId == cleanParent &&
            boundProjectId == cleanProject &&
            requestedAvailable == available
        ) {
            if (host != null && sessionExpiry.isExpired(host)) {
                clearForAuthExpiry(UnauthorizedSessionException().message)
                return
            }
            if (onPmSession) {
                markPmSeen()
            }
            return
        }

        val hostChanged = boundHost != host
        contextGeneration += 1L
        listGeneration += 1L
        detailGeneration += 1L
        refreshJob?.cancel()
        detailJob?.cancel()
        resultVerifyJob?.cancel()
        if (hostChanged) {
            lastSeenPmAnswerByKey.clear()
        }
        boundHost = host
        boundParentSessionId = cleanParent
        boundProjectId = cleanProject
        boundAvailable = available
        requestedAvailable = available

        if (host == null || cleanParent == null || cleanProject == null) {
            _state.value = PmWorkTasksUiState(available = available)
            return
        }
        if (sessionExpiry.isExpired(host)) {
            _state.value = PmWorkTasksUiState(
                hostId = host.id,
                hostKey = hostKeyOf(host),
                projectId = cleanProject,
                parentSessionId = cleanParent,
                available = false,
                loadError = UnauthorizedSessionException().message,
                loadErrorHttpStatus = 401,
            )
            return
        }
        _state.value = PmWorkTasksUiState(
            hostId = host.id,
            hostKey = hostKeyOf(host),
            projectId = cleanProject,
            parentSessionId = cleanParent,
            available = available,
        )
        if (available) {
            refresh()
        }
    }

    fun clear() {
        contextGeneration += 1L
        listGeneration += 1L
        detailGeneration += 1L
        refreshJob?.cancel()
        detailJob?.cancel()
        resultVerifyJob?.cancel()
        boundHost = null
        boundProjectId = null
        boundParentSessionId = null
        boundAvailable = false
        requestedAvailable = false
        currentlyOnPmSession = true
        _state.value = PmWorkTasksUiState()
    }

    fun resetConnection() {
        lastSeenPmAnswerByKey.clear()
        clear()
    }

    fun selectFilter(filter: WorkTaskListFilter) {
        _state.update { it.copy(filter = filter) }
    }

    fun dismissActionMessages() {
        _state.update { it.copy(actionError = null, actionNotice = null, pmTeamContinueError = null) }
    }

    fun selectChoice(requestId: String, optionId: String) {
        val cleanReq = requestId.trim()
        val cleanOpt = optionId.trim()
        if (!cleanReq.startsWith(WORK_TASK_REQUEST_PREFIX) || cleanOpt.isEmpty()) return
        _state.update { current ->
            current.copy(
                selectedChoiceByRequestId = (current.selectedChoiceByRequestId + (cleanReq to cleanOpt)).toImmutableMap(),
                actionError = null,
            )
        }
    }

    fun saveScrollPosition(sessionId: String, index: Int, offset: Int) {
        val cleanId = sessionId.trim()
        if (cleanId.isEmpty() || boundHost == null) return
        val next = index.coerceAtLeast(0) to offset.coerceAtLeast(0)
        _state.update { current ->
            if (current.scrollPositionsBySessionId[cleanId] == next) {
                current
            } else {
                current.copy(
                    scrollPositionsBySessionId = (current.scrollPositionsBySessionId + (cleanId to next)).toImmutableMap(),
                )
            }
        }
    }

    fun scrollPositionFor(sessionId: String): Pair<Int, Int>? =
        _state.value.scrollPositionsBySessionId[sessionId.trim()]

    fun seedSnapshot(snapshot: WorkTaskListSnapshot) {
        val host = boundHost ?: return
        val parent = boundParentSessionId ?: return
        val project = boundProjectId ?: return
        if (!boundAvailable || sessionExpiry.isExpired(host)) return
        if (snapshot.sessionId != parent || (snapshot.projectId.isNotBlank() && snapshot.projectId != project)) {
            return
        }
        applySnapshot(host, parent, snapshot)
    }

    fun markPmSeen() {
        val host = boundHost ?: return
        val parent = boundParentSessionId ?: return
        val count = _state.value.snapshot?.pm?.answerCount ?: return
        lastSeenPmAnswerByKey[seenKeyOf(host, parent)] = count
        if (_state.value.newPmAnswerCount != 0) {
            _state.update { it.copy(newPmAnswerCount = 0) }
        }
    }

    fun syncActiveSession(sessionId: String) {
        val cleanId = sessionId.trim()
        val parent = boundParentSessionId ?: return
        if (cleanId == parent) {
            currentlyOnPmSession = true
            markPmSeen()
            if (_state.value.activeTaskId != null || _state.value.viewingAttemptSessionId != null) {
                _state.update {
                    it.copy(
                        activeTaskId = null,
                        activeDetail = null,
                        viewingAttemptSessionId = null,
                        detailError = null,
                        actionError = null,
                        actionNotice = null,
                    )
                }
            }
            return
        }
        currentlyOnPmSession = false
        val currentState = _state.value
        val matchedTask = currentState.tasks.firstOrNull { it.sessionId == cleanId }
        if (matchedTask != null) {
            if (currentState.activeTaskId != matchedTask.id || currentState.viewingAttemptSessionId != null) {
                _state.update {
                    it.copy(
                        activeTaskId = matchedTask.id,
                        viewingAttemptSessionId = null,
                        detailError = null,
                        actionError = null,
                        actionNotice = null,
                    )
                }
                loadDetail(matchedTask.id)
            }
            return
        }
        val activeAttempts = currentState.activeDetail?.attempts.orEmpty()
        if (activeAttempts.any { it.sessionId == cleanId }) {
            if (currentState.viewingAttemptSessionId != cleanId) {
                _state.update { it.copy(viewingAttemptSessionId = cleanId) }
            }
        }
    }

    fun openTask(taskId: String) {
        val cleanTaskId = taskId.trim()
        if (cleanTaskId.isEmpty()) return
        _state.update {
            it.copy(
                activeTaskId = cleanTaskId,
                viewingAttemptSessionId = null,
                detailError = if (it.activeTaskId == cleanTaskId) it.detailError else null,
                actionError = null,
                actionNotice = null,
            )
        }
        loadDetail(cleanTaskId)
    }

    fun openPastAttempt(taskId: String, attemptSessionId: String) {
        val cleanTaskId = taskId.trim()
        val cleanAttemptSession = attemptSessionId.trim()
        if (cleanTaskId.isEmpty() || cleanAttemptSession.isEmpty()) return
        _state.update {
            it.copy(
                activeTaskId = cleanTaskId,
                viewingAttemptSessionId = cleanAttemptSession,
                detailError = null,
                actionError = null,
                actionNotice = null,
            )
        }
    }

    fun clearActiveTask() {
        detailGeneration += 1L
        detailJob?.cancel()
        _state.update {
            it.copy(
                activeTaskId = null,
                activeDetail = null,
                viewingAttemptSessionId = null,
                isLoadingDetail = false,
                detailError = null,
                actionError = null,
                actionNotice = null,
            )
        }
    }

    fun markConnectionStale() {
        if (boundParentSessionId == null) return
        _state.update { current ->
            if (current.detailRefreshPendingAfterReconnect) {
                current
            } else {
                current.copy(detailRefreshPendingAfterReconnect = true)
            }
        }
    }

    fun forceRefreshAfterReconnect() {
        if (boundHost == null || boundParentSessionId == null || boundProjectId == null) return
        if (!boundAvailable && !requestedAvailable) return
        _state.update { current ->
            current.copy(
                resultVerificationByTaskKey = persistentMapOf(),
                detailRefreshPendingAfterReconnect = true,
            )
        }
        refresh(forceReloadDetail = true)
    }

    fun handleRealtimeUpdate(event: DeskRealtimeEvent.WorkTasksUpdated) {
        val parent = boundParentSessionId ?: return
        val project = boundProjectId ?: return
        if (!boundAvailable && !requestedAvailable) return
        val matchesParent = when {
            !event.sessionId.isNullOrBlank() -> event.sessionId == parent
            !event.projectId.isNullOrBlank() -> event.projectId == project
            else -> false
        }
        if (!matchesParent) return
        val currentState = _state.value
        val currentRevision = currentState.snapshot?.revision
        val forceAfterReconnect = currentState.detailRefreshPendingAfterReconnect
        if (!forceAfterReconnect && !event.revision.isNullOrBlank() && event.revision == currentRevision) {
            return
        }
        refresh(forceReloadDetail = forceAfterReconnect)
    }

    fun refresh() {
        refresh(forceReloadDetail = false)
    }

    fun refresh(forceReloadDetail: Boolean) {
        val host = boundHost ?: return
        val parent = boundParentSessionId ?: return
        val project = boundProjectId ?: return
        if (!boundAvailable && !requestedAvailable) return
        if (sessionExpiry.isExpired(host)) {
            clearForAuthExpiry(UnauthorizedSessionException().message)
            return
        }
        boundAvailable = true
        val ctxGen = contextGeneration
        val reqListGen = ++listGeneration
        refreshJob?.cancel()
        _state.update { it.copy(available = true, isLoading = true) }
        refreshJob = viewModelScope.launch {
            val result = repository.listWorkTasks(parent)
            if (!isCurrentListRequest(host, parent, project, ctxGen, reqListGen)) return@launch
            result.onSuccess { snapshot ->
                if (snapshot.projectId.isNotBlank() && snapshot.projectId != project) {
                    _state.update {
                        it.copy(
                            isLoading = false,
                            loadError = "다른 프로젝트의 작업 목록 응답이라 반영하지 않았습니다.",
                            loadErrorCode = "project_mismatch",
                        )
                    }
                    return@onSuccess
                }
                applySnapshot(host, parent, snapshot, clearVerifiedResults = forceReloadDetail)
                val activeId = _state.value.activeTaskId
                if (activeId != null && snapshot.tasks.any { it.id == activeId }) {
                    loadDetail(activeId)
                } else {
                    _state.update { it.copy(detailRefreshPendingAfterReconnect = false) }
                }
            }.onFailure { error ->
                handleLoadFailure(host, error)
            }
        }
    }

    fun loadDetail(taskId: String) {
        val host = boundHost ?: return
        val parent = boundParentSessionId ?: return
        val project = boundProjectId ?: return
        val cleanTaskId = taskId.trim()
        if ((!boundAvailable && !requestedAvailable) || cleanTaskId.isEmpty()) return
        if (sessionExpiry.isExpired(host)) {
            clearForAuthExpiry(UnauthorizedSessionException().message)
            return
        }
        val ctxGen = contextGeneration
        val reqGen = ++detailGeneration
        detailJob?.cancel()
        _state.update { it.copy(isLoadingDetail = true) }
        detailJob = viewModelScope.launch {
            val result = repository.getWorkTask(parent, cleanTaskId)
            if (!isSameContext(host, parent, project, ctxGen) || detailGeneration != reqGen) {
                return@launch
            }
            result.onSuccess { detail ->
                val detailKey = workTaskScopeKey(detail.task)
                val verification = resolveWorkTaskDetailResultVerification(detail.task, detail)
                _state.update { current ->
                    val nextVerificationMap = if (detail.task.status == WorkTaskStatus.DONE) {
                        (current.resultVerificationByTaskKey + (detailKey to verification)).toImmutableMap()
                    } else {
                        current.resultVerificationByTaskKey
                    }
                    if (current.activeTaskId != cleanTaskId) {
                        current.copy(
                            isLoadingDetail = false,
                            resultVerificationByTaskKey = nextVerificationMap,
                            detailRefreshPendingAfterReconnect = false,
                        )
                    } else {
                        current.copy(
                            isLoadingDetail = false,
                            activeDetail = detail,
                            detailError = null,
                            resultVerificationByTaskKey = nextVerificationMap,
                            detailRefreshPendingAfterReconnect = false,
                        )
                    }
                }
            }.onFailure { error ->
                if (error is UnauthorizedSessionException) {
                    clearForAuthExpiry(error.message)
                    return@onFailure
                }
                _state.update { current ->
                    val failedTask = current.tasks.firstOrNull { it.id == cleanTaskId }
                    val nextVerificationMap = if (failedTask != null && failedTask.status == WorkTaskStatus.DONE) {
                        (current.resultVerificationByTaskKey + (workTaskScopeKey(failedTask) to WorkTaskResultVerification.FAILED)).toImmutableMap()
                    } else {
                        current.resultVerificationByTaskKey
                    }
                    current.copy(
                        isLoadingDetail = false,
                        detailError = userMessageForError(error),
                        resultVerificationByTaskKey = nextVerificationMap,
                        detailRefreshPendingAfterReconnect = false,
                    )
                }
            }
        }
    }

    fun pauseTask(
        taskId: String,
        offline: Boolean,
        estopActive: Boolean,
        hostMode: HostMode,
        isSessionArchived: Boolean = false,
        onMutated: (() -> Unit)? = null,
    ) {
        mutateTaskPause(
            taskId = taskId,
            pause = true,
            offline = offline,
            estopActive = estopActive,
            hostMode = hostMode,
            isSessionArchived = isSessionArchived,
            onMutated = onMutated,
        )
    }

    fun resumeTask(
        taskId: String,
        offline: Boolean,
        estopActive: Boolean,
        hostMode: HostMode,
        isSessionArchived: Boolean = false,
        onMutated: (() -> Unit)? = null,
    ) {
        mutateTaskPause(
            taskId = taskId,
            pause = false,
            offline = offline,
            estopActive = estopActive,
            hostMode = hostMode,
            isSessionArchived = isSessionArchived,
            onMutated = onMutated,
        )
    }

    fun continuePmTeam(
        offline: Boolean,
        estopActive: Boolean,
        hostMode: HostMode,
        isSessionArchived: Boolean = false,
        onContinued: (() -> Unit)? = null,
    ) {
        val host = boundHost ?: return
        val parent = boundParentSessionId ?: return
        val project = boundProjectId ?: return
        val current = _state.value
        if (current.isContinuingPmTeam ||
            offline ||
            estopActive ||
            isSessionArchived ||
            hostMode != HostMode.NORMAL ||
            sessionExpiry.isExpired(host) ||
            !MobileScope.isMobileOwner(host.scope)
        ) {
            return
        }
        val ctxGen = contextGeneration
        _state.update {
            it.copy(
                isContinuingPmTeam = true,
                pmTeamContinueError = null,
                actionError = null,
                actionNotice = null,
            )
        }
        viewModelScope.launch {
            val result = repository.continuePmTeam(parent)
            if (!isSameContext(host, parent, project, ctxGen)) return@launch
            result.onSuccess {
                _state.update { state ->
                    state.copy(
                        isContinuingPmTeam = false,
                        pmTeamContinueError = null,
                        actionNotice = "팀 작업을 이어서 시작했습니다.",
                    )
                }
                refresh()
                onContinued?.invoke()
            }.onFailure { error ->
                if (error is UnauthorizedSessionException) {
                    clearForAuthExpiry(error.message)
                    return@onFailure
                }
                _state.update { state ->
                    state.copy(
                        isContinuingPmTeam = false,
                        pmTeamContinueError = userMessageForError(error),
                    )
                }
            }
        }
    }

    private fun mutateTaskPause(
        taskId: String,
        pause: Boolean,
        offline: Boolean,
        estopActive: Boolean,
        hostMode: HostMode,
        isSessionArchived: Boolean = false,
        onMutated: (() -> Unit)? = null,
    ) {
        val host = boundHost ?: return
        val parent = boundParentSessionId ?: return
        val project = boundProjectId ?: return
        val cleanTaskId = taskId.trim()
        if (cleanTaskId.isEmpty() || isSessionArchived) return
        val current = _state.value
        val task = current.tasks.firstOrNull { it.id == cleanTaskId }
            ?: current.activeDetail?.task?.takeIf { it.id == cleanTaskId }
            ?: return
        val taskFlag = if (pause) task.canPause else task.canResume
        val writable = MobileScope.isMobileOwner(host.scope)
        if (!canMutateWorkTask(
                writable = writable,
                offline = offline,
                authExpired = sessionExpiry.isExpired(host),
                estopActive = estopActive,
                hostMode = hostMode,
                isPastAttempt = current.isViewingPastAttempt,
                inFlight = cleanTaskId in current.inFlightTaskIds,
                taskFlag = taskFlag,
                isSessionArchived = isSessionArchived,
            )
        ) {
            return
        }
        val ctxGen = contextGeneration
        _state.update {
            it.copy(
                inFlightTaskIds = (it.inFlightTaskIds + cleanTaskId).toImmutableSet(),
                actionError = null,
                actionNotice = null,
            )
        }
        viewModelScope.launch {
            val result = if (pause) {
                repository.pauseWorkTask(parent, cleanTaskId)
            } else {
                repository.resumeWorkTask(parent, cleanTaskId)
            }
            if (!isSameContext(host, parent, project, ctxGen)) return@launch
            result.onSuccess { updated ->
                _state.update { state ->
                    val nextTasks = state.snapshot?.tasks?.map { item ->
                        if (item.id == updated.id) updated else item
                    }?.toImmutableList()
                    val nextSnapshot = state.snapshot?.let { snap ->
                        if (nextTasks != null) snap.copy(tasks = nextTasks) else snap
                    }
                    state.copy(
                        inFlightTaskIds = (state.inFlightTaskIds - cleanTaskId).toImmutableSet(),
                        snapshot = nextSnapshot,
                        activeDetail = state.activeDetail?.takeIf { it.task.id == updated.id }?.copy(task = updated)
                            ?: state.activeDetail,
                        actionNotice = if (pause) "작업을 멈췄습니다." else "작업을 다시 이어 갑니다.",
                    )
                }
                refresh()
                onMutated?.invoke()
            }.onFailure { error ->
                handleActionFailure(host, parent, project, ctxGen, error, removeTaskId = cleanTaskId, removeRequestId = null)
            }
        }
    }

    fun answerRequest(
        taskSessionId: String,
        requestId: String,
        answer: WorkTaskAnswer,
        offline: Boolean,
        estopActive: Boolean,
        hostMode: HostMode,
        isSessionArchived: Boolean = false,
        onSettled: (() -> Unit)? = null,
    ) {
        val host = boundHost ?: return
        val parent = boundParentSessionId ?: return
        val project = boundProjectId ?: return
        val current = _state.value
        if (current.detailError != null || current.loadError != null) return
        val activeRequest = current.activeDetail?.request
        val writable = MobileScope.isMobileOwner(host.scope)
        val matchesCurrentTaskSession = current.snapshot?.tasks?.any { it.sessionId == taskSessionId } == true
        if (!matchesCurrentTaskSession) {
            _state.update { it.copy(actionError = "현재 담당 세션이 아닙니다. 최신 상태를 다시 확인해 주세요.") }
            refresh()
            return
        }
        if (activeRequest == null || activeRequest.id != requestId) {
            _state.update { it.copy(actionError = "요청 상태가 바뀌었습니다. 최신 상태를 다시 확인해 주세요.") }
            refresh()
            return
        }
        if (!canAnswerWorkTaskRequest(
                requestId = requestId,
                requestSessionId = activeRequest.sessionId,
                currentSessionId = taskSessionId,
                writable = writable,
                offline = offline,
                authExpired = sessionExpiry.isExpired(host),
                estopActive = estopActive,
                hostMode = hostMode,
                isPastAttempt = current.isViewingPastAttempt,
                isTaskArchived = isSessionArchived,
                inFlight = requestId in current.inFlightRequestIds,
            )
        ) {
            return
        }
        val ctxGen = contextGeneration
        _state.update {
            it.copy(
                inFlightRequestIds = (it.inFlightRequestIds + requestId).toImmutableSet(),
                actionError = null,
                actionNotice = null,
            )
        }
        viewModelScope.launch {
            val result = repository.answerWorkRequest(taskSessionId, requestId, answer)
            if (!isSameContext(host, parent, project, ctxGen)) return@launch
            result.onSuccess { receipt ->
                val notice = when {
                    receipt.idempotentReplay -> "이미 같은 답이 처리되었습니다."
                    answer is WorkTaskAnswer.Approve -> "승인을 전달했습니다."
                    answer is WorkTaskAnswer.Deny -> "거절했습니다."
                    else -> "답변을 전달했습니다."
                }
                _state.update { state ->
                    state.copy(
                        inFlightRequestIds = (state.inFlightRequestIds - requestId).toImmutableSet(),
                        selectedChoiceByRequestId = (state.selectedChoiceByRequestId - requestId).toImmutableMap(),
                        actionNotice = notice,
                    )
                }
                refresh()
                onSettled?.invoke()
            }.onFailure { error ->
                handleActionFailure(host, parent, project, ctxGen, error, removeTaskId = null, removeRequestId = requestId)
            }
        }
    }

    private fun applySnapshot(
        host: HostProfile,
        parent: String,
        snapshot: WorkTaskListSnapshot,
        clearVerifiedResults: Boolean = false,
    ) {
        val project = boundProjectId ?: snapshot.projectId
        val key = seenKeyOf(host, parent)
        val serverCount = snapshot.pm.answerCount
        val lastSeen = lastSeenPmAnswerByKey[key]
        val nextNewCount = if (currentlyOnPmSession || lastSeen == null) {
            lastSeenPmAnswerByKey[key] = serverCount
            0
        } else {
            computeNewPmAnswerCount(serverCount, lastSeen)
        }
        val activeScopeKeys = snapshot.tasks.map(::workTaskScopeKey).toSet()
        _state.update { current ->
            val currentActiveId = current.activeTaskId
            val stillExists = currentActiveId != null && snapshot.tasks.any { it.id == currentActiveId }
            val retainedVerification = if (clearVerifiedResults) {
                persistentMapOf()
            } else {
                current.resultVerificationByTaskKey.filterKeys { it in activeScopeKeys }.toImmutableMap()
            }
            current.copy(
                available = true,
                isLoading = false,
                snapshot = snapshot,
                newPmAnswerCount = nextNewCount,
                activeTaskId = currentActiveId.takeIf { stillExists },
                activeDetail = current.activeDetail.takeIf { stillExists },
                detailError = if (stillExists) current.detailError ?: current.loadError else null,
                loadError = null,
                loadErrorCode = null,
                loadErrorHttpStatus = null,
                resultVerificationByTaskKey = retainedVerification,
            )
        }
        val pendingVerifyTasks = snapshot.tasks.filter { task ->
            if (task.status != WorkTaskStatus.DONE) return@filter false
            if (task.completion != WorkTaskCompletion.HUMAN_APPROVAL &&
                task.completion != WorkTaskCompletion.HUMAN_CHOICE
            ) {
                return@filter false
            }
            val currentVerification = _state.value.resultVerificationByTaskKey[workTaskScopeKey(task)]
            currentVerification != WorkTaskResultVerification.PRESENT &&
                currentVerification != WorkTaskResultVerification.MISSING
        }
        if (pendingVerifyTasks.isNotEmpty() && project.isNotBlank()) {
            val ctxGen = contextGeneration
            resultVerifyJob?.cancel()
            resultVerifyJob = viewModelScope.launch {
                for (task in pendingVerifyTasks) {
                    if (!isSameContext(host, parent, project, ctxGen)) return@launch
                    val scopeKey = workTaskScopeKey(task)
                    val existing = _state.value.resultVerificationByTaskKey[scopeKey]
                    if (existing == WorkTaskResultVerification.PRESENT || existing == WorkTaskResultVerification.MISSING) {
                        continue
                    }
                    repository.getWorkTask(parent, task.id)
                        .onSuccess { detail ->
                            if (!isSameContext(host, parent, project, ctxGen)) return@onSuccess
                            if (workTaskScopeKey(detail.task) == scopeKey) {
                                val verification = resolveWorkTaskDetailResultVerification(detail.task, detail)
                                _state.update { cur ->
                                    cur.copy(
                                        resultVerificationByTaskKey = (cur.resultVerificationByTaskKey + (scopeKey to verification)).toImmutableMap(),
                                    )
                                }
                            }
                        }
                        .onFailure { error ->
                            if (!isSameContext(host, parent, project, ctxGen)) return@onFailure
                            if (error is UnauthorizedSessionException) {
                                clearForAuthExpiry(error.message)
                                return@onFailure
                            }
                            _state.update { cur ->
                                cur.copy(
                                    resultVerificationByTaskKey = (cur.resultVerificationByTaskKey + (scopeKey to WorkTaskResultVerification.FAILED)).toImmutableMap(),
                                )
                            }
                        }
                }
            }
        }
    }

    private fun handleLoadFailure(host: HostProfile, error: Throwable) {
        when (error) {
            is UnauthorizedSessionException -> clearForAuthExpiry(error.message)
            is HostNotConnectedException -> clear()
            is PmWorkTasksException -> {
                if (error.isCapabilityUnavailable) {
                    boundAvailable = false
                    _state.update {
                        it.copy(
                            isLoading = false,
                            available = false,
                            snapshot = null,
                            activeDetail = null,
                            loadError = error.message,
                            loadErrorCode = error.errorCode,
                            loadErrorHttpStatus = error.httpStatus,
                        )
                    }
                } else {
                    _state.update {
                        it.copy(
                            isLoading = false,
                            loadError = error.message,
                            loadErrorCode = error.errorCode,
                            loadErrorHttpStatus = error.httpStatus,
                        )
                    }
                }
            }
            else -> {
                val message = if (error is IOException && error.message == DynamicHostInterceptor.HOST_BINDING_CHANGED_MESSAGE) {
                    null
                } else {
                    userMessageForError(error)
                }
                _state.update {
                    it.copy(
                        isLoading = false,
                        loadError = message,
                    )
                }
            }
        }
    }

    private fun handleActionFailure(
        host: HostProfile,
        parent: String,
        project: String,
        ctxGen: Long,
        error: Throwable,
        removeTaskId: String?,
        removeRequestId: String?,
    ) {
        if (!isSameContext(host, parent, project, ctxGen)) return
        if (error is UnauthorizedSessionException) {
            clearForAuthExpiry(error.message)
            return
        }
        val needsRefresh = (error as? PmWorkTasksException)?.needsRefresh == true
        _state.update { state ->
            state.copy(
                inFlightTaskIds = if (removeTaskId != null) {
                    (state.inFlightTaskIds - removeTaskId).toImmutableSet()
                } else {
                    state.inFlightTaskIds
                },
                inFlightRequestIds = if (removeRequestId != null) {
                    (state.inFlightRequestIds - removeRequestId).toImmutableSet()
                } else {
                    state.inFlightRequestIds
                },
                actionError = userMessageForError(error),
            )
        }
        if (needsRefresh) {
            refresh()
        }
    }

    private fun isSameContext(
        host: HostProfile,
        parent: String,
        project: String,
        ctxGen: Long,
    ): Boolean = contextGeneration == ctxGen &&
        boundHost == host &&
        boundParentSessionId == parent &&
        boundProjectId == project &&
        !sessionExpiry.isExpired(host)

    private fun isCurrentListRequest(
        host: HostProfile,
        parent: String,
        project: String,
        ctxGen: Long,
        reqListGen: Long,
    ): Boolean = isSameContext(host, parent, project, ctxGen) && listGeneration == reqListGen

    private fun clearForAuthExpiry(message: String?) {
        contextGeneration += 1L
        listGeneration += 1L
        detailGeneration += 1L
        refreshJob?.cancel()
        detailJob?.cancel()
        resultVerifyJob?.cancel()
        _state.update {
            PmWorkTasksUiState(
                hostId = it.hostId,
                hostKey = it.hostKey,
                projectId = it.projectId,
                parentSessionId = it.parentSessionId,
                available = false,
                loadError = message ?: UnauthorizedSessionException().message,
                loadErrorHttpStatus = 401,
            )
        }
    }

    private fun userMessageForError(error: Throwable): String =
        error.message?.takeIf { it.isNotBlank() } ?: "작업 정보를 불러오지 못했습니다."
}
