package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.EmptyProjectOutcome
import com.agentflow.mobile.domain.repository.EmptyProjectRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.launch

@Immutable
data class EmptyProjectUiState(
    val name: String = "",
    val busy: Boolean = false,
    val problem: EmptyProjectOutcome.Problem? = null,
    val createdId: String? = null,
) {
    val canCreate: Boolean
        get() = !busy && createdId == null && problem !is EmptyProjectOutcome.Unconfirmed && name.isNotBlank()
    val needsAttention: Boolean
        get() = busy || problem != null
}

@HiltViewModel
class EmptyProjectViewModel @Inject constructor(
    private val repository: EmptyProjectRepository,
) : ViewModel() {
    var state by mutableStateOf(EmptyProjectUiState())
        private set

    private var host: HostProfile? = null
    private var connection = 0L

    fun bind(next: HostProfile?) {
        val previous = host
        host = next
        if (previous?.id == next?.id && previous?.pairedAtEpochMs == next?.pairedAtEpochMs) return
        connection++
        state = EmptyProjectUiState()
    }

    fun edit(name: String) {
        if (state.busy || name == state.name) return
        state = EmptyProjectUiState(name = name)
    }

    fun create() {
        val target = host ?: return
        if (!state.canCreate) return
        val requested = connection
        val name = state.name
        state = EmptyProjectUiState(name = name, busy = true)
        viewModelScope.launch {
            val outcome = repository.create(target, name.trim())
            if (requested != connection) return@launch
            state = when (outcome) {
                is EmptyProjectOutcome.Created -> EmptyProjectUiState(name = name, createdId = outcome.id)
                is EmptyProjectOutcome.Problem -> EmptyProjectUiState(name = name, problem = outcome)
            }
        }
    }

    fun close() {
        if (!state.busy) state = EmptyProjectUiState()
    }
}
