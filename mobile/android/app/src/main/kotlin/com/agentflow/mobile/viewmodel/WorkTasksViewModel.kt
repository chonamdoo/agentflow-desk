package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.WorkPlan
import com.agentflow.mobile.core.model.WorkTask
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskBoard
import com.agentflow.mobile.core.model.WorkTaskDetail
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.WorkTaskRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@Immutable
data class WorkTasksUiState(
    val pmSessionId: String? = null,
    val board: WorkTaskBoard? = null,
    val unreadPmAnswers: Int = 0,
    val resumingTaskId: String? = null,
    val error: String? = null,
    val loadError: String? = null,
    val refused: Boolean = false,
    val detail: WorkTaskDetail? = null,
    val detailError: String? = null,
    val answeringRequestId: String? = null,
    val answeredRequestId: String? = null,
    val answerError: String? = null,
    val plans: ImmutableList<WorkPlan> = persistentListOf(),
)

@HiltViewModel
class WorkTasksViewModel @Inject constructor(
    private val repository: WorkTaskRepository,
    private val realtime: DeskRealtimeRepository,
) : ViewModel() {
    private data class Binding(val host: HostProfile, val pmSessionId: String)

    private val _state = MutableStateFlow(WorkTasksUiState())
    val state: StateFlow<WorkTasksUiState> = _state.asStateFlow()

    private var binding: Binding? = null
    private var viewingSessionId: String? = null
    private var seenPmAnswers: Int? = null
    private var loadJob: Job? = null
    private var eventsJob: Job? = null
    private var detailJob: Job? = null
    private var plansJob: Job? = null
    private var detailKey: Pair<String, String?>? = null
    private var plansRevision: String? = null

    suspend fun readBoard(host: HostProfile, sessionId: String): Result<WorkTaskBoard?> = repository.load(host, sessionId)

    fun bind(host: HostProfile?, pmSessionId: String?, viewingSessionId: String) {
        val next = if (host != null && pmSessionId != null) Binding(host, pmSessionId) else null
        this.viewingSessionId = viewingSessionId
        if (next == binding) {
            _state.value.board?.let { show(it, null) }
            return
        }
        binding = next
        seenPmAnswers = null
        loadJob?.cancel()
        eventsJob?.cancel()
        forgetDetails()
        _state.value = WorkTasksUiState(next?.pmSessionId)
        if (next == null) return
        eventsJob = viewModelScope.launch {
            realtime.observeEvents().collect { event ->
                when (event) {
                    is DeskRealtimeEvent.WorkTasksUpdated ->
                        if (event.sessionId == next.pmSessionId && (event.revision == null || event.revision != _state.value.board?.revision)) {
                            refresh()
                        }
                    is DeskRealtimeEvent.Reconnected -> refresh()
                    else -> Unit
                }
            }
        }
        refresh()
    }

    fun refresh() = load(null)

    private fun load(notice: String?) {
        val current = binding ?: return
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            repository.load(current.host, current.pmSessionId)
                .onSuccess { board ->
                    if (binding != current) return@onSuccess
                    if (board == null) {
                        forgetDetails()
                        _state.value = WorkTasksUiState(current.pmSessionId)
                    } else {
                        _state.update { it.copy(loadError = null) }
                        show(board, notice)
                    }
                }
                .onFailure { error ->
                    if (binding != current) return@onFailure
                    val status = (error as? ParityFailureException)?.httpStatus
                    if (status == 403) {
                        forgetDetails()
                        _state.value = WorkTasksUiState(current.pmSessionId, refused = true)
                    } else {
                        _state.update { it.copy(loadError = error.message) }
                    }
                }
        }
    }

    fun resume(task: WorkTask) {
        val current = binding ?: return
        if (!task.canResume || _state.value.resumingTaskId != null) return
        _state.update { it.copy(resumingTaskId = task.id, error = null) }
        viewModelScope.launch {
            val failure = repository.resume(current.host, current.pmSessionId, task.id).exceptionOrNull()
            if (binding != current) return@launch
            _state.update { it.copy(resumingTaskId = null) }
            if (failure == null || (failure as? ParityFailureException)?.httpStatus in SETTLED_STATUSES) {
                load(failure?.message)
            } else {
                _state.update { it.copy(error = failure.message) }
            }
        }
    }

    fun reloadDetail() {
        detailKey = null
        _state.value.board?.let(::loadDetail)
    }

    fun answer(task: WorkTask, requestId: String, answer: WorkTaskAnswer, onSettled: () -> Unit) {
        val current = binding ?: return
        val taskSessionId = task.sessionId ?: return
        if (_state.value.answeringRequestId != null || _state.value.answeredRequestId == requestId) return
        _state.update { it.copy(answeringRequestId = requestId, answerError = null) }
        viewModelScope.launch {
            val failure = repository.answer(current.host, taskSessionId, requestId, answer).exceptionOrNull()
            if (binding != current) return@launch
            _state.update {
                it.copy(
                    answeringRequestId = null,
                    answeredRequestId = if (failure == null) requestId else it.answeredRequestId,
                    answerError = failure?.message,
                )
            }
            if (failure == null || (failure as? ParityFailureException)?.httpStatus in SETTLED_STATUSES) {
                refresh()
                onSettled()
            }
        }
    }

    private fun forgetDetails() {
        detailJob?.cancel()
        plansJob?.cancel()
        detailKey = null
        plansRevision = null
    }

    private fun loadDetail(board: WorkTaskBoard) {
        val current = binding ?: return
        val task = board.tasks.firstOrNull { it.sessionId != null && it.sessionId == viewingSessionId }
            ?.takeIf { it.request != null || it.status == WorkTaskStatus.DONE }
        val key = task?.let { it.id to it.request?.id }
        if (key == detailKey) return
        detailJob?.cancel()
        detailKey = key
        _state.update { it.copy(detail = null, detailError = null, answerError = null) }
        if (task == null) return
        detailJob = viewModelScope.launch {
            repository.detail(current.host, current.pmSessionId, task.id)
                .onSuccess { detail -> if (detailKey == key && binding == current) _state.update { it.copy(detail = detail) } }
                .onFailure { error -> if (detailKey == key && binding == current) _state.update { it.copy(detailError = error.message) } }
        }
    }

    private fun loadPlans(board: WorkTaskBoard) {
        val current = binding ?: return
        val batches = board.planned.mapNotNull { it.batchId }.toSet()
        if (batches.isEmpty()) {
            plansJob?.cancel()
            plansRevision = null
            _state.update { it.copy(plans = persistentListOf()) }
            return
        }
        if (plansRevision == board.revision) return
        plansJob?.cancel()
        plansRevision = board.revision
        plansJob = viewModelScope.launch {
            val plans = repository.plans(current.host, board.projectId).getOrDefault(emptyList()).filter { it.batchId in batches }
            if (binding == current && plansRevision == board.revision) _state.update { it.copy(plans = plans.toImmutableList()) }
        }
    }

    private fun show(board: WorkTaskBoard, notice: String?) {
        val seen = if (viewingSessionId == board.sessionId) board.pmAnswerCount else seenPmAnswers ?: board.pmAnswerCount
        seenPmAnswers = seen
        _state.update {
            it.copy(board = board, unreadPmAnswers = (board.pmAnswerCount - seen).coerceAtLeast(0), error = notice, refused = false)
        }
        loadDetail(board)
        loadPlans(board)
    }

    private companion object {
        val SETTLED_STATUSES = setOf(404, 409)
    }
}
