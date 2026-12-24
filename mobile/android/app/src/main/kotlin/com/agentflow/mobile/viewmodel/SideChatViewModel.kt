package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.lastSent
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SideChatRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@Immutable
data class SideChatUiState(
    val parentSessionId: String? = null,
    val isOpen: Boolean = false,
    val sessionId: String? = null,
    val messages: ImmutableList<ProjectSessionMessage> = persistentListOf(),
    val input: String = "",
    val isLoading: Boolean = false,
    val isSending: Boolean = false,
    val isAnswering: Boolean = false,
    val error: String? = null,
    val canReload: Boolean = false,
) {
    val canAsk: Boolean
        get() = !isLoading && !isSending && !isAnswering && input.isNotBlank() &&
            input.trim().let { it.codePointCount(0, it.length) } <= MAX_QUESTION_CHARS

    val isTooLong: Boolean
        get() = input.trim().let { it.codePointCount(0, it.length) } > MAX_QUESTION_CHARS

    companion object {
        const val MAX_QUESTION_CHARS = 16_000
    }
}

@HiltViewModel
class SideChatViewModel @Inject constructor(
    private val sideChats: SideChatRepository,
    private val sessions: ProjectSessionRepository,
    private val sessionExpiry: SessionExpiry,
) : ViewModel() {
    private data class Binding(val host: HostProfile, val parentSessionId: String)

    private val _state = MutableStateFlow(SideChatUiState())
    val state: StateFlow<SideChatUiState> = _state.asStateFlow()

    private var binding: Binding? = null
    private var watchJob: Job? = null

    fun bind(host: HostProfile?, parentSessionId: String?) {
        val next = if (host != null && parentSessionId != null) Binding(host, parentSessionId) else null
        if (next == binding) return
        binding = next
        watchJob?.cancel()
        _state.value = SideChatUiState(next?.parentSessionId)
    }

    fun open() {
        if (binding == null) return
        _state.update { it.copy(isOpen = true) }
        watch()
    }

    fun close() {
        watchJob?.cancel()
        _state.update { it.copy(isOpen = false) }
    }

    fun edit(text: String) = _state.update { it.copy(input = text) }

    fun show(sessionId: String?) {
        if (_state.value.isSending) return
        watchJob?.cancel()
        _state.update {
            SideChatUiState(it.parentSessionId, isOpen = it.isOpen, sessionId = sessionId, input = it.input, isLoading = sessionId != null)
        }
        watch()
    }

    fun reload() {
        _state.update { it.copy(isLoading = it.sessionId != null, error = null, canReload = false) }
        watch()
    }

    fun ask(onStarted: () -> Unit) {
        val current = binding ?: return
        val asked = _state.value
        if (!asked.canAsk) return
        watchJob?.cancel()
        _state.update { it.copy(isSending = true, error = null, canReload = false) }
        viewModelScope.launch {
            val question = asked.input.trim()
            val result = asked.sessionId?.let { id -> sessions.sendMessage(id, question).map { id } }
                ?: sideChats.start(current.host, current.parentSessionId, question)
            if (binding !== current) return@launch
            result
                .onSuccess { id ->
                    _state.update {
                        it.copy(
                            sessionId = id,
                            isSending = false,
                            isAnswering = true,
                            input = if (it.input == asked.input) "" else it.input,
                        )
                    }
                    if (asked.sessionId == null) onStarted()
                    watch()
                }
                .onFailure { error ->
                    expireRevoked(current.host, error)
                    _state.update { it.copy(isSending = false, error = error.message ?: "질문을 보내지 못했어요.") }
                }
        }
    }

    private fun watch() {
        watchJob?.cancel()
        val opened = _state.value
        val sessionId = opened.sessionId ?: return
        val host = binding?.host ?: return
        if (!opened.isOpen || opened.isSending) return
        watchJob = viewModelScope.launch {
            var unanswered = 0
            while (true) {
                val detail = sessions.loadSession(sessionId).getOrElse { error ->
                    expireRevoked(host, error)
                    _state.update {
                        it.copy(isLoading = false, isAnswering = false, error = error.message ?: "대화를 불러오지 못했어요.", canReload = true)
                    }
                    return@launch
                }
                val active = detail.session.isActiveTurn
                val waiting = detail.messages.lastSent?.role == BotChatRole.USER
                unanswered = if (!active && waiting) unanswered + 1 else 0
                val gaveUp = unanswered > UNANSWERED_LIMIT
                val answering = active || (waiting && !gaveUp)
                _state.update {
                    it.copy(
                        messages = detail.messages,
                        isLoading = false,
                        isAnswering = answering,
                        error = if (gaveUp) "아직 답을 받지 못했어요." else null,
                        canReload = gaveUp,
                    )
                }
                if (!answering) return@launch
                delay(POLL_INTERVAL_MS)
            }
        }
    }

    private fun expireRevoked(host: HostProfile, error: Throwable) {
        if (error is UnauthorizedSessionException) sessionExpiry.expire(host)
    }

    private companion object {
        const val POLL_INTERVAL_MS = 1_500L
        const val UNANSWERED_LIMIT = 5
    }
}
