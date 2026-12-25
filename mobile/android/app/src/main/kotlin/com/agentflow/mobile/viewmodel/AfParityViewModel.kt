package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.ProjectAddReceipt
import com.agentflow.mobile.core.model.ReviewFloorOutcome
import com.agentflow.mobile.core.model.ReviewFloorValue
import com.agentflow.mobile.domain.repository.AfParityRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@Immutable
data class AfParityUiState(
    val hostId: String? = null,
    val writable: Boolean = false,
    val settingFloor: Boolean = false,
    val floorError: String? = null,
    val floorSavedMessage: String? = null,
    val addingProject: Boolean = false,
    val addProjectError: String? = null,
    val lastAddedProject: ProjectAddReceipt? = null,
)

@HiltViewModel
class AfParityViewModel @Inject constructor(
    private val repository: AfParityRepository,
) : ViewModel() {
    private val _state = MutableStateFlow(AfParityUiState())
    val state: StateFlow<AfParityUiState> = _state.asStateFlow()

    private var boundHost: HostProfile? = null
    private var generation: Long = 0L

    fun bind(host: HostProfile?) {
        if (boundHost == host) return
        generation++
        boundHost = host
        _state.value = AfParityUiState(
            hostId = host?.id,
            writable = host != null && ParityPermissionPolicy.isWritable(host.scope),
        )
    }

    fun clearFloorStatus() {
        _state.update { it.copy(floorError = null, floorSavedMessage = null) }
    }

    fun clearAddProjectStatus() {
        _state.update { it.copy(addProjectError = null, lastAddedProject = null) }
    }

    fun setReviewFloor(
        projectId: String,
        floor: ReviewFloorValue,
        confirm: Boolean,
        onSaved: (() -> Unit)? = null,
    ) {
        val host = boundHost ?: return
        if (!_state.value.writable || _state.value.settingFloor) return
        val expectedGen = generation
        _state.update { it.copy(settingFloor = true, floorError = null, floorSavedMessage = null) }
        viewModelScope.launch {
            try {
                repository.setReviewFloor(host, projectId, floor, confirm).onSuccess { outcome ->
                    if (generation != expectedGen || boundHost != host) return@onSuccess
                    when (outcome) {
                        is ReviewFloorOutcome.Saved -> {
                            _state.update {
                                it.copy(
                                    floorSavedMessage = "검토 하한을 ${floor.labelKo}로 변경했습니다.",
                                    floorError = null,
                                )
                            }
                            onSaved?.invoke()
                        }
                        is ReviewFloorOutcome.Rejected -> {
                            _state.update {
                                it.copy(floorError = "${outcome.message} (${outcome.code})")
                            }
                        }
                    }
                }.onFailure { err ->
                    if (generation == expectedGen && boundHost == host) {
                        _state.update { it.copy(floorError = err.message) }
                    }
                }
            } finally {
                if (generation == expectedGen && boundHost == host) {
                    _state.update { it.copy(settingFloor = false) }
                }
            }
        }
    }

    fun addProject(path: String, onVerified: ((ProjectAddReceipt) -> Unit)? = null) {
        val host = boundHost ?: return
        if (!_state.value.writable || _state.value.addingProject) return
        val expectedGen = generation
        _state.update { it.copy(addingProject = true, addProjectError = null, lastAddedProject = null) }
        viewModelScope.launch {
            try {
                repository.addProject(host, path).onSuccess { receipt ->
                    if (generation == expectedGen && boundHost == host) {
                        _state.update {
                            it.copy(lastAddedProject = receipt, addProjectError = null)
                        }
                        onVerified?.invoke(receipt)
                    }
                }.onFailure { err ->
                    if (generation == expectedGen && boundHost == host) {
                        _state.update { it.copy(addProjectError = err.message) }
                    }
                }
            } finally {
                if (generation == expectedGen && boundHost == host) {
                    _state.update { it.copy(addingProject = false) }
                }
            }
        }
    }

    suspend fun projectNamesAwait(): Result<Map<String, String>> {
        val host = boundHost ?: return Result.failure(IllegalStateException("연결된 호스트가 없습니다."))
        return repository.projectNames(host)
    }

    suspend fun addProjectAwait(path: String): Result<String> {
        val host = boundHost ?: return Result.failure(IllegalStateException("연결된 호스트가 없습니다."))
        if (!_state.value.writable) return Result.failure(IllegalStateException("읽기 전용 연결입니다."))
        if (_state.value.addingProject) return Result.failure(IllegalStateException("이전 요청을 처리 중입니다."))
        val expectedGen = generation
        _state.update { it.copy(addingProject = true, addProjectError = null, lastAddedProject = null) }
        return try {
            repository.addProject(host, path).fold(
                onSuccess = { receipt ->
                    if (generation == expectedGen && boundHost == host) {
                        _state.update { it.copy(lastAddedProject = receipt, addProjectError = null) }
                    }
                    Result.success(receipt.projectId)
                },
                onFailure = { err ->
                    if (generation == expectedGen && boundHost == host) {
                        _state.update { it.copy(addProjectError = err.message) }
                    }
                    Result.failure(err)
                },
            )
        } finally {
            if (generation == expectedGen && boundHost == host) {
                _state.update { it.copy(addingProject = false) }
            }
        }
    }
}
