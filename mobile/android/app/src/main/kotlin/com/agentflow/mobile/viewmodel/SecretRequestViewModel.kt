package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.SecretRequest
import com.agentflow.mobile.core.model.SecretRequestAnswer
import com.agentflow.mobile.core.model.SecretRequestCopy
import com.agentflow.mobile.core.model.SecretRequestLock
import com.agentflow.mobile.core.model.SecretRequestStatus
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SecretRequestRepository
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

data class SecretRequestChange(
    val sessionId: String,
    val event: DeskRealtimeEvent.SessionSecretRequestUpdated? = null,
)

@Immutable
data class SecretRequestsUiState(
    val sessionId: String? = null,
    val requests: ImmutableList<SecretRequest> = persistentListOf(),
    val lock: SecretRequestLock? = null,
    val loadFailed: Boolean = false,
    val answeringIds: ImmutableSet<String> = persistentSetOf(),
    val answerErrors: ImmutableMap<String, String> = persistentMapOf(),
)

@Immutable
data class SecretRequestActions(
    val onAnswer: (requestId: String, answer: SecretRequestAnswer) -> Unit = { _, _ -> },
    val onReload: () -> Unit = {},
)

@HiltViewModel
class SecretRequestViewModel @Inject constructor(
    private val repository: SecretRequestRepository,
) : ViewModel() {
    private val _state = MutableStateFlow(SecretRequestsUiState())
    val state: StateFlow<SecretRequestsUiState> = _state.asStateFlow()

    val actions = SecretRequestActions(onAnswer = ::answer, onReload = ::refresh)

    private var boundHost: HostProfile? = null
    private var boundSessionId: String? = null
    private var generation = 0L
    private var refreshJob: Job? = null
    private val settled = mutableMapOf<String, SecretRequestStatus>()

    fun bind(host: HostProfile?, sessionId: String?) {
        val cleanSession = sessionId?.trim()?.takeIf { it.isNotEmpty() }
        if (boundHost != host || boundSessionId != cleanSession) {
            generation++
            refreshJob?.cancel()
            boundHost = host
            boundSessionId = cleanSession
            settled.clear()
            _state.value = SecretRequestsUiState(
                sessionId = cleanSession,
                lock = host?.let(::scopeLock),
            )
        }
        refresh()
    }

    fun onChange(change: SecretRequestChange) {
        if (change.sessionId != boundSessionId) return
        change.event?.let(::applyEvent)
        refresh()
    }

    private fun applyEvent(event: DeskRealtimeEvent.SessionSecretRequestUpdated) {
        if (event.status != SecretRequestStatus.PENDING) settled[event.requestId] = event.status
        _state.update { current ->
            val known = current.requests.any { it.requestId == event.requestId }
            val requests = if (known) {
                current.requests
            } else {
                current.requests + SecretRequest(
                    requestId = event.requestId,
                    sessionId = event.sessionId,
                    status = event.status,
                    createdAtEpochMs = event.timestampEpochMs,
                )
            }
            current.copy(requests = requests.withSettledStatus())
        }
    }

    fun refresh() {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val expected = generation
        refreshJob?.cancel()
        refreshJob = viewModelScope.launch {
            val result = repository.list(host, sessionId)
            if (generation != expected) return@launch
            result.onSuccess { requests ->
                _state.update {
                    it.copy(requests = requests.withSettledStatus(), lock = scopeLock(host), loadFailed = false)
                }
            }.onFailure { error ->
                val lock = lockFor(error, host)
                _state.update { it.copy(lock = lock ?: it.lock, loadFailed = lock == null) }
            }
        }
    }

    private fun answer(requestId: String, answer: SecretRequestAnswer) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val current = _state.value
        val request = current.requests.firstOrNull { it.requestId == requestId } ?: return
        if (!request.isPending || current.lock != null || requestId in current.answeringIds) return
        val expected = generation
        _state.update {
            it.copy(
                answeringIds = (it.answeringIds + requestId).toImmutableSet(),
                answerErrors = (it.answerErrors - requestId).toImmutableMap(),
            )
        }
        viewModelScope.launch {
            val result = repository.answer(host, sessionId, requestId, answer)
            if (generation != expected) return@launch
            val error = result.exceptionOrNull()
            val code = (error as? ParityFailureException)?.code.orEmpty()
            val outcome = result.getOrNull() ?: SETTLED_BY_CODE[code]
            if (outcome != null) settled[requestId] = outcome
            val lock = error?.let { lockFor(it, host) }
            _state.update {
                it.copy(
                    requests = it.requests.withSettledStatus(),
                    lock = lock ?: it.lock,
                    answeringIds = (it.answeringIds - requestId).toImmutableSet(),
                    answerErrors = if (error == null || lock != null) {
                        it.answerErrors
                    } else {
                        (it.answerErrors + (requestId to SecretRequestCopy.answerFailure(code))).toImmutableMap()
                    },
                )
            }
            refresh()
        }
    }

    private fun List<SecretRequest>.withSettledStatus(): ImmutableList<SecretRequest> = map { request ->
        settled[request.requestId]?.takeIf { request.isPending }?.let { request.copy(status = it) } ?: request
    }.toImmutableList()

    private fun scopeLock(host: HostProfile): SecretRequestLock? =
        SecretRequestLock.READ_ONLY.takeUnless { ParityPermissionPolicy.isWritable(host.scope) }

    private fun lockFor(error: Throwable, host: HostProfile): SecretRequestLock? {
        val failure = error as? ParityFailureException ?: return null
        return when {
            failure.httpStatus != 403 -> null
            scopeLock(host) != null -> SecretRequestLock.READ_ONLY
            failure.code == "owner_required" -> SecretRequestLock.TURNED_OFF
            else -> SecretRequestLock.OWNER_ONLY
        }
    }

    private companion object {
        val SETTLED_BY_CODE = mapOf(
            "agent_stopped" to SecretRequestStatus.CANCELLED,
            "expired" to SecretRequestStatus.TIMED_OUT,
        )
    }
}
