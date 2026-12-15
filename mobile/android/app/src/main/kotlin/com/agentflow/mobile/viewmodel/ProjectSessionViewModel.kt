package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.CreateSessionWorkItemRequest
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemConflictException
import com.agentflow.mobile.core.model.SessionWorkItemHistoryEntry
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.SessionWorkItemsSnapshot
import com.agentflow.mobile.core.model.TransitionSessionWorkItemRequest
import com.agentflow.mobile.domain.mvi.ComposerDraftSnapshot
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SessionWorkItemsRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import dagger.hilt.android.lifecycle.HiltViewModel
import java.io.IOException
import java.security.MessageDigest
import java.util.UUID
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CancellationException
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
data class SessionWorkItemsUiState(
    val items: ImmutableList<SessionWorkItem> = persistentListOf(),
    val history: ImmutableList<SessionWorkItemHistoryEntry> = persistentListOf(),
    val completionAuthority: String = SessionWorkItemsSnapshot.DEFAULT_COMPLETION_AUTHORITY,
    val isRunDoneTruth: Boolean = false,
    val isLoading: Boolean = false,
    val isMutating: Boolean = false,
    val showHistory: Boolean = false,
    val isLoadingHistory: Boolean = false,
    val historyFilterItemId: String? = null,
    val noticeMessage: String? = null,
    val errorMessage: String? = null,
    val isLoadedOnce: Boolean = false,
    val createSuccessSeq: Long = 0L,
    val transitionSuccessSeq: Long = 0L,
    val lastTransitionedItemId: String? = null,
)

@Immutable
data class SessionWorkItemsActions(
    val onRefresh: () -> Unit = {},
    val onCreateItem: (title: String, assignee: String?, constraint: String?) -> Unit = { _, _, _ -> },
    val onTransitionItem: (itemId: String, targetStatus: SessionWorkItemStatus, evidenceRef: String?) -> Unit = { _, _, _ -> },
    val onToggleHistory: (itemId: String?) -> Unit = {},
    val onDismissNotice: () -> Unit = {},
)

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
    val isInterrupting: Boolean = false,
    val sendingAttachmentCount: Int = 0,
    val liveProgressLabel: String? = null,
    val turnStartedAtEpochMs: Long? = null,
    val scrollToLatestSignal: Int = 0,
    val errorMessage: String? = null,
    val isConnectionLost: Boolean = false,
    val submittedChoiceMessageId: String? = null,
    val workItems: SessionWorkItemsUiState = SessionWorkItemsUiState(),
) {
    val canSubmitChoice: Boolean
        get() = !isSending &&
            messages.lastOrNull()?.messageId != submittedChoiceMessageId &&
            session?.isActiveTurn != true &&
            session?.isArchived != true &&
            liveProgressLabel.isNullOrBlank() &&
            messages.lastOrNull()?.role == BotChatRole.ASSISTANT
}

@HiltViewModel
class ProjectSessionViewModel internal constructor(
    private val repository: ProjectSessionRepository,
    private val realtimeRepository: DeskRealtimeRepository? = null,
    private val workItemsRepository: SessionWorkItemsRepository? = null,
    private val hostRepository: HostConnectionRepository? = null,
    private val sessionExpiry: SessionExpiry? = null,
    private val activePollIntervalMs: Long = ACTIVE_POLL_INTERVAL_MS,
    private val idlePollIntervalMs: Long = IDLE_POLL_INTERVAL_MS,
    private val maxActivePolls: Int = MAX_ACTIVE_POLLS,
    private val clockMs: () -> Long = System::currentTimeMillis,
) : ViewModel() {

    @Inject
    constructor(
        repository: ProjectSessionRepository,
        realtimeRepository: DeskRealtimeRepository,
        workItemsRepository: SessionWorkItemsRepository,
        hostRepository: HostConnectionRepository,
        sessionExpiry: SessionExpiry,
    ) : this(
        repository = repository,
        realtimeRepository = realtimeRepository,
        workItemsRepository = workItemsRepository,
        hostRepository = hostRepository,
        sessionExpiry = sessionExpiry,
        activePollIntervalMs = ACTIVE_POLL_INTERVAL_MS,
        idlePollIntervalMs = IDLE_POLL_INTERVAL_MS,
        maxActivePolls = MAX_ACTIVE_POLLS,
        clockMs = System::currentTimeMillis,
    )

    private enum class LoadOutcome {
        APPLIED,
        SUPERSEDED,
        FAILED,
    }

    private val mutableState = MutableStateFlow(ProjectSessionUiState())
    val state: StateFlow<ProjectSessionUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()

    private data class PendingSend(
        val sessionId: String,
        val submittedText: String,
        val submittedAttachmentIds: Set<String>,
        val preservesDraft: Boolean,
    )

    private data class PendingCreateFingerprint(
        val sessionId: String,
        val title: String,
        val assignee: String?,
        val verbatimConstraint: String?,
    )

    private var loadJob: Job? = null
    private var pollJob: Job? = null
    private var pollJobIsActiveMode: Boolean = false
    private var expectActivePollsRemaining: Int = 0
    private var realtimeJob: Job? = null
    private var workItemsJob: Job? = null
    private var workItemsMutationJob: Job? = null
    private var workItemsHistoryJob: Job? = null
    private var workItemsGeneration: Long = 0L
    private var workItemsHistoryGeneration: Long = 0L
    private var workItemsSessionEpoch: Long = 0L
    private var pendingCreateFingerprint: PendingCreateFingerprint? = null
    private var pendingCreateIdempotencyKey: String? = null
    private var visibleSessionId: String? = null

    val workItemsActions: SessionWorkItemsActions = SessionWorkItemsActions(
        onRefresh = ::refreshWorkItems,
        onCreateItem = ::createWorkItem,
        onTransitionItem = ::transitionWorkItem,
        onToggleHistory = ::toggleWorkItemHistory,
        onDismissNotice = ::dismissWorkItemsNotice,
    )
    private var nextSendId: Long = 0L
    private var activeSendId: Long? = null
    private var loadGeneration: Long = 0L
    private var lastProgressTurnId: String? = null
    private val terminalTurnIds = ArrayDeque<String>()
    private val pendingSendsById = mutableMapOf<Long, PendingSend>()
    private val draftsBySessionId = mutableMapOf<String, ComposerDraftSnapshot>()

    fun resetConnection() {
        visibleSessionId = null
        activeSendId = null
        loadGeneration += 1L
        expectActivePollsRemaining = 0
        lastProgressTurnId = null
        terminalTurnIds.clear()
        pendingSendsById.clear()
        draftsBySessionId.clear()
        loadJob?.cancel()
        loadJob = null
        pollJob?.cancel()
        pollJob = null
        pollJobIsActiveMode = false
        realtimeJob?.cancel()
        realtimeJob = null
        workItemsJob?.cancel()
        workItemsJob = null
        workItemsMutationJob?.cancel()
        workItemsMutationJob = null
        workItemsHistoryJob?.cancel()
        workItemsHistoryJob = null
        workItemsGeneration += 1L
        workItemsHistoryGeneration += 1L
        workItemsSessionEpoch += 1L
        pendingCreateFingerprint = null
        pendingCreateIdempotencyKey = null
        mutableState.value = ProjectSessionUiState()
    }

    private fun saveCurrentSessionDraft() {
        val current = mutableState.value
        val sid = current.sessionId.trim()
        if (sid.isEmpty()) return
        val snapshot = ComposerDraftSnapshot(text = current.inputText, attachments = current.attachments)
        if (snapshot.hasContent) {
            draftsBySessionId[sid] = snapshot
        } else {
            draftsBySessionId.remove(sid)
        }
    }

    fun openSession(
        sessionId: String,
        projectName: String = "",
        cachedSession: ProjectSessionSummary? = null,
    ) {
        val current = mutableState.value
        val sameSession = current.sessionId == sessionId
        val wasVisible = visibleSessionId == sessionId
        visibleSessionId = sessionId
        mutableState.value = if (sameSession) {
            current.copy(
                projectName = projectName.ifBlank { current.projectName },
                session = current.session ?: cachedSession,
                errorMessage = null,
                isConnectionLost = false,
            )
        } else {
            saveCurrentSessionDraft()
            activeSendId = null
            loadGeneration += 1L
            expectActivePollsRemaining = 0
            lastProgressTurnId = null
            terminalTurnIds.clear()
            loadJob?.cancel()
            loadJob = null
            pollJob?.cancel()
            pollJob = null
            pollJobIsActiveMode = false
            realtimeJob?.cancel()
            realtimeJob = null
            workItemsJob?.cancel()
            workItemsJob = null
            workItemsMutationJob?.cancel()
            workItemsMutationJob = null
            workItemsHistoryJob?.cancel()
            workItemsHistoryJob = null
            workItemsGeneration += 1L
            workItemsHistoryGeneration += 1L
            workItemsSessionEpoch += 1L
            pendingCreateFingerprint = null
            pendingCreateIdempotencyKey = null
            val restoredDraft = draftsBySessionId[sessionId] ?: ComposerDraftSnapshot()
            ProjectSessionUiState(
                sessionId = sessionId,
                projectName = projectName,
                session = cachedSession,
                inputText = restoredDraft.text,
                attachments = restoredDraft.attachments,
                isLoading = true,
                turnStartedAtEpochMs = cachedSession?.takeIf { it.isActiveTurn }?.let { resolveTurnStartMs(it.updatedAtEpochMs) },
            )
        }
        ensureRealtime(sessionId)
        if (!sameSession || !wasVisible || loadJob?.isActive != true) {
            loadInternal(sessionId, suppressFailureUi = false)
            loadWorkItemsInternal(sessionId, preserveError = false)
        }
    }

    fun closeSession(sessionId: String? = null) {
        if (sessionId != null && visibleSessionId != sessionId && mutableState.value.sessionId != sessionId) return
        visibleSessionId = null
        loadGeneration += 1L
        expectActivePollsRemaining = 0
        loadJob?.cancel()
        loadJob = null
        pollJob?.cancel()
        pollJob = null
        pollJobIsActiveMode = false
        realtimeJob?.cancel()
        realtimeJob = null
        workItemsJob?.cancel()
        workItemsJob = null
        workItemsMutationJob?.cancel()
        workItemsMutationJob = null
        workItemsHistoryJob?.cancel()
        workItemsHistoryJob = null
        workItemsGeneration += 1L
        workItemsHistoryGeneration += 1L
        workItemsSessionEpoch += 1L
    }

    fun setVisible(sessionId: String, visible: Boolean) {
        if (!visible) {
            if (visibleSessionId == sessionId) {
                visibleSessionId = null
                loadGeneration += 1L
                loadJob?.cancel()
                loadJob = null
                pollJob?.cancel()
                pollJob = null
                pollJobIsActiveMode = false
                realtimeJob?.cancel()
                realtimeJob = null
                workItemsJob?.cancel()
                workItemsJob = null
                workItemsMutationJob?.cancel()
                workItemsMutationJob = null
                workItemsHistoryJob?.cancel()
                workItemsHistoryJob = null
                workItemsGeneration += 1L
                workItemsHistoryGeneration += 1L
                workItemsSessionEpoch += 1L
                val current = mutableState.value
                if (current.sessionId == sessionId && (current.workItems.isMutating || current.workItems.isLoading || current.workItems.isLoadingHistory)) {
                    mutableState.value = current.copy(
                        workItems = current.workItems.copy(
                            isMutating = false,
                            isLoading = false,
                            isLoadingHistory = false,
                        ),
                    )
                }
            }
        } else if (visibleSessionId != sessionId && mutableState.value.sessionId == sessionId) {
            visibleSessionId = sessionId
            ensureRealtime(sessionId)
            loadInternal(
                sessionId = sessionId,
                forcePoll = isTurnLikelyActive(mutableState.value),
                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
            )
            loadWorkItemsInternal(sessionId, preserveError = false)
            if (mutableState.value.workItems.showHistory) {
                loadWorkItemHistoryInternal(sessionId, mutableState.value.workItems.historyFilterItemId)
            }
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
                            val turnId = event.turnId.trim()
                            if (turnId.isNotEmpty() && turnId in terminalTurnIds) return@collect
                            if (turnId.isNotEmpty() && turnId != lastProgressTurnId) {
                                lastProgressTurnId = turnId
                                loadGeneration += 1L
                            }
                            val label = event.label.trim().takeIf { it.isNotEmpty() }
                            val current = mutableState.value
                            mutableState.value = current.copy(
                                liveProgressLabel = label ?: current.liveProgressLabel,
                                turnStartedAtEpochMs = current.turnStartedAtEpochMs ?: clockMs(),
                            )
                            ensurePolling(sessionId, forceActive = true)
                        }
                    }
                    is DeskRealtimeEvent.AgentTurnTerminal -> {
                        if (event.sessionId == sessionId) {
                            val turnId = event.turnId.trim()
                            if (turnId in terminalTurnIds) return@collect
                            recordTerminalTurn(turnId)
                            if (lastProgressTurnId == null || turnId == lastProgressTurnId) {
                                lastProgressTurnId = null
                                expectActivePollsRemaining = 0
                                mutableState.value = mutableState.value.copy(
                                    liveProgressLabel = null,
                                    turnStartedAtEpochMs = null,
                                    isInterrupting = false,
                                )
                            }
                            loadInternal(
                                sessionId = sessionId,
                                forcePoll = false,
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                            loadWorkItemsInternal(sessionId, preserveError = true)
                        }
                    }
                    is DeskRealtimeEvent.SessionUpdated -> {
                        if (event.sessionId == sessionId) {
                            if (event.isTerminal && lastProgressTurnId == null) {
                                expectActivePollsRemaining = 0
                                mutableState.value = mutableState.value.copy(
                                    liveProgressLabel = null,
                                    turnStartedAtEpochMs = null,
                                    isInterrupting = false,
                                )
                            }
                            loadInternal(
                                sessionId = sessionId,
                                forcePoll = event.isActiveTurn,
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                            loadWorkItemsInternal(sessionId, preserveError = true)
                            if (mutableState.value.workItems.showHistory) {
                                loadWorkItemHistoryInternal(sessionId, mutableState.value.workItems.historyFilterItemId)
                            }
                        }
                    }
                    is DeskRealtimeEvent.SessionWorkItemsUpdated -> {
                        if (event.sessionId == sessionId) {
                            loadWorkItemsInternal(sessionId, preserveError = true)
                            if (mutableState.value.workItems.showHistory) {
                                loadWorkItemHistoryInternal(sessionId, mutableState.value.workItems.historyFilterItemId)
                            }
                        }
                    }
                    is DeskRealtimeEvent.Reconnected -> {
                        loadInternal(
                            sessionId = sessionId,
                            forcePoll = isTurnLikelyActive(mutableState.value),
                            suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                        )
                        loadWorkItemsInternal(sessionId, preserveError = false)
                        if (mutableState.value.workItems.showHistory) {
                            loadWorkItemHistoryInternal(sessionId, mutableState.value.workItems.historyFilterItemId)
                        }
                    }
                    else -> Unit
                }
            }
        }
    }

    private fun recordTerminalTurn(turnId: String) {
        val clean = turnId.trim()
        if (clean.isEmpty() || clean in terminalTurnIds) return
        terminalTurnIds.addLast(clean)
        while (terminalTurnIds.size > MAX_TERMINAL_TURN_IDS) {
            terminalTurnIds.removeFirst()
        }
    }

    private fun isTurnLikelyActive(uiState: ProjectSessionUiState): Boolean =
        uiState.session?.isActiveTurn == true || !uiState.liveProgressLabel.isNullOrBlank()

    suspend fun loadModels(sessionId: String) = repository.loadModels(sessionId)

    fun selectModel(selection: ChatModelOption?) {
        mutableState.value = mutableState.value.copy(selectedModel = selection)
    }

    fun editInput(text: String) {
        mutableState.value = mutableState.value.copy(inputText = text, errorMessage = null)
        saveCurrentSessionDraft()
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
        saveCurrentSessionDraft()
    }

    fun removeAttachment(attachmentId: String) {
        val current = mutableState.value
        mutableState.value = current.copy(
            attachments = current.attachments.filterNot { it.id == attachmentId }.toImmutableList(),
            errorMessage = null,
        )
        saveCurrentSessionDraft()
    }

    fun reportAttachmentError(message: String) {
        mutableState.value = mutableState.value.copy(errorMessage = message)
    }

    fun refresh() {
        val sid = mutableState.value.sessionId
        if (sid.isBlank()) return
        loadInternal(sid, suppressFailureUi = false)
        loadWorkItemsInternal(sid, preserveError = false)
    }

    fun refreshWorkItems() {
        val sid = mutableState.value.sessionId
        if (sid.isBlank()) return
        loadWorkItemsInternal(sid, preserveError = false)
        if (mutableState.value.workItems.showHistory) {
            loadWorkItemHistoryInternal(sid, mutableState.value.workItems.historyFilterItemId)
        }
    }

    fun dismissWorkItemsNotice() {
        val current = mutableState.value
        mutableState.value = current.copy(
            workItems = current.workItems.copy(noticeMessage = null, errorMessage = null),
        )
    }

    fun createWorkItem(
        title: String,
        assignee: String? = null,
        verbatimConstraint: String? = null,
    ) {
        val repo = workItemsRepository ?: return
        val current = mutableState.value
        val sid = current.sessionId
        val cleanTitle = title.trim()
        if (sid.isBlank() || cleanTitle.isEmpty() || current.workItems.isMutating) return
        if (current.isConnectionLost) {
            mutableState.value = current.copy(
                workItems = current.workItems.copy(
                    errorMessage = "오프라인 상태에서는 작업 항목을 수정할 수 없습니다.",
                    noticeMessage = null,
                ),
            )
            return
        }
        val cleanAssignee = assignee?.trim()?.takeIf { it.isNotEmpty() }
        val cleanConstraint = verbatimConstraint?.trim()?.takeIf { it.isNotEmpty() }
        val fingerprint = PendingCreateFingerprint(
            sessionId = sid,
            title = cleanTitle,
            assignee = cleanAssignee,
            verbatimConstraint = cleanConstraint,
        )
        val idempotencyKey = if (pendingCreateFingerprint == fingerprint && pendingCreateIdempotencyKey != null) {
            pendingCreateIdempotencyKey!!
        } else {
            "and-create-${UUID.randomUUID()}".also {
                pendingCreateFingerprint = fingerprint
                pendingCreateIdempotencyKey = it
            }
        }
        workItemsJob?.cancel()
        workItemsJob = null
        workItemsGeneration += 1L
        val mutationEpoch = ++workItemsSessionEpoch
        mutableState.value = current.copy(
            workItems = current.workItems.copy(isMutating = true, errorMessage = null, noticeMessage = null),
        )
        workItemsMutationJob?.cancel()
        workItemsMutationJob = viewModelScope.launch {
            repo.createWorkItem(
                sessionId = sid,
                request = CreateSessionWorkItemRequest(
                    title = cleanTitle,
                    assignee = cleanAssignee,
                    verbatimConstraint = cleanConstraint,
                    idempotencyKey = idempotencyKey,
                ),
            ).onSuccess { snapshot ->
                if (mutationEpoch != workItemsSessionEpoch || visibleSessionId != sid || mutableState.value.sessionId != sid) {
                    return@onSuccess
                }
                pendingCreateFingerprint = null
                pendingCreateIdempotencyKey = null
                workItemsGeneration += 1L
                val latest = mutableState.value
                mutableState.value = latest.copy(
                    isConnectionLost = false,
                    workItems = latest.workItems.copy(
                        items = mergeMonotonicWorkItems(latest.workItems.items, snapshot.workItems),
                        completionAuthority = snapshot.completionAuthority,
                        isRunDoneTruth = snapshot.isRunDoneTruth,
                        isMutating = false,
                        isLoadedOnce = true,
                        errorMessage = null,
                        noticeMessage = if (snapshot.deduplicated) "이미 반영된 작업 항목입니다 (중복 방지)" else null,
                        createSuccessSeq = latest.workItems.createSuccessSeq + 1L,
                    ),
                )
                if (latest.workItems.showHistory) {
                    loadWorkItemHistoryInternal(sid, latest.workItems.historyFilterItemId)
                }
            }.onFailure { error ->
                if (error is CancellationException) throw error
                if (error is UnauthorizedSessionException) {
                    hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                }
                if (mutationEpoch != workItemsSessionEpoch || mutableState.value.sessionId != sid) return@onFailure
                val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                val latest = mutableState.value
                mutableState.value = latest.copy(
                    isConnectionLost = latest.isConnectionLost || offlineError,
                    workItems = latest.workItems.copy(
                        isMutating = false,
                        errorMessage = error.message ?: "작업 항목을 저장하지 못했습니다",
                    ),
                )
            }
        }
    }

    fun transitionWorkItem(
        itemId: String,
        targetStatus: SessionWorkItemStatus,
        evidenceRef: String? = null,
    ) {
        val repo = workItemsRepository ?: return
        val current = mutableState.value
        val sid = current.sessionId
        if (sid.isBlank() || current.workItems.isMutating) return
        if (current.isConnectionLost) {
            mutableState.value = current.copy(
                workItems = current.workItems.copy(
                    errorMessage = "오프라인 상태에서는 작업 항목을 수정할 수 없습니다.",
                    noticeMessage = null,
                ),
            )
            return
        }
        val item = current.workItems.items.firstOrNull { it.id == itemId } ?: return
        val effectiveEvidence = evidenceRef?.trim()?.takeIf { it.isNotEmpty() }
        if (targetStatus == SessionWorkItemStatus.VERIFIED_DONE && effectiveEvidence == null) {
            mutableState.value = current.copy(
                workItems = current.workItems.copy(
                    errorMessage = "완료 확인에는 종결 근거를 입력해 주세요",
                    noticeMessage = null,
                ),
            )
            return
        }
        val idempotencyKey = buildTransitionIdempotencyKey(
            sessionId = sid,
            itemId = itemId,
            revision = item.revision,
            targetStatus = targetStatus,
            evidenceRef = effectiveEvidence,
        )
        workItemsJob?.cancel()
        workItemsJob = null
        workItemsGeneration += 1L
        val mutationEpoch = ++workItemsSessionEpoch
        mutableState.value = current.copy(
            workItems = current.workItems.copy(isMutating = true, errorMessage = null, noticeMessage = null),
        )
        workItemsMutationJob?.cancel()
        workItemsMutationJob = viewModelScope.launch {
            repo.transitionWorkItem(
                sessionId = sid,
                itemId = itemId,
                request = TransitionSessionWorkItemRequest(
                    status = targetStatus,
                    expectedRevision = item.revision,
                    evidenceRef = effectiveEvidence,
                    idempotencyKey = idempotencyKey,
                ),
            ).onSuccess { snapshot ->
                if (mutationEpoch != workItemsSessionEpoch || visibleSessionId != sid || mutableState.value.sessionId != sid) {
                    return@onSuccess
                }
                workItemsGeneration += 1L
                val latest = mutableState.value
                mutableState.value = latest.copy(
                    isConnectionLost = false,
                    workItems = latest.workItems.copy(
                        items = mergeMonotonicWorkItems(latest.workItems.items, snapshot.workItems),
                        completionAuthority = snapshot.completionAuthority,
                        isRunDoneTruth = snapshot.isRunDoneTruth,
                        isMutating = false,
                        isLoadedOnce = true,
                        errorMessage = null,
                        noticeMessage = if (snapshot.deduplicated) "이미 반영된 상태 변경입니다 (중복 방지)" else null,
                        transitionSuccessSeq = latest.workItems.transitionSuccessSeq + 1L,
                        lastTransitionedItemId = itemId,
                    ),
                )
                if (latest.workItems.showHistory) {
                    loadWorkItemHistoryInternal(sid, latest.workItems.historyFilterItemId)
                }
            }.onFailure { error ->
                if (error is CancellationException) throw error
                if (error is UnauthorizedSessionException) {
                    hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                }
                if (mutationEpoch != workItemsSessionEpoch || mutableState.value.sessionId != sid) return@onFailure
                val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                val latest = mutableState.value
                mutableState.value = latest.copy(
                    isConnectionLost = latest.isConnectionLost || offlineError,
                    workItems = latest.workItems.copy(
                        isMutating = false,
                        errorMessage = error.message ?: "작업 상태를 변경하지 못했습니다",
                    ),
                )
                if (error is SessionWorkItemConflictException) {
                    loadWorkItemsInternal(sid, preserveError = true)
                    if (latest.workItems.showHistory) {
                        loadWorkItemHistoryInternal(sid, latest.workItems.historyFilterItemId)
                    }
                }
            }
        }
    }

    fun toggleWorkItemHistory(itemId: String? = null) {
        val current = mutableState.value
        val sid = current.sessionId
        if (sid.isBlank()) return
        val nextShow = if (itemId == null && current.workItems.historyFilterItemId == null) {
            !current.workItems.showHistory
        } else if (itemId != null && current.workItems.showHistory && current.workItems.historyFilterItemId == itemId) {
            false
        } else {
            true
        }
        val nextFilter = if (nextShow) itemId else null
        val filterChanged = nextShow && nextFilter != current.workItems.historyFilterItemId
        mutableState.value = current.copy(
            workItems = current.workItems.copy(
                showHistory = nextShow,
                historyFilterItemId = nextFilter,
                history = if (filterChanged) persistentListOf() else current.workItems.history,
            ),
        )
        if (nextShow) {
            loadWorkItemHistoryInternal(sid, nextFilter)
        }
    }

    private fun mergeMonotonicWorkItems(
        existing: List<SessionWorkItem>,
        incoming: List<SessionWorkItem>,
    ): ImmutableList<SessionWorkItem> {
        if (existing.isEmpty()) return incoming.toImmutableList()
        val existingById = existing.associateBy { it.id }
        return incoming.map { item ->
            val prev = existingById[item.id]
            if (prev != null && prev.revision > item.revision) prev else item
        }.toImmutableList()
    }

    private fun buildTransitionIdempotencyKey(
        sessionId: String,
        itemId: String,
        revision: Long,
        targetStatus: SessionWorkItemStatus,
        evidenceRef: String?,
    ): String {
        val encoded = "${sessionId.length}:$sessionId|${itemId.length}:$itemId|$revision|${targetStatus.wire}|${evidenceRef?.length ?: -1}:${evidenceRef.orEmpty()}"
        val digest = MessageDigest.getInstance("SHA-256").digest(encoded.toByteArray(Charsets.UTF_8))
        val hex = digest.take(8).joinToString("") { b -> "%02x".format(b.toInt() and 0xff) }
        return "and-tr-$revision-${targetStatus.wire}-$hex"
    }

    private fun loadWorkItemsInternal(sessionId: String, preserveError: Boolean) {
        val repo = workItemsRepository ?: return
        workItemsJob?.cancel()
        val epoch = workItemsSessionEpoch
        val generation = ++workItemsGeneration
        workItemsJob = viewModelScope.launch {
            val before = mutableState.value
            if (before.sessionId == sessionId) {
                mutableState.value = before.copy(
                    workItems = before.workItems.copy(
                        isLoading = !before.workItems.isLoadedOnce,
                        errorMessage = if (preserveError) before.workItems.errorMessage else null,
                    ),
                )
            }
            repo.listWorkItems(sessionId)
                .onSuccess { snapshot ->
                    if (epoch != workItemsSessionEpoch ||
                        generation != workItemsGeneration ||
                        visibleSessionId != sessionId ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@onSuccess
                    }
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        isConnectionLost = false,
                        workItems = latest.workItems.copy(
                            items = mergeMonotonicWorkItems(latest.workItems.items, snapshot.workItems),
                            completionAuthority = snapshot.completionAuthority,
                            isRunDoneTruth = snapshot.isRunDoneTruth,
                            isLoading = false,
                            isLoadedOnce = true,
                            errorMessage = if (preserveError) latest.workItems.errorMessage else null,
                        ),
                    )
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (error is UnauthorizedSessionException) {
                        hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                    }
                    if (epoch != workItemsSessionEpoch ||
                        generation != workItemsGeneration ||
                        visibleSessionId != sessionId ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@onFailure
                    }
                    val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        isConnectionLost = latest.isConnectionLost || offlineError,
                        workItems = latest.workItems.copy(
                            isLoading = false,
                            errorMessage = latest.workItems.errorMessage ?: (error.message ?: "작업 체크리스트를 불러오지 못했습니다"),
                        ),
                    )
                }
        }
    }

    private fun loadWorkItemHistoryInternal(sessionId: String, itemId: String?) {
        val repo = workItemsRepository ?: return
        workItemsHistoryJob?.cancel()
        val epoch = workItemsSessionEpoch
        val generation = ++workItemsHistoryGeneration
        workItemsHistoryJob = viewModelScope.launch {
            val before = mutableState.value
            if (before.sessionId == sessionId) {
                mutableState.value = before.copy(
                    workItems = before.workItems.copy(isLoadingHistory = true),
                )
            }
            repo.listHistory(sessionId, itemId)
                .onSuccess { snapshot ->
                    if (epoch != workItemsSessionEpoch ||
                        generation != workItemsHistoryGeneration ||
                        visibleSessionId != sessionId ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@onSuccess
                    }
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        isConnectionLost = false,
                        workItems = latest.workItems.copy(
                            history = snapshot.history.toImmutableList(),
                            completionAuthority = snapshot.completionAuthority,
                            isRunDoneTruth = snapshot.isRunDoneTruth,
                            isLoadingHistory = false,
                        ),
                    )
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (error is UnauthorizedSessionException) {
                        hostRepository?.activeProfile?.value?.let { sessionExpiry?.expire(it) }
                    }
                    if (epoch != workItemsSessionEpoch ||
                        generation != workItemsHistoryGeneration ||
                        visibleSessionId != sessionId ||
                        mutableState.value.sessionId != sessionId
                    ) {
                        return@onFailure
                    }
                    val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        isConnectionLost = latest.isConnectionLost || offlineError,
                        workItems = latest.workItems.copy(
                            isLoadingHistory = false,
                            errorMessage = error.message ?: "작업 변경 이력을 불러오지 못했습니다",
                        ),
                    )
                }
        }
    }

    fun interruptTurn() {
        val current = mutableState.value
        val sid = current.sessionId
        if (sid.isBlank() || current.isInterrupting) return
        mutableState.value = current.copy(isInterrupting = true, errorMessage = null)
        viewModelScope.launch {
            repository.interruptSession(sid)
                .onSuccess {
                    if (mutableState.value.sessionId != sid) return@onSuccess
                    lastProgressTurnId?.let(::recordTerminalTurn)
                    lastProgressTurnId = null
                    expectActivePollsRemaining = 0
                    mutableState.value = mutableState.value.copy(
                        isInterrupting = false,
                        liveProgressLabel = null,
                        turnStartedAtEpochMs = null,
                        errorMessage = null,
                    )
                    if (visibleSessionId == sid) {
                        loadInternal(sid, forcePoll = false, suppressFailureUi = mutableState.value.messages.isNotEmpty())
                    }
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (mutableState.value.sessionId != sid) return@onFailure
                    val msg = error.message ?: "실행을 중단하지 못했습니다"
                    mutableState.value = mutableState.value.copy(
                        isInterrupting = false,
                        errorMessage = msg,
                    )
                    effectChannel.trySend(msg)
                }
        }
    }

    fun sendMessage() {
        val current = mutableState.value
        send(current.inputText.trim(), current.attachments)
    }

    fun submitChoice(optionText: String) {
        if (!mutableState.value.canSubmitChoice) return
        send(optionText.trim(), persistentListOf(), preservesDraft = true, choiceMessageId = mutableState.value.messages.lastOrNull()?.messageId)
    }

    private fun send(sentText: String, sentAttachments: List<ChatAttachmentDraft>, preservesDraft: Boolean = false, choiceMessageId: String? = null) {
        val current = mutableState.value
        val sentSessionId = current.sessionId
        if (sentSessionId.isBlank() || (sentText.isEmpty() && sentAttachments.isEmpty()) || current.isSending) return

        val sentAttachmentIds = sentAttachments.mapTo(mutableSetOf()) { it.id }
        val sendId = ++nextSendId
        activeSendId = sendId
        pendingSendsById[sendId] = PendingSend(
            sessionId = sentSessionId,
            submittedText = sentText,
            submittedAttachmentIds = sentAttachmentIds,
            preservesDraft = preservesDraft,
        )
        loadGeneration += 1L
        mutableState.value = current.copy(
            isSending = true,
            sendingAttachmentCount = sentAttachments.size,
            scrollToLatestSignal = current.scrollToLatestSignal + 1,
            errorMessage = null,
        )
        viewModelScope.launch {
            repository.sendMessage(sentSessionId, sentText, current.selectedModel, sentAttachments)
                .onSuccess {
                    val pending = pendingSendsById.remove(sendId) ?: return@onSuccess
                    val latest = mutableState.value
                    if (latest.sessionId == pending.sessionId && activeSendId == sendId) {
                        activeSendId = null
                        val shouldClearInput = !pending.preservesDraft && latest.inputText.trim() == pending.submittedText
                        mutableState.value = latest.copy(
                            inputText = if (shouldClearInput) "" else latest.inputText,
                            attachments = latest.attachments.filterNot { it.id in pending.submittedAttachmentIds }.toImmutableList(),
                            isSending = false,
                            sendingAttachmentCount = 0,
                            submittedChoiceMessageId = choiceMessageId ?: latest.submittedChoiceMessageId,
                            turnStartedAtEpochMs = clockMs(),
                            scrollToLatestSignal = latest.scrollToLatestSignal + 1,
                            errorMessage = null,
                            isConnectionLost = false,
                        )
                        saveCurrentSessionDraft()
                        if (visibleSessionId == pending.sessionId) {
                            expectActivePollsRemaining = POST_SEND_EXPECT_ACTIVE_POLLS
                            loadInternal(
                                sessionId = pending.sessionId,
                                forcePoll = true,
                                suppressFailureUi = mutableState.value.messages.isNotEmpty(),
                            )
                        }
                    } else if (!pending.preservesDraft) {
                        if (latest.sessionId == pending.sessionId) {
                            if (!latest.isSending) {
                                val remainingText = if (latest.inputText.trim() == pending.submittedText) "" else latest.inputText
                                val remainingAttachments = latest.attachments
                                    .filterNot { it.id in pending.submittedAttachmentIds }
                                    .toImmutableList()
                                mutableState.value = latest.copy(
                                    inputText = remainingText,
                                    attachments = remainingAttachments,
                                )
                                saveCurrentSessionDraft()
                            }
                        } else {
                            val saved = draftsBySessionId[pending.sessionId]
                            if (saved != null) {
                                val remainingText = if (saved.text.trim() == pending.submittedText) "" else saved.text
                                val remainingAttachments = saved.attachments
                                    .filterNot { it.id in pending.submittedAttachmentIds }
                                    .toImmutableList()
                                val reconciled = ComposerDraftSnapshot(
                                    text = remainingText,
                                    attachments = remainingAttachments,
                                )
                                if (reconciled.hasContent) {
                                    draftsBySessionId[pending.sessionId] = reconciled
                                } else {
                                    draftsBySessionId.remove(pending.sessionId)
                                }
                            }
                        }
                    }
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    val pending = pendingSendsById.remove(sendId) ?: return@onFailure
                    val latest = mutableState.value
                    if (latest.sessionId == pending.sessionId && activeSendId == sendId) {
                        activeSendId = null
                        val msg = error.message ?: "메시지를 보내지 못했습니다"
                        val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                        mutableState.value = latest.copy(
                            isSending = false,
                            sendingAttachmentCount = 0,
                            errorMessage = msg,
                            isConnectionLost = offlineError,
                        )
                        effectChannel.trySend(msg)
                    }
                }
        }
    }

    private fun loadInternal(
        sessionId: String,
        forcePoll: Boolean = false,
        suppressFailureUi: Boolean = false,
    ) {
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            if (mutableState.value.messages.isEmpty()) {
                mutableState.value = mutableState.value.copy(isLoading = true, errorMessage = null)
            }
            when (fetchSessionDetail(sessionId, suppressFailureUi)) {
                LoadOutcome.APPLIED -> {
                    val isActiveTurn = mutableState.value.session?.isActiveTurn == true
                    ensurePolling(sessionId, forceActive = forcePoll || isActiveTurn)
                }
                LoadOutcome.FAILED -> {
                    ensurePolling(sessionId, forceActive = forcePoll)
                }
                LoadOutcome.SUPERSEDED -> Unit
            }
        }
    }

    private suspend fun fetchSessionDetail(
        sessionId: String,
        suppressFailureUi: Boolean,
    ): LoadOutcome {
        val requestGeneration = ++loadGeneration
        val result = repository.loadSession(sessionId)
        if (requestGeneration != loadGeneration ||
            mutableState.value.sessionId != sessionId ||
            visibleSessionId != sessionId
        ) {
            return LoadOutcome.SUPERSEDED
        }
        var outcome = LoadOutcome.FAILED
        result.onSuccess { detail ->
            applyLoadedDetail(detail)
            outcome = LoadOutcome.APPLIED
        }.onFailure { error ->
            if (error is CancellationException) throw error
            val offlineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
            if (!suppressFailureUi || mutableState.value.messages.isEmpty()) {
                mutableState.value = mutableState.value.copy(
                    isLoading = false,
                    errorMessage = error.message ?: "대화를 불러오지 못했습니다",
                    isConnectionLost = offlineError,
                )
            } else if (mutableState.value.isLoading || offlineError) {
                mutableState.value = mutableState.value.copy(
                    isLoading = false,
                    isConnectionLost = offlineError || mutableState.value.isConnectionLost,
                )
            }
        }
        return outcome
    }

    private fun resolveTurnStartMs(serverUpdatedAtEpochMs: Long): Long {
        val now = clockMs()
        return if (serverUpdatedAtEpochMs in 1L..now) serverUpdatedAtEpochMs else now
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
        val turnActive = mergedSession.isActiveTurn
        if (!turnActive && lastProgressTurnId != null) {
            expectActivePollsRemaining = 0
            lastProgressTurnId?.let(::recordTerminalTurn)
            lastProgressTurnId = null
        }
        val resolvedTurnStart = if (turnActive) {
            current.turnStartedAtEpochMs ?: resolveTurnStartMs(mergedSession.updatedAtEpochMs)
        } else {
            null
        }
        mutableState.value = current.copy(
            session = mergedSession,
            messages = detail.messages,
            isLoading = false,
            isInterrupting = if (turnActive) current.isInterrupting else false,
            liveProgressLabel = if (turnActive) current.liveProgressLabel else null,
            turnStartedAtEpochMs = resolvedTurnStart,
            errorMessage = null,
            isConnectionLost = false,
        )
    }

    private fun ensurePolling(sessionId: String, forceActive: Boolean = false) {
        if (visibleSessionId != sessionId || mutableState.value.sessionId != sessionId) return
        val desiredActiveMode = forceActive || expectActivePollsRemaining > 0 || isTurnLikelyActive(mutableState.value)
        if (forceActive && expectActivePollsRemaining == 0) {
            expectActivePollsRemaining = 1
        }
        if (pollJob?.isActive == true) {
            if (pollJobIsActiveMode == desiredActiveMode) return
            pollJob?.cancel()
        }
        pollJobIsActiveMode = desiredActiveMode
        lateinit var launchedJob: Job
        launchedJob = viewModelScope.launch {
            var activePolls = 0
            var consecutiveFailures = 0
            try {
                while (isActive && visibleSessionId == sessionId && mutableState.value.sessionId == sessionId) {
                    val isTurnActive = expectActivePollsRemaining > 0 || isTurnLikelyActive(mutableState.value)
                    val useActiveInterval = isTurnActive && activePolls < maxActivePolls
                    pollJobIsActiveMode = useActiveInterval
                    val baseDelayMs = if (useActiveInterval) {
                        activePolls += 1
                        activePollIntervalMs
                    } else {
                        if (!isTurnActive) {
                            activePolls = 0
                        }
                        idlePollIntervalMs
                    }
                    val nextDelayMs = if (consecutiveFailures == 0) {
                        baseDelayMs
                    } else {
                        (baseDelayMs shl consecutiveFailures.coerceAtMost(3)).coerceAtMost(MAX_POLL_BACKOFF_MS)
                    }
                    delay(nextDelayMs)
                    if (!isActive || visibleSessionId != sessionId || mutableState.value.sessionId != sessionId) break
                    val suppressFailureUi = consecutiveFailures + 1 < MAX_SILENT_POLL_FAILURES
                    when (fetchSessionDetail(sessionId, suppressFailureUi = suppressFailureUi)) {
                        LoadOutcome.APPLIED -> {
                            consecutiveFailures = 0
                            val nowActive = mutableState.value.session?.isActiveTurn == true
                            if (nowActive) {
                                expectActivePollsRemaining = 0
                            } else if (expectActivePollsRemaining > 0) {
                                expectActivePollsRemaining -= 1
                            }
                            if (!nowActive && expectActivePollsRemaining == 0) {
                                activePolls = 0
                            }
                        }
                        LoadOutcome.SUPERSEDED -> {
                            consecutiveFailures = 0
                        }
                        LoadOutcome.FAILED -> {
                            consecutiveFailures += 1
                        }
                    }
                }
            } finally {
                if (pollJob === launchedJob) {
                    pollJob = null
                    pollJobIsActiveMode = false
                }
            }
        }
        pollJob = launchedJob
    }

    override fun onCleared() {
        visibleSessionId = null
        loadGeneration += 1L
        loadJob?.cancel()
        pollJob?.cancel()
        realtimeJob?.cancel()
        workItemsJob?.cancel()
        workItemsMutationJob?.cancel()
        workItemsHistoryJob?.cancel()
        super.onCleared()
    }

    private companion object {
        const val ACTIVE_POLL_INTERVAL_MS = 2_000L
        const val IDLE_POLL_INTERVAL_MS = 5_000L
        const val MAX_POLL_BACKOFF_MS = 15_000L
        const val MAX_ACTIVE_POLLS = 310
        const val POST_SEND_EXPECT_ACTIVE_POLLS = 4
        const val MAX_TERMINAL_TURN_IDS = 64
        const val MAX_SILENT_POLL_FAILURES = 3
    }
}
