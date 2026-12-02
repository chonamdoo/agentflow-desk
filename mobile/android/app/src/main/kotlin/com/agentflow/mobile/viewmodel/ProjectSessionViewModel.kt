package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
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
    val attachments: ImmutableList<ChatAttachmentDraft> = persistentListOf(),
    val selectedModel: ChatModelOption? = null,
    val isLoading: Boolean = false,
    val isSending: Boolean = false,
    val sendingAttachmentCount: Int = 0,
    val liveProgressLabel: String? = null,
    val errorMessage: String? = null,
)

@HiltViewModel
class ProjectSessionViewModel internal constructor(
    private val repository: ProjectSessionRepository,
    private val realtimeRepository: DeskRealtimeRepository? = null,
    private val activePollIntervalMs: Long = ACTIVE_POLL_INTERVAL_MS,
    private val idlePollIntervalMs: Long = IDLE_POLL_INTERVAL_MS,
    private val maxActivePolls: Int = MAX_ACTIVE_POLLS,
) : ViewModel() {

    @Inject
    constructor(
        repository: ProjectSessionRepository,
        realtimeRepository: DeskRealtimeRepository,
    ) : this(
        repository = repository,
        realtimeRepository = realtimeRepository,
        activePollIntervalMs = ACTIVE_POLL_INTERVAL_MS,
        idlePollIntervalMs = IDLE_POLL_INTERVAL_MS,
        maxActivePolls = MAX_ACTIVE_POLLS,
    )

    private val mutableState = MutableStateFlow(ProjectSessionUiState())
    val state: StateFlow<ProjectSessionUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()

    private var loadJob: Job? = null
    private var pollJob: Job? = null
    private var realtimeJob: Job? = null
    private var visibleSessionId: String? = null
    private var nextSendId: Long = 0L
    private var activeSendId: Long? = null

    fun openSession(
        sessionId: String,
        projectName: String = "",
        cachedSession: ProjectSessionSummary? = null,
    ) {
        val current = mutableState.value
        val sameSession = current.sessionId == sessionId
        visibleSessionId = sessionId
        mutableState.value = if (sameSession) {
            current.copy(
                projectName = projectName.ifBlank { current.projectName },
                session = cachedSession ?: current.session,
                errorMessage = null,
            )
        } else {
            activeSendId = null
            pollJob?.cancel()
            pollJob = null
            realtimeJob?.cancel()
            realtimeJob = null
            ProjectSessionUiState(
                sessionId = sessionId,
                projectName = projectName,
                session = cachedSession,
                isLoading = true,
            )
        }
        ensureRealtime(sessionId)
        loadInternal(sessionId)
    }

    fun closeSession(sessionId: String? = null) {
        if (sessionId != null && visibleSessionId != sessionId && mutableState.value.sessionId != sessionId) return
        visibleSessionId = null
        loadJob?.cancel()
        loadJob = null
        pollJob?.cancel()
        pollJob = null
        realtimeJob?.cancel()
        realtimeJob = null
    }

    fun setVisible(sessionId: String, visible: Boolean) {
        if (!visible) {
            if (visibleSessionId == sessionId) {
                visibleSessionId = null
                loadJob?.cancel()
                loadJob = null
                pollJob?.cancel()
                pollJob = null
                realtimeJob?.cancel()
                realtimeJob = null
            }
        } else if (visibleSessionId != sessionId && mutableState.value.sessionId == sessionId) {
            visibleSessionId = sessionId
            ensureRealtime(sessionId)
            loadInternal(sessionId)
        }
    }

    private fun ensureRealtime(sessionId: String) {
        val rt = realtimeRepository ?: return
        if (realtimeJob?.isActive == true && visibleSessionId == sessionId) return
        realtimeJob?.cancel()
        realtimeJob = viewModelScope.launch {
            rt.observeEvents().collect { event ->
                if (visibleSessionId != sessionId || mutableState.value.sessionId != sessionId) return@collect
                when (event) {
                    is DeskRealtimeEvent.AgentTurnProgress -> {
                        if (event.sessionId == sessionId) {
                            val label = event.label.trim().takeIf { it.isNotEmpty() }
                            mutableState.value = mutableState.value.copy(
                                liveProgressLabel = label ?: mutableState.value.liveProgressLabel,
                            )
                            ensurePolling(sessionId, forceActive = true)
                        }
                    }
                    is DeskRealtimeEvent.AgentTurnTerminal -> {
                        if (event.sessionId == sessionId) {
                            mutableState.value = mutableState.value.copy(liveProgressLabel = null)
                            loadInternal(sessionId, forcePoll = false)
                        }
                    }
                    else -> Unit
                }
            }
        }
    }

    suspend fun loadModels(sessionId: String) = repository.loadModels(sessionId)

    fun selectModel(selection: ChatModelOption?) {
        mutableState.value = mutableState.value.copy(selectedModel = selection)
    }

    fun editInput(text: String) {
        mutableState.value = mutableState.value.copy(inputText = text, errorMessage = null)
    }

    fun addAttachment(attachment: ChatAttachmentDraft) {
        val current = mutableState.value
        if (current.attachments.size >= ChatAttachmentDraft.MAX_ATTACHMENTS) {
            mutableState.value = current.copy(errorMessage = "첨부 파일은 최대 ${ChatAttachmentDraft.MAX_ATTACHMENTS}개까지 보낼 수 있습니다.")
            return
        }
        val nextTotal = current.attachments.sumOf { it.sizeBytes } + attachment.sizeBytes
        if (nextTotal > ChatAttachmentDraft.MAX_TOTAL_BYTES) {
            mutableState.value = current.copy(errorMessage = "전체 첨부 용량은 최대 12MB까지 보낼 수 있습니다.")
            return
        }
        mutableState.value = current.copy(
            attachments = (current.attachments + attachment).toImmutableList(),
            errorMessage = null,
        )
    }

    fun removeAttachment(attachmentId: String) {
        val current = mutableState.value
        mutableState.value = current.copy(
            attachments = current.attachments.filterNot { it.id == attachmentId }.toImmutableList(),
            errorMessage = null,
        )
    }

    fun reportAttachmentError(message: String) {
        mutableState.value = mutableState.value.copy(errorMessage = message)
    }

    fun refresh() {
        val sid = mutableState.value.sessionId
        if (sid.isBlank()) return
        loadInternal(sid)
    }

    fun sendMessage() {
        val current = mutableState.value
        val sentSessionId = current.sessionId
        val sentText = current.inputText.trim()
        val sentAttachments = current.attachments
        if (sentSessionId.isBlank() || (sentText.isEmpty() && sentAttachments.isEmpty()) || current.isSending) return

        val sendId = ++nextSendId
        activeSendId = sendId
        mutableState.value = current.copy(
            isSending = true,
            sendingAttachmentCount = sentAttachments.size,
            errorMessage = null,
        )
        viewModelScope.launch {
            repository.sendMessage(sentSessionId, sentText, current.selectedModel, sentAttachments)
                .onSuccess {
                    val latest = mutableState.value
                    if (latest.sessionId == sentSessionId && activeSendId == sendId) {
                        activeSendId = null
                        val shouldClearInput = latest.inputText.trim() == sentText
                        val sentIds = sentAttachments.mapTo(mutableSetOf()) { it.id }
                        mutableState.value = latest.copy(
                            inputText = if (shouldClearInput) "" else latest.inputText,
                            attachments = latest.attachments.filterNot { it.id in sentIds }.toImmutableList(),
                            isSending = false,
                            sendingAttachmentCount = 0,
                            errorMessage = null,
                        )
                        if (visibleSessionId == sentSessionId) {
                            loadInternal(sentSessionId, forcePoll = true)
                        }
                    }
                }
                .onFailure { error ->
                    val latest = mutableState.value
                    if (latest.sessionId == sentSessionId && activeSendId == sendId) {
                        activeSendId = null
                        val msg = error.message ?: "메시지를 보내지 못했습니다"
                        mutableState.value = latest.copy(
                            isSending = false,
                            sendingAttachmentCount = 0,
                            errorMessage = msg,
                        )
                        effectChannel.trySend(msg)
                    }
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
                    if (mutableState.value.sessionId != sessionId || visibleSessionId != sessionId) return@onSuccess
                    applyLoadedDetail(detail)
                    ensurePolling(sessionId, forceActive = forcePoll || detail.session.isActiveTurn)
                }
                .onFailure { error ->
                    if (mutableState.value.sessionId != sessionId || visibleSessionId != sessionId) return@onFailure
                    mutableState.value = mutableState.value.copy(
                        isLoading = false,
                        errorMessage = error.message ?: "대화를 불러오지 못했습니다",
                    )
                    ensurePolling(sessionId, forceActive = forcePoll)
                }
        }
    }

    private fun applyLoadedDetail(detail: ProjectSessionDetail) {
        val current = mutableState.value
        val resolvedTitle = detail.session.title.ifBlank {
            current.session?.title ?: "프로젝트 대화"
        }
        val sameAfRun = !current.session?.afRun.isNullOrBlank() && current.session?.afRun == detail.session.afRun
        val resolvedCardState = if (detail.hasResolvedCardState || detail.session.linkedCardState != null) {
            detail.session.linkedCardState
        } else if (sameAfRun) {
            current.session?.linkedCardState
        } else {
            null
        }
        val mergedSession = detail.session.copy(
            title = resolvedTitle,
            linkedCardState = resolvedCardState,
        )
        mutableState.value = current.copy(
            session = mergedSession,
            messages = detail.messages,
            isLoading = false,
            liveProgressLabel = if (mergedSession.isActiveTurn) current.liveProgressLabel else null,
            errorMessage = null,
        )
    }

    private fun ensurePolling(sessionId: String, forceActive: Boolean = false) {
        if (visibleSessionId != sessionId || mutableState.value.sessionId != sessionId) return
        if (pollJob?.isActive == true) {
            if (!forceActive) return
            pollJob?.cancel()
        }
        lateinit var launchedJob: Job
        launchedJob = viewModelScope.launch {
            var activePolls = 0
            var expectActive = forceActive
            try {
                while (isActive && visibleSessionId == sessionId && mutableState.value.sessionId == sessionId) {
                    val isTurnActive = expectActive || (mutableState.value.session?.isActiveTurn == true)
                    val nextDelayMs = if (isTurnActive && activePolls < maxActivePolls) {
                        activePolls += 1
                        activePollIntervalMs
                    } else {
                        if (!isTurnActive) {
                            activePolls = 0
                        }
                        idlePollIntervalMs
                    }
                    delay(nextDelayMs)
                    if (!isActive || visibleSessionId != sessionId || mutableState.value.sessionId != sessionId) break
                    val result = repository.loadSession(sessionId)
                    if (visibleSessionId != sessionId || mutableState.value.sessionId != sessionId) break
                    result.onSuccess { detail ->
                        expectActive = false
                        applyLoadedDetail(detail)
                        if (!detail.session.isActiveTurn) {
                            activePolls = 0
                        }
                    }
                }
            } finally {
                if (pollJob === launchedJob) {
                    pollJob = null
                }
            }
        }
        pollJob = launchedJob
    }

    override fun onCleared() {
        visibleSessionId = null
        loadJob?.cancel()
        pollJob?.cancel()
        realtimeJob?.cancel()
        super.onCleared()
    }

    private companion object {
        const val ACTIVE_POLL_INTERVAL_MS = 2_000L
        const val IDLE_POLL_INTERVAL_MS = 5_000L
        const val MAX_ACTIVE_POLLS = 310
    }
}
