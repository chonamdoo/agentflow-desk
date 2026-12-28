package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.EmptyProjectOutcome
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.ProjectAddReceipt
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ReviewFloorOutcome
import com.agentflow.mobile.core.model.ReviewFloorValue
import com.agentflow.mobile.domain.repository.AfParityRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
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
    val lastEmptyProjectConflict: EmptyProjectOutcome.AlreadyExists? = null,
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
        _state.update {
            it.copy(addProjectError = null, lastAddedProject = null, lastEmptyProjectConflict = null)
        }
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
        _state.update {
            it.copy(
                addingProject = true,
                addProjectError = null,
                lastAddedProject = null,
                lastEmptyProjectConflict = null,
            )
        }
        viewModelScope.launch {
            try {
                repository.addProject(host, path).onSuccess { receipt ->
                    if (generation == expectedGen && boundHost == host) {
                        _state.update {
                            it.copy(
                                lastAddedProject = receipt,
                                addProjectError = null,
                                lastEmptyProjectConflict = null,
                            )
                        }
                        onVerified?.invoke(receipt)
                    }
                }.onFailure { err ->
                    if (generation == expectedGen && boundHost == host) {
                        _state.update {
                            it.copy(addProjectError = err.message, lastEmptyProjectConflict = null)
                        }
                    }
                }
            } finally {
                if (generation == expectedGen && boundHost == host) {
                    _state.update { it.copy(addingProject = false) }
                }
            }
        }
    }

    suspend fun addProjectAwait(path: String): Result<String> {
        val host = boundHost ?: return Result.failure(IllegalStateException("연결된 호스트가 없습니다."))
        if (!_state.value.writable) return Result.failure(IllegalStateException("읽기 전용 연결입니다."))
        if (_state.value.addingProject) return Result.failure(IllegalStateException("이전 요청을 처리 중입니다."))
        val expectedGen = generation
        _state.update {
            it.copy(
                addingProject = true,
                addProjectError = null,
                lastAddedProject = null,
                lastEmptyProjectConflict = null,
            )
        }
        return try {
            repository.addProject(host, path).fold(
                onSuccess = { receipt ->
                    if (generation == expectedGen && boundHost == host) {
                        _state.update {
                            it.copy(
                                lastAddedProject = receipt,
                                addProjectError = null,
                                lastEmptyProjectConflict = null,
                            )
                        }
                    }
                    Result.success(receipt.projectId)
                },
                onFailure = { err ->
                    if (generation == expectedGen && boundHost == host) {
                        _state.update {
                            it.copy(addProjectError = err.message, lastEmptyProjectConflict = null)
                        }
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

    suspend fun createEmptyProjectAwait(
        name: String,
        parentDir: String? = null,
        projectMode: ProjectMode? = null,
    ): Result<EmptyProjectOutcome> {
        val host = boundHost ?: return Result.failure(IllegalStateException("연결된 호스트가 없습니다."))
        if (!_state.value.writable) return Result.failure(IllegalStateException("읽기 전용 연결입니다."))
        if (_state.value.addingProject) return Result.failure(IllegalStateException("이전 요청을 처리 중입니다."))
        val expectedGen = generation
        _state.update {
            it.copy(
                addingProject = true,
                addProjectError = null,
                lastAddedProject = null,
                lastEmptyProjectConflict = null,
            )
        }
        return try {
            repository.createEmptyProject(host, name, parentDir, projectMode).fold(
                onSuccess = { outcome ->
                    if (generation != expectedGen || boundHost != host) {
                        return@fold Result.failure(
                            ParityFailureException("host_changed", "연결된 기기가 바뀌었습니다."),
                        )
                    }
                    when (outcome) {
                        is EmptyProjectOutcome.Created -> _state.update {
                            it.copy(
                                lastAddedProject = outcome.receipt,
                                addProjectError = null,
                                lastEmptyProjectConflict = null,
                            )
                        }
                        is EmptyProjectOutcome.AlreadyExists -> _state.update {
                            it.copy(
                                lastAddedProject = null,
                                addProjectError = outcome.message,
                                lastEmptyProjectConflict = outcome,
                            )
                        }
                    }
                    Result.success(outcome)
                },
                onFailure = { err ->
                    if (generation == expectedGen && boundHost == host) {
                        _state.update {
                            it.copy(addProjectError = err.message, lastEmptyProjectConflict = null)
                        }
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
