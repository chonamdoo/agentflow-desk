package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

@Immutable
data class ProjectSessionUiState(
    val sessionId: String = "",
    val projectName: String = "",
    val session: ProjectSessionSummary? = null,
    val messages: ImmutableList<ProjectSessionMessage> = persistentListOf(),
    val inputText: String = "",
    val isLoading: Boolean = false,
    val isSending: Boolean = false,
    val errorMessage: String? = null,
)

@HiltViewModel
class ProjectSessionViewModel @Inject constructor(
    private val repository: ProjectSessionRepository,
) : ViewModel() {

    private val mutableState = MutableStateFlow(ProjectSessionUiState())
    val state: StateFlow<ProjectSessionUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()

    private var loadJob: Job? = null
    private var pollJob: Job? = null

    fun openSession(
        sessionId: String,
        projectName: String = "",
        cachedSession: ProjectSessionSummary? = null,
    ) {
        val current = mutableState.value
        val sameSession = current.sessionId == sessionId
        mutableState.value = if (sameSession) {
            current.copy(
                projectName = projectName.ifBlank { current.projectName },
                session = cachedSession ?: current.session,
                errorMessage = null,
            )
        } else {
            ProjectSessionUiState(
                sessionId = sessionId,
                projectName = projectName,
                session = cachedSession,
                isLoading = true,
            )
        }
        loadInternal(sessionId)
    }

    fun editInput(text: String) {
        mutableState.value = mutableState.value.copy(inputText = text)
    }

    fun refresh() {
        val sid = mutableState.value.sessionId
        if (sid.isBlank()) return
        loadInternal(sid)
    }

    fun sendMessage() {
        val current = mutableState.value
        val sid = current.sessionId
        val trimmed = current.inputText.trim()
        if (sid.isBlank() || trimmed.isEmpty() || current.isSending) return

        mutableState.value = current.copy(isSending = true, errorMessage = null)
        viewModelScope.launch {
            repository.sendMessage(sid, trimmed)
                .onSuccess {
                    mutableState.value = mutableState.value.copy(
                        inputText = "",
                        isSending = false,
                        errorMessage = null,
                    )
                    loadInternal(sid, forcePoll = true)
                }
                .onFailure { error ->
                    val msg = error.message ?: "메시지를 보내지 못했습니다"
                    mutableState.value = mutableState.value.copy(
                        isSending = false,
                        errorMessage = msg,
                    )
                    effectChannel.trySend(msg)
                }
        }
    }

    private fun loadInternal(sessionId: String, forcePoll: Boolean = false) {
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            if (mutableState.value.messages.isEmpty()) {
                mutableState.value = mutableState.value.copy(isLoading = true, errorMessage = null)
            }
            repository.loadSession(sessionId)
                .onSuccess { detail ->
                    if (mutableState.value.sessionId != sessionId) return@onSuccess
                    applyLoadedDetail(detail)
                    if (forcePoll || detail.session.isActiveTurn) {
                        ensurePolling(sessionId)
                    } else {
                        pollJob?.cancel()
                        pollJob = null
                    }
                }
                .onFailure { error ->
                    if (mutableState.value.sessionId != sessionId) return@onFailure
                    mutableState.value = mutableState.value.copy(
                        isLoading = false,
                        errorMessage = error.message ?: "대화를 불러오지 못했습니다",
                    )
                }
        }
    }

    private fun applyLoadedDetail(detail: ProjectSessionDetail) {
        val current = mutableState.value
        val resolvedTitle = detail.session.title.ifBlank {
            current.session?.title ?: "프로젝트 대화"
        }
        val mergedSession = detail.session.copy(title = resolvedTitle)
        mutableState.value = current.copy(
            session = mergedSession,
            messages = detail.messages,
            isLoading = false,
            errorMessage = null,
        )
    }

    private fun ensurePolling(sessionId: String) {
        if (pollJob?.isActive == true) return
        pollJob = viewModelScope.launch {
            var activePolls = 0
            while (isActive && mutableState.value.sessionId == sessionId && activePolls < MAX_ACTIVE_POLLS) {
                delay(POLL_INTERVAL_MS)
                activePolls += 1
                val result = repository.loadSession(sessionId)
                if (mutableState.value.sessionId != sessionId) break
                result.onSuccess { detail ->
                    applyLoadedDetail(detail)
                    if (!detail.session.isActiveTurn) {
                        pollJob?.cancel()
                        pollJob = null
                        return@launch
                    }
                }
            }
            pollJob = null
        }
    }

    override fun onCleared() {
        loadJob?.cancel()
        pollJob?.cancel()
        super.onCleared()
    }

    private companion object {
        const val POLL_INTERVAL_MS = 2_000L
        const val MAX_ACTIVE_POLLS = 90
    }
}
