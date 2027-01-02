package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SwarmBatch
import com.agentflow.mobile.core.model.SwarmBatchState
import com.agentflow.mobile.core.model.SwarmPlanException
import com.agentflow.mobile.core.model.SwarmSlicePatch
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.effectiveKnownFailedRetryRefs
import com.agentflow.mobile.core.model.isSwarmSliceRetryAllowed
import com.agentflow.mobile.core.model.matchWorkTaskForSlice
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SwarmBatchRepository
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

@Immutable
data class SwarmPlanUiState(
    val hostId: String? = null,
    val projectId: String? = null,
    val canEdit: Boolean = false,
    val isLoading: Boolean = false,
    val batches: ImmutableList<SwarmBatch> = persistentListOf(),
    val inFlightBatchIds: ImmutableSet<String> = persistentSetOf(),
    val loadError: String? = null,
    val loadErrorCode: String? = null,
    val loadErrorHttpStatus: Int? = null,
    val batchErrors: ImmutableMap<String, String> = persistentMapOf(),
    val batchNotices: ImmutableMap<String, String> = persistentMapOf(),
)

@Immutable
data class SwarmPlanActions(
    val onRefresh: () -> Unit = {},
    val onApprove: (batch: SwarmBatch, compositionsShown: Boolean) -> Unit = { _, _ -> },
    val onReject: (batch: SwarmBatch) -> Unit = {},
    val onRevise: (batch: SwarmBatch, baseOid: String?, slices: List<SwarmSlicePatch>, onSuccess: () -> Unit) -> Unit = { _, _, _, _ -> },
    val onRetry: (batch: SwarmBatch, sliceRefs: List<String>?) -> Unit = { _, _ -> },
    val onDismissBatchMessage: (batchId: String) -> Unit = {},
)

@HiltViewModel
class SwarmPlanViewModel @Inject constructor(
    private val repository: SwarmBatchRepository,
    private val sessionExpiry: SessionExpiry,
) : ViewModel() {
    internal constructor(repository: SwarmBatchRepository) : this(repository, SessionExpiry())

    private val _state = MutableStateFlow(SwarmPlanUiState())
    val state: StateFlow<SwarmPlanUiState> = _state.asStateFlow()

    private var boundHost: HostProfile? = null
    private var boundProjectId: String? = null
    private var generation: Long = 0L
    private var refreshJob: Job? = null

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

    fun bind(host: HostProfile?, projectId: String?) {
        val cleanProject = projectId?.trim()?.takeIf { it.isNotEmpty() }
        if (boundHost == host && boundProjectId == cleanProject) {
            if (host != null && sessionExpiry.isExpired(host)) {
                clearForAuthExpiry(UnauthorizedSessionException().message)
            }
            return
        }
        generation++
        refreshJob?.cancel()
        boundHost = host
        boundProjectId = cleanProject
        if (host != null && sessionExpiry.isExpired(host)) {
            _state.value = SwarmPlanUiState(
                hostId = host.id,
                projectId = cleanProject,
                canEdit = false,
                loadError = UnauthorizedSessionException().message,
                loadErrorCode = "unauthorized",
                loadErrorHttpStatus = 401,
            )
            return
        }
        _state.value = SwarmPlanUiState(
            hostId = host?.id,
            projectId = cleanProject,
            canEdit = host != null && MobileScope.isMobileOwner(host.scope),
        )
        if (host != null && cleanProject != null) {
            refresh()
        }
    }

    fun clear() {
        bind(null, null)
    }

    fun refresh() {
        val host = boundHost ?: return
        val projectId = boundProjectId ?: return
        if (sessionExpiry.isExpired(host)) {
            clearForAuthExpiry(UnauthorizedSessionException().message)
            return
        }
        val expectedGen = generation
        refreshJob?.cancel()
        _state.update { it.copy(isLoading = true, loadError = null, loadErrorCode = null, loadErrorHttpStatus = null) }
        refreshJob = viewModelScope.launch {
            try {
                repository.listBatches(projectId = projectId, state = "all", limit = 50)
                    .onSuccess { items ->
                        if (isCurrent(expectedGen, host, projectId)) {
                            _state.update {
                                it.copy(
                                    batches = items.toImmutableList(),
                                    loadError = null,
                                    loadErrorCode = null,
                                    loadErrorHttpStatus = null,
                                )
                            }
                        }
                    }
                    .onFailure { err ->
                        if (isCurrent(expectedGen, host, projectId)) {
                            handleLoadFailure(host, err)
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, projectId)) {
                    _state.update { it.copy(isLoading = false) }
                }
            }
        }
    }

    fun approve(
        batch: SwarmBatch,
        compositionsShown: Boolean,
        onMutated: (() -> Unit)? = null,
    ) {
        val host = boundHost ?: return
        val projectId = boundProjectId ?: return
        if (sessionExpiry.isExpired(host)) {
            clearForAuthExpiry(UnauthorizedSessionException().message)
            return
        }
        val liveBatch = _state.value.batches.firstOrNull { it.batchId == batch.batchId }
        if (batch.state != SwarmBatchState.PROPOSED ||
            liveBatch == null ||
            liveBatch.state != SwarmBatchState.PROPOSED ||
            liveBatch.planSha != batch.planSha
        ) {
            val reason = when {
                liveBatch == null -> "계획을 찾을 수 없습니다. 최신 계획을 다시 불러와 주세요."
                liveBatch.state != SwarmBatchState.PROPOSED -> "승인 대기 상태의 계획만 승인할 수 있습니다."
                else -> "다른 기기에서 계획이 수정되어 버전이 다릅니다. 최신 계획을 다시 확인해 주세요."
            }
            setBatchError(batch.batchId, reason)
            return
        }
        if (!beginBatchAction(batch.batchId)) return
        val expectedGen = generation
        viewModelScope.launch {
            try {
                repository.approveBatch(
                    projectId = projectId,
                    batchId = batch.batchId,
                    planSha = batch.planSha,
                    compositionsShown = compositionsShown,
                ).onSuccess { outcome ->
                    if (!isCurrent(expectedGen, host, projectId)) return@onSuccess
                    val dispatchError = outcome.dispatchError
                    if (dispatchError != null) {
                        setBatchError(
                            batch.batchId,
                            "계획은 승인되었지만 실행을 시작하지 못했습니다: ${dispatchError.message.ifBlank { dispatchError.code }}",
                        )
                    } else {
                        setBatchNotice(batch.batchId, "계획을 승인했습니다.")
                    }
                    refresh()
                    onMutated?.invoke()
                }.onFailure { err ->
                    handleMutationFailure(expectedGen, host, projectId, batch.batchId, err)
                }
            } finally {
                finishBatchAction(expectedGen, host, projectId, batch.batchId)
            }
        }
    }

    fun reject(
        batch: SwarmBatch,
        onMutated: (() -> Unit)? = null,
    ) {
        val host = boundHost ?: return
        val projectId = boundProjectId ?: return
        if (sessionExpiry.isExpired(host)) {
            clearForAuthExpiry(UnauthorizedSessionException().message)
            return
        }
        val liveBatch = _state.value.batches.firstOrNull { it.batchId == batch.batchId }
        if (batch.state != SwarmBatchState.PROPOSED ||
            liveBatch == null ||
            liveBatch.state != SwarmBatchState.PROPOSED ||
            liveBatch.planSha != batch.planSha
        ) {
            val reason = when {
                liveBatch == null -> "계획을 찾을 수 없습니다. 최신 계획을 다시 불러와 주세요."
                liveBatch.state != SwarmBatchState.PROPOSED -> "승인 대기 상태의 계획만 거절할 수 있습니다."
                else -> "다른 기기에서 계획이 수정되어 버전이 다릅니다. 최신 계획을 다시 확인해 주세요."
            }
            setBatchError(batch.batchId, reason)
            return
        }
        if (!beginBatchAction(batch.batchId)) return
        val expectedGen = generation
        viewModelScope.launch {
            try {
                repository.rejectBatch(
                    projectId = projectId,
                    batchId = batch.batchId,
                    planSha = batch.planSha,
                ).onSuccess {
                    if (!isCurrent(expectedGen, host, projectId)) return@onSuccess
                    setBatchNotice(batch.batchId, "계획을 거절했습니다.")
                    refresh()
                    onMutated?.invoke()
                }.onFailure { err ->
                    handleMutationFailure(expectedGen, host, projectId, batch.batchId, err)
                }
            } finally {
                finishBatchAction(expectedGen, host, projectId, batch.batchId)
            }
        }
    }

    fun revise(
        batch: SwarmBatch,
        baseOid: String?,
        slices: List<SwarmSlicePatch>,
        onSuccess: () -> Unit = {},
        onMutated: (() -> Unit)? = null,
    ) {
        val host = boundHost ?: return
        val projectId = boundProjectId ?: return
        if (sessionExpiry.isExpired(host)) {
            clearForAuthExpiry(UnauthorizedSessionException().message)
            return
        }
        val liveBatch = _state.value.batches.firstOrNull { it.batchId == batch.batchId }
        if (batch.state != SwarmBatchState.PROPOSED ||
            liveBatch == null ||
            liveBatch.state != SwarmBatchState.PROPOSED ||
            liveBatch.planSha != batch.planSha
        ) {
            val reason = when {
                liveBatch == null -> "계획을 찾을 수 없습니다. 최신 계획을 다시 불러와 주세요."
                liveBatch.state != SwarmBatchState.PROPOSED -> "승인 대기 상태의 계획만 수정할 수 있습니다."
                else -> "다른 기기에서 계획이 수정되어 버전이 다릅니다. 최신 계획을 다시 확인해 주세요."
            }
            setBatchError(batch.batchId, reason)
            return
        }
        if (!beginBatchAction(batch.batchId)) return
        val expectedGen = generation
        viewModelScope.launch {
            try {
                repository.reviseBatch(
                    projectId = projectId,
                    batchId = batch.batchId,
                    planSha = batch.planSha,
                    baseOid = baseOid,
                    slices = slices,
                ).onSuccess { revised ->
                    if (!isCurrent(expectedGen, host, projectId)) return@onSuccess
                    _state.update { current ->
                        val replaced = current.batches.map { existing ->
                            if (existing.batchId == revised.batchId) revised else existing
                        }.toImmutableList()
                        current.copy(
                            batches = replaced,
                            batchErrors = (current.batchErrors - batch.batchId).toImmutableMap(),
                            batchNotices = (current.batchNotices + (batch.batchId to "계획을 수정했습니다. 변경된 구성을 확인한 뒤 승인해 주세요.")).toImmutableMap(),
                        )
                    }
                    onSuccess()
                    refresh()
                    onMutated?.invoke()
                }.onFailure { err ->
                    handleMutationFailure(expectedGen, host, projectId, batch.batchId, err)
                }
            } finally {
                finishBatchAction(expectedGen, host, projectId, batch.batchId)
            }
        }
    }

    fun retry(
        batch: SwarmBatch,
        sliceRefs: List<String>? = null,
        sharedTasks: List<WorkTaskItem>? = null,
        onMutated: (() -> Unit)? = null,
    ) {
        val host = boundHost ?: return
        val projectId = boundProjectId ?: return
        if (sessionExpiry.isExpired(host)) {
            clearForAuthExpiry(UnauthorizedSessionException().message)
            return
        }
        val liveBatch = _state.value.batches.firstOrNull { it.batchId == batch.batchId }
        if (liveBatch == null) {
            setBatchError(batch.batchId, "계획을 찾을 수 없습니다. 최신 계획을 다시 불러와 주세요.")
            return
        }
        if (liveBatch.planSha != batch.planSha) {
            setBatchError(batch.batchId, "계획 버전이 바뀌어 재시도할 수 없습니다. 최신 상태를 확인해 주세요.")
            return
        }
        val allowedRefs = liveBatch.slices
            .filter { slice ->
                val matchedTask = matchWorkTaskForSlice(sharedTasks, liveBatch.batchId, slice)
                isSwarmSliceRetryAllowed(slice, matchedTask, hasWorkTaskResume = false)
            }
            .map { it.ref.trim() }
            .filter { it.isNotEmpty() }
            .toSet()
        val resolvedRefs = sliceRefs
            ?.map { it.trim() }
            ?.filter { it.isNotEmpty() }
            ?: effectiveKnownFailedRetryRefs(liveBatch, sharedTasks)
        val canBatchRetryState = liveBatch.state != SwarmBatchState.PROPOSED &&
            liveBatch.state != SwarmBatchState.REJECTED &&
            liveBatch.state != SwarmBatchState.COMPLETED
        if (!canBatchRetryState || resolvedRefs.isEmpty() || resolvedRefs.any { it !in allowedRefs }) {
            setBatchError(batch.batchId, "다시 시도할 수 있는 상태의 작업만 재시도할 수 있습니다.")
            return
        }
        if (!beginBatchAction(batch.batchId)) return
        val expectedGen = generation
        viewModelScope.launch {
            try {
                repository.retryBatch(
                    projectId = projectId,
                    batchId = batch.batchId,
                    planSha = liveBatch.planSha,
                    sliceRefs = resolvedRefs,
                ).onSuccess { outcome ->
                    if (!isCurrent(expectedGen, host, projectId)) return@onSuccess
                    val dispatchError = outcome.dispatchError
                    if (dispatchError != null) {
                        setBatchError(
                            batch.batchId,
                            "재시도 중 실행 오류가 발생했습니다: ${dispatchError.message.ifBlank { dispatchError.code }}",
                        )
                    } else {
                        val count = outcome.retried.size
                        val msg = if (count > 0) "실패 작업 ${count}건을 다시 시도했습니다." else "다시 시도를 요청했습니다."
                        setBatchNotice(batch.batchId, msg)
                    }
                    refresh()
                    onMutated?.invoke()
                }.onFailure { err ->
                    handleMutationFailure(expectedGen, host, projectId, batch.batchId, err)
                }
            } finally {
                finishBatchAction(expectedGen, host, projectId, batch.batchId)
            }
        }
    }

    fun dismissBatchMessage(batchId: String) {
        _state.update {
            it.copy(
                batchErrors = (it.batchErrors - batchId).toImmutableMap(),
                batchNotices = (it.batchNotices - batchId).toImmutableMap(),
            )
        }
    }

    private fun handleLoadFailure(host: HostProfile, err: Throwable) {
        if (err is UnauthorizedSessionException) {
            sessionExpiry.expire(host)
            clearForAuthExpiry(err.message)
            return
        }
        val planErr = err as? SwarmPlanException
        val mustClearStale = isHostInvalidationError(err) ||
            planErr?.httpStatus == 404 ||
            planErr?.httpStatus == 401
        _state.update { current ->
            current.copy(
                batches = if (mustClearStale) persistentListOf() else current.batches,
                batchErrors = if (mustClearStale) persistentMapOf() else current.batchErrors,
                batchNotices = if (mustClearStale) persistentMapOf() else current.batchNotices,
                loadError = err.message ?: "계획을 불러오지 못했습니다.",
                loadErrorCode = planErr?.errorCode,
                loadErrorHttpStatus = planErr?.httpStatus,
            )
        }
    }

    private fun handleMutationFailure(
        expectedGen: Long,
        host: HostProfile,
        projectId: String,
        batchId: String,
        err: Throwable,
    ) {
        if (!isCurrent(expectedGen, host, projectId)) return
        if (err is UnauthorizedSessionException) {
            sessionExpiry.expire(host)
            clearForAuthExpiry(err.message)
            return
        }
        if (isHostInvalidationError(err)) {
            _state.update { current ->
                current.copy(
                    batches = persistentListOf(),
                    batchErrors = persistentMapOf(),
                    batchNotices = persistentMapOf(),
                    loadError = err.message ?: "호스트 연결이 바뀌었습니다.",
                    loadErrorCode = null,
                    loadErrorHttpStatus = null,
                )
            }
            return
        }
        val planErr = err as? SwarmPlanException
        if (planErr?.httpStatus == 404) {
            val clearAll = planErr.errorCode.equals("project_not_found", ignoreCase = true)
            _state.update { current ->
                current.copy(
                    batches = if (clearAll) {
                        persistentListOf()
                    } else {
                        current.batches.filterNot { it.batchId == batchId }.toImmutableList()
                    },
                    batchErrors = if (clearAll) {
                        persistentMapOf()
                    } else {
                        (current.batchErrors - batchId).toImmutableMap()
                    },
                    batchNotices = if (clearAll) {
                        persistentMapOf()
                    } else {
                        (current.batchNotices - batchId).toImmutableMap()
                    },
                    loadError = planErr.message,
                    loadErrorCode = planErr.errorCode,
                    loadErrorHttpStatus = 404,
                )
            }
            return
        }
        setBatchError(batchId, err.message ?: "계획 요청을 처리하지 못했습니다.")
        if (planErr?.needsRefresh == true) {
            refresh()
        }
    }

    private fun clearForAuthExpiry(message: String?) {
        generation++
        refreshJob?.cancel()
        _state.value = SwarmPlanUiState(
            hostId = boundHost?.id,
            projectId = boundProjectId,
            canEdit = false,
            loadError = message ?: UnauthorizedSessionException().message,
            loadErrorCode = "unauthorized",
            loadErrorHttpStatus = 401,
        )
    }

    private fun isHostInvalidationError(err: Throwable): Boolean =
        err is HostNotConnectedException ||
            (err is IOException && err.message == DynamicHostInterceptor.HOST_BINDING_CHANGED_MESSAGE)

    private fun beginBatchAction(batchId: String): Boolean {
        var started = false
        _state.update { current ->
            if (batchId in current.inFlightBatchIds) {
                current
            } else {
                started = true
                current.copy(
                    inFlightBatchIds = (current.inFlightBatchIds + batchId).toImmutableSet(),
                    batchErrors = (current.batchErrors - batchId).toImmutableMap(),
                    batchNotices = (current.batchNotices - batchId).toImmutableMap(),
                )
            }
        }
        return started
    }

    private fun finishBatchAction(
        expectedGen: Long,
        host: HostProfile,
        projectId: String,
        batchId: String,
    ) {
        if (!isCurrent(expectedGen, host, projectId)) return
        _state.update { current ->
            current.copy(inFlightBatchIds = (current.inFlightBatchIds - batchId).toImmutableSet())
        }
    }

    private fun setBatchError(batchId: String, message: String) {
        _state.update { current ->
            current.copy(
                batchErrors = (current.batchErrors + (batchId to message)).toImmutableMap(),
                batchNotices = (current.batchNotices - batchId).toImmutableMap(),
            )
        }
    }

    private fun setBatchNotice(batchId: String, message: String) {
        _state.update { current ->
            current.copy(
                batchNotices = (current.batchNotices + (batchId to message)).toImmutableMap(),
                batchErrors = (current.batchErrors - batchId).toImmutableMap(),
            )
        }
    }

    private fun isCurrent(expectedGen: Long, host: HostProfile, projectId: String): Boolean =
        generation == expectedGen && boundHost == host && boundProjectId == projectId
}
