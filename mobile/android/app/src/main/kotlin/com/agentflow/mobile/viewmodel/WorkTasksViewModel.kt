package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.WorkTask
import com.agentflow.mobile.core.model.WorkTaskBoard
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.WorkTaskRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@Immutable
data class WorkTasksUiState(
    val board: WorkTaskBoard? = null,
    val unreadPmAnswers: Int = 0,
    val resumingTaskId: String? = null,
    val error: String? = null,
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
    private var viewingPm = false
    private var seenPmAnswers: Int? = null
    private var loadJob: Job? = null
    private var eventsJob: Job? = null

    fun bind(host: HostProfile?, pmSessionId: String?, viewingPm: Boolean) {
        val next = if (host != null && pmSessionId != null) Binding(host, pmSessionId) else null
        this.viewingPm = viewingPm
        if (next == binding) {
            _state.value.board?.let(::show)
            return
        }
        binding = next
        seenPmAnswers = null
        loadJob?.cancel()
        eventsJob?.cancel()
        _state.value = WorkTasksUiState()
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

    fun refresh() {
        val current = binding ?: return
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            repository.load(current.host, current.pmSessionId)
                .onSuccess { board ->
                    if (binding != current) return@onSuccess
                    if (board == null) _state.value = WorkTasksUiState() else show(board)
                }
                .onFailure { error -> if (binding == current) _state.update { it.copy(error = error.message) } }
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
            if (failure == null) refresh() else _state.update { it.copy(error = failure.message) }
        }
    }

    private fun show(board: WorkTaskBoard) {
        val seen = if (viewingPm) board.pmAnswerCount else seenPmAnswers ?: board.pmAnswerCount
        seenPmAnswers = seen
        _state.update {
            it.copy(board = board, unreadPmAnswers = (board.pmAnswerCount - seen).coerceAtLeast(0), error = null)
        }
    }
}
