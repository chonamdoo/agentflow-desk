package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.SessionCompactReceipt
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionParityRepository
import dagger.hilt.android.lifecycle.HiltViewModel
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
data class SessionParityUiState(
    val hostId: String? = null,
    val sessionId: String? = null,
    val writable: Boolean = false,
    val isCompacting: Boolean = false,
    val lastCompactReceipt: SessionCompactReceipt? = null,
    val compactError: String? = null,
    val toolApprovals: ImmutableList<SessionToolApproval> = persistentListOf(),
    val loadingApprovals: Boolean = false,
    val busyApprovalIds: ImmutableSet<String> = persistentSetOf(),
    val approvalsError: String? = null,
    val noticeMessage: String? = null,
    val answeringRequestIds: ImmutableSet<String> = persistentSetOf(),
    val answeredRequestIds: ImmutableSet<String> = persistentSetOf(),
    val questionErrors: ImmutableMap<String, String> = persistentMapOf(),
)

@HiltViewModel
class SessionParityViewModel @Inject constructor(
    private val repository: SessionParityRepository,
) : ViewModel() {
    private val _state = MutableStateFlow(SessionParityUiState())
    val state: StateFlow<SessionParityUiState> = _state.asStateFlow()

    private var boundHost: HostProfile? = null
    private var boundSessionId: String? = null
    private var generation: Long = 0L
    private var refreshGeneration: Long = 0L
    private var refreshJob: Job? = null

    fun bind(host: HostProfile?, sessionId: String?) {
        val cleanSession = sessionId?.trim()?.takeIf { it.isNotEmpty() }
        if (boundHost == host && boundSessionId == cleanSession) return
        generation++
        refreshGeneration++
        refreshJob?.cancel()
        boundHost = host
        boundSessionId = cleanSession
        _state.value = SessionParityUiState(
            hostId = host?.id,
            sessionId = cleanSession,
            writable = host != null && ParityPermissionPolicy.isWritable(host.scope),
        )
        if (host != null && cleanSession != null) {
            refreshToolApprovals()
        }
    }

    private fun isCurrent(expectedGen: Long, host: HostProfile, sessionId: String): Boolean =
        generation == expectedGen && boundHost == host && boundSessionId == sessionId

    fun compactSession(onSuccess: (() -> Unit)? = null) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        if (!_state.value.writable || _state.value.isCompacting) return
        val expectedGen = generation
        _state.update { it.copy(isCompacting = true, compactError = null, noticeMessage = null) }
        viewModelScope.launch {
            try {
                repository.compactSession(host, sessionId).onSuccess { receipt ->
                    if (isCurrent(expectedGen, host, sessionId)) {
                        _state.update {
                            it.copy(
                                lastCompactReceipt = receipt,
                                compactError = null,
                                noticeMessage = "세션을 압축했습니다 (상태: ${receipt.status}).",
                            )
                        }
                        onSuccess?.invoke()
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, sessionId)) {
                        _state.update { it.copy(compactError = err.message) }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update { it.copy(isCompacting = false) }
                }
            }
        }
    }

    fun refreshToolApprovals() {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val expectedGen = generation
        val expectedRefresh = ++refreshGeneration
        refreshJob?.cancel()
        _state.update { it.copy(loadingApprovals = true, approvalsError = null) }
        refreshJob = viewModelScope.launch {
            try {
                repository.listToolApprovals(host, sessionId, "pending").onSuccess { items ->
                    if (isCurrent(expectedGen, host, sessionId) && refreshGeneration == expectedRefresh) {
                        _state.update {
                            it.copy(toolApprovals = items.toImmutableList(), approvalsError = null)
                        }
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, sessionId) && refreshGeneration == expectedRefresh) {
                        _state.update { it.copy(approvalsError = err.message) }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, sessionId) && refreshGeneration == expectedRefresh) {
                    _state.update { it.copy(loadingApprovals = false) }
                }
            }
        }
    }

    fun decideToolApproval(
        approval: SessionToolApproval,
        decision: String,
        reason: String? = null,
        nowEpochMs: Long = System.currentTimeMillis(),
    ) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        if (!_state.value.writable || approval.approvalId in _state.value.busyApprovalIds) return
        val expectedGen = generation
        _state.update {
            it.copy(
                busyApprovalIds = (it.busyApprovalIds + approval.approvalId).toImmutableSet(),
                approvalsError = null,
                noticeMessage = null,
            )
        }
        viewModelScope.launch {
            try {
                repository.decideToolApproval(
                    host = host,
                    sessionId = sessionId,
                    approvalId = approval.approvalId,
                    decision = decision,
                    actionHash = approval.actionHash,
                    reason = reason,
                    nowEpochMs = nowEpochMs,
                ).onSuccess {
                    if (isCurrent(expectedGen, host, sessionId)) {
                        val refreshed = repository.listToolApprovals(host, sessionId, "pending")
                        if (isCurrent(expectedGen, host, sessionId)) {
                            _state.update { current ->
                                current.copy(
                                    toolApprovals = refreshed.getOrNull()?.toImmutableList()
                                        ?: current.toolApprovals.filterNot { it.approvalId == approval.approvalId }.toImmutableList(),
                                    noticeMessage = if (decision == "approve") "도구 실행을 승인했습니다." else "도구 실행을 거절했습니다.",
                                )
                            }
                        }
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, sessionId)) {
                        _state.update { it.copy(approvalsError = err.message) }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update {
                        it.copy(busyApprovalIds = (it.busyApprovalIds - approval.approvalId).toImmutableSet())
                    }
                }
            }
        }
    }

    fun answerQuestion(requestId: String, answers: Map<String, List<String>>, onSettled: () -> Unit) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val current = _state.value
        if (!current.writable || requestId in current.answeringRequestIds || requestId in current.answeredRequestIds) return
        val expectedGen = generation
        _state.update {
            it.copy(
                answeringRequestIds = (it.answeringRequestIds + requestId).toImmutableSet(),
                questionErrors = (it.questionErrors - requestId).toImmutableMap(),
            )
        }
        viewModelScope.launch {
            val result = repository.respondToQuestion(host, sessionId, requestId, answers)
            if (!isCurrent(expectedGen, host, sessionId)) return@launch
            val error = result.exceptionOrNull()
            _state.update {
                it.copy(
                    answeringRequestIds = (it.answeringRequestIds - requestId).toImmutableSet(),
                    answeredRequestIds = if (error == null) {
                        (it.answeredRequestIds + requestId).toImmutableSet()
                    } else {
                        it.answeredRequestIds
                    },
                    questionErrors = if (error == null) {
                        it.questionErrors
                    } else {
                        (it.questionErrors + (requestId to error.message.orEmpty())).toImmutableMap()
                    },
                )
            }
            if (error == null || (error as? ParityFailureException)?.httpStatus in SETTLED_QUESTION_STATUSES) onSettled()
        }
    }

    private companion object {
        val SETTLED_QUESTION_STATUSES = setOf(404, 409)
    }
}
