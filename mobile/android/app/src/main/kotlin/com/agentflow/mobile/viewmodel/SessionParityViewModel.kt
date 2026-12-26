package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.SessionCompactReceipt
import com.agentflow.mobile.core.model.SessionQueuedMessage
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionParityRepository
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

@Immutable
data class SessionParityUiState(
    val hostId: String? = null,
    val sessionId: String? = null,
    val writable: Boolean = false,
    val isCompacting: Boolean = false,
    val lastCompactReceipt: SessionCompactReceipt? = null,
    val compactError: String? = null,
    val toolApprovals: ImmutableList<SessionToolApproval> = persistentListOf(),
    val loadingApprovals: Boolean = false,
    val busyApprovalIds: ImmutableSet<String> = persistentSetOf(),
    val approvalsError: String? = null,
    val approvalNotice: String? = null,
    val noticeQuestionId: String? = null,
    val noticeMessage: String? = null,
    val answeringRequestIds: ImmutableSet<String> = persistentSetOf(),
    val answeredRequestIds: ImmutableSet<String> = persistentSetOf(),
    val questionErrors: ImmutableMap<String, String> = persistentMapOf(),
    val queuedMessages: ImmutableList<SessionQueuedMessage> = persistentListOf(),
    val loadingQueue: Boolean = false,
    val busyQueueIds: ImmutableSet<String> = persistentSetOf(),
    val queueError: String? = null,
    val queueNotice: String? = null,
    val savingCompactionPolicy: Boolean = false,
    val compactionPolicyError: String? = null,
    val compactionPolicyNotice: String? = null,
    val creatingSideChat: Boolean = false,
    val tellingPm: Boolean = false,
    val exportingSession: Boolean = false,
    val answerMenuError: String? = null,
    val answerMenuNotice: String? = null,
    val globalToolApprovals: ImmutableList<SessionToolApproval> = persistentListOf(),
    val loadingGlobalApprovals: Boolean = false,
    val busyGlobalApprovalIds: ImmutableSet<String> = persistentSetOf(),
    val globalApprovalsError: String? = null,
    val globalApprovalNotice: String? = null,
)

@HiltViewModel
class SessionParityViewModel @Inject constructor(
    private val repository: SessionParityRepository,
) : ViewModel() {
    private val _state = MutableStateFlow(SessionParityUiState())
    val state: StateFlow<SessionParityUiState> = _state.asStateFlow()

    private var boundHost: HostProfile? = null
    private var boundSessionId: String? = null
    private var generation: Long = 0L
    private var refreshGeneration: Long = 0L
    private var refreshJob: Job? = null
    private val decidedHere = mutableSetOf<String>()
    private val unconfirmedHere = mutableSetOf<String>()
    private val awaitingOutcome = mutableMapOf<String, SessionToolApproval>()
    private var lastQuestionId: String? = null
    private var unshownDecisionError: Pair<String, String>? = null
    private var unshownQueueError: String? = null
    private var unshownGlobalApprovalError: String? = null
    private var globalHost: HostProfile? = null
    private var globalGeneration: Long = 0L
    private var globalRefreshJob: Job? = null

    fun bind(host: HostProfile?, sessionId: String?) {
        val cleanSession = sessionId?.trim()?.takeIf { it.isNotEmpty() }
        if (boundHost == host && boundSessionId == cleanSession) {
            refreshToolApprovals()
            refreshQueue()
            return
        }
        generation++
        refreshGeneration++
        refreshJob?.cancel()
        boundHost = host
        boundSessionId = cleanSession
        decidedHere.clear()
        unconfirmedHere.clear()
        awaitingOutcome.clear()
        lastQuestionId = null
        unshownDecisionError = null
        unshownQueueError = null
        _state.update { current ->
            SessionParityUiState(
                hostId = host?.id,
                sessionId = cleanSession,
                writable = host != null && ParityPermissionPolicy.isWritable(host.scope),
                globalToolApprovals = if (globalHost == host) current.globalToolApprovals else persistentListOf(),
                loadingGlobalApprovals = if (globalHost == host) current.loadingGlobalApprovals else false,
                busyGlobalApprovalIds = if (globalHost == host) current.busyGlobalApprovalIds else persistentSetOf(),
                globalApprovalsError = if (globalHost == host) current.globalApprovalsError else null,
                globalApprovalNotice = if (globalHost == host) current.globalApprovalNotice else null,
            )
        }
        if (host != null && cleanSession != null) {
            refreshToolApprovals()
            refreshQueue()
        }
    }

    fun followQuestion(sessionId: String, questionId: String?) {
        if (boundSessionId != sessionId.trim() || questionId == null) return
        if (lastQuestionId == null) _state.update { it.copy(noticeQuestionId = questionId) }
        lastQuestionId = questionId
    }

    private fun isCurrent(expectedGen: Long, host: HostProfile, sessionId: String): Boolean =
        generation == expectedGen && boundHost == host && boundSessionId == sessionId

    fun refreshQueue() {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val expectedGen = generation
        _state.update { it.copy(loadingQueue = true) }
        viewModelScope.launch {
            try {
                repository.listQueuedMessages(host, sessionId)
                    .onSuccess { items ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            val preservedError = unshownQueueError
                            unshownQueueError = null
                            _state.update { it.copy(queuedMessages = items.toImmutableList(), queueError = preservedError) }
                        }
                    }
                    .onFailure { err ->
                        if (isCurrent(expectedGen, host, sessionId) && err !is UnsupportedOperationException) {
                            unshownQueueError = null
                            _state.update { it.copy(queueError = err.message) }
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update { it.copy(loadingQueue = false) }
                }
            }
        }
    }

    fun deleteQueuedMessage(messageId: String, onChanged: (() -> Unit)? = null) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val current = _state.value
        if (!current.writable || messageId in current.busyQueueIds) return
        val expectedGen = generation
        _state.update {
            it.copy(
                busyQueueIds = (it.busyQueueIds + messageId).toImmutableSet(),
                queueError = null,
                queueNotice = null,
            )
        }
        viewModelScope.launch {
            try {
                repository.deleteQueuedMessage(host, sessionId, messageId)
                    .onSuccess { remaining ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            _state.update {
                                it.copy(
                                    queuedMessages = remaining.toImmutableList(),
                                    queueNotice = "대기 메시지를 삭제했어요.",
                                    queueError = null,
                                )
                            }
                            onChanged?.invoke()
                        }
                    }
                    .onFailure { err ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            val message = err.message ?: "대기 메시지를 삭제하지 못했어요."
                            unshownQueueError = message
                            _state.update { it.copy(queueError = message) }
                            refreshQueue()
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update { it.copy(busyQueueIds = (it.busyQueueIds - messageId).toImmutableSet()) }
                }
            }
        }
    }

    fun sendQueuedMessageNow(messageId: String, onChanged: (() -> Unit)? = null) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val current = _state.value
        if (!current.writable || messageId in current.busyQueueIds) return
        val expectedGen = generation
        _state.update {
            it.copy(
                busyQueueIds = (it.busyQueueIds + messageId).toImmutableSet(),
                queueError = null,
                queueNotice = null,
            )
        }
        viewModelScope.launch {
            try {
                repository.sendQueuedMessageNow(host, sessionId, messageId)
                    .onSuccess { remaining ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            _state.update {
                                it.copy(
                                    queuedMessages = remaining.toImmutableList(),
                                    queueNotice = "고른 메시지를 지금 보냈어요.",
                                    queueError = null,
                                )
                            }
                            onChanged?.invoke()
                        }
                    }
                    .onFailure { err ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            val message = err.message ?: "대기 메시지를 지금 보내지 못했어요."
                            unshownQueueError = message
                            _state.update { it.copy(queueError = message) }
                            refreshQueue()
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update { it.copy(busyQueueIds = (it.busyQueueIds - messageId).toImmutableSet()) }
                }
            }
        }
    }

    fun saveCompactionPolicy(
        mode: String,
        thresholdPercent: Int?,
        onSaved: (() -> Unit)? = null,
    ) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        if (!_state.value.writable || _state.value.savingCompactionPolicy) return
        val expectedGen = generation
        _state.update { it.copy(savingCompactionPolicy = true, compactionPolicyError = null, compactionPolicyNotice = null) }
        viewModelScope.launch {
            try {
                repository.updateCompactionPolicy(host, sessionId, mode, thresholdPercent)
                    .onSuccess {
                        if (isCurrent(expectedGen, host, sessionId)) {
                            _state.update { it.copy(compactionPolicyNotice = "압축 정책을 저장했어요.", compactionPolicyError = null) }
                            onSaved?.invoke()
                        }
                    }
                    .onFailure { err ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            _state.update { it.copy(compactionPolicyError = err.message ?: "압축 정책을 저장하지 못했어요.") }
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update { it.copy(savingCompactionPolicy = false) }
                }
            }
        }
    }

    fun createSideChat(
        turnId: String?,
        question: String?,
        onCreated: (String) -> Unit,
    ) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        if (!_state.value.writable || _state.value.creatingSideChat) return
        val expectedGen = generation
        _state.update { it.copy(creatingSideChat = true, answerMenuError = null, answerMenuNotice = null) }
        viewModelScope.launch {
            try {
                repository.createSideChat(host, sessionId, turnId, question)
                    .onSuccess { childSessionId ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            _state.update { it.copy(answerMenuNotice = "곁가지 대화를 열었어요.") }
                            onCreated(childSessionId)
                        }
                    }
                    .onFailure { err ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            _state.update { it.copy(answerMenuError = err.message ?: "곁가지 대화를 열지 못했어요.") }
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update { it.copy(creatingSideChat = false) }
                }
            }
        }
    }

    fun tellPm(
        projectId: String,
        sessionTitle: String,
        answerText: String,
    ) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        if (!_state.value.writable || _state.value.tellingPm) return
        val quoted = answerText.trim().take(2_000).lines().joinToString("\n") { "> $it" }
        val payload = "이 답변을 작업으로 검토해 주세요.\n\n출처: $sessionTitle ($sessionId)\n\n$quoted"
        val expectedGen = generation
        _state.update { it.copy(tellingPm = true, answerMenuError = null, answerMenuNotice = null) }
        viewModelScope.launch {
            try {
                repository.tellPm(host, projectId, payload)
                    .onSuccess { status ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            val label = if (status == "queued") "PM 대기열에 전달했어요." else "PM에게 전달했어요."
                            _state.update { it.copy(answerMenuNotice = label) }
                        }
                    }
                    .onFailure { err ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            _state.update { it.copy(answerMenuError = err.message ?: "PM에게 전달하지 못했어요.") }
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update { it.copy(tellingPm = false) }
                }
            }
        }
    }

    fun exportSessionJson(onExported: (String) -> Unit) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        if (_state.value.exportingSession) return
        val expectedGen = generation
        _state.update { it.copy(exportingSession = true, answerMenuError = null) }
        viewModelScope.launch {
            try {
                repository.exportSessionJson(host, sessionId)
                    .onSuccess { jsonText ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            onExported(jsonText)
                            _state.update { it.copy(answerMenuNotice = "대화 JSON을 복사했어요.") }
                        }
                    }
                    .onFailure { err ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            _state.update { it.copy(answerMenuError = err.message ?: "대화 JSON을 불러오지 못했어요.") }
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update { it.copy(exportingSession = false) }
                }
            }
        }
    }

    fun clearAnswerMenuNotice() {
        _state.update { it.copy(answerMenuNotice = null, answerMenuError = null) }
    }

    fun refreshGlobalToolApprovals(host: HostProfile?) {
        if (host == null) {
            globalHost = null
            globalGeneration++
            unshownGlobalApprovalError = null
            globalRefreshJob?.cancel()
            _state.update {
                it.copy(
                    globalToolApprovals = persistentListOf(),
                    loadingGlobalApprovals = false,
                    busyGlobalApprovalIds = persistentSetOf(),
                    globalApprovalsError = null,
                    globalApprovalNotice = null,
                )
            }
            return
        }
        val hostChanged = globalHost != host
        globalHost = host
        if (hostChanged) unshownGlobalApprovalError = null
        val expectedGen = if (hostChanged) ++globalGeneration else globalGeneration
        globalRefreshJob?.cancel()
        _state.update {
            it.copy(
                globalToolApprovals = if (hostChanged) persistentListOf() else it.globalToolApprovals,
                loadingGlobalApprovals = true,
                globalApprovalsError = if (hostChanged) null else it.globalApprovalsError,
                globalApprovalNotice = if (hostChanged) null else it.globalApprovalNotice,
            )
        }
        globalRefreshJob = viewModelScope.launch {
            try {
                repository.listAllToolApprovals(host, "pending")
                    .onSuccess { items ->
                        if (globalHost == host && globalGeneration == expectedGen) {
                            val preservedError = unshownGlobalApprovalError
                            unshownGlobalApprovalError = null
                            _state.update { it.copy(globalToolApprovals = items.toImmutableList(), globalApprovalsError = preservedError) }
                        }
                    }
                    .onFailure { err ->
                        if (globalHost == host && globalGeneration == expectedGen && err !is UnsupportedOperationException) {
                            unshownGlobalApprovalError = null
                            _state.update { it.copy(globalApprovalsError = err.message ?: "전체 도구 승인을 불러오지 못했어요.") }
                        }
                    }
            } finally {
                if (globalHost == host && globalGeneration == expectedGen) {
                    _state.update { it.copy(loadingGlobalApprovals = false) }
                }
            }
        }
    }

    fun decideGlobalToolApproval(
        host: HostProfile?,
        approval: SessionToolApproval,
        decision: String,
        onSettled: (() -> Unit)? = null,
        nowEpochMs: Long = System.currentTimeMillis(),
    ) {
        if (host == null || !ParityPermissionPolicy.isWritable(host.scope)) return
        if (approval.approvalId in _state.value.busyGlobalApprovalIds) return
        val expectedGen = globalGeneration
        _state.update {
            it.copy(
                busyGlobalApprovalIds = (it.busyGlobalApprovalIds + approval.approvalId).toImmutableSet(),
                globalApprovalsError = null,
                globalApprovalNotice = null,
            )
        }
        viewModelScope.launch {
            try {
                repository.decideToolApproval(
                    host = host,
                    sessionId = approval.sessionId,
                    approvalId = approval.approvalId,
                    decision = decision,
                    actionHash = approval.actionHash,
                    reason = null,
                    nowEpochMs = nowEpochMs,
                ).onSuccess {
                    if (globalHost == host && globalGeneration == expectedGen) {
                        _state.update { current ->
                            current.copy(
                                globalToolApprovals = current.globalToolApprovals.filterNot { it.approvalId == approval.approvalId }.toImmutableList(),
                                globalApprovalNotice = if (decision == "approve") "도구 실행을 승인했어요." else "도구 실행을 거절했어요.",
                            )
                        }
                        if (boundSessionId == approval.sessionId) refreshToolApprovals()
                        onSettled?.invoke()
                    }
                }.onFailure { err ->
                    if (globalHost == host && globalGeneration == expectedGen) {
                        val message = err.message ?: "도구 승인 결정을 처리하지 못했어요."
                        unshownGlobalApprovalError = message
                        _state.update { it.copy(globalApprovalsError = message) }
                        refreshGlobalToolApprovals(host)
                    }
                }
            } finally {
                if (globalHost == host && globalGeneration == expectedGen) {
                    _state.update { it.copy(busyGlobalApprovalIds = (it.busyGlobalApprovalIds - approval.approvalId).toImmutableSet()) }
                }
            }
        }
    }

    fun compactSession(onSuccess: (() -> Unit)? = null) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        if (!_state.value.writable || _state.value.isCompacting) return
        val expectedGen = generation
        _state.update { it.copy(isCompacting = true, compactError = null, noticeMessage = null) }
        viewModelScope.launch {
            try {
                repository.compactSession(host, sessionId).onSuccess { receipt ->
                    if (isCurrent(expectedGen, host, sessionId)) {
                        _state.update {
                            it.copy(
                                lastCompactReceipt = receipt,
                                compactError = null,
                                noticeMessage = "세션을 압축했습니다 (상태: ${receipt.status}).",
                            )
                        }
                        onSuccess?.invoke()
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, sessionId)) {
                        _state.update { it.copy(compactError = err.message) }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update { it.copy(isCompacting = false) }
                }
            }
        }
    }

    fun refreshToolApprovals() {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val expectedGen = generation
        val expectedRefresh = ++refreshGeneration
        refreshJob?.cancel()
        val shown = (_state.value.toolApprovals + awaitingOutcome.values).distinctBy { it.approvalId }
        _state.update { it.copy(loadingApprovals = true, approvalsError = null) }
        refreshJob = viewModelScope.launch {
            try {
                repository.listToolApprovals(host, sessionId, "pending").onSuccess { items ->
                    val pendingIds = items.map { it.approvalId }.toSet()
                    val gone = shown.filterNot { it.approvalId in pendingIds || it.approvalId in decidedHere }
                    val lookup = settledElsewhere(host, sessionId, gone.map { it.approvalId }.toSet())
                    if (isCurrent(expectedGen, host, sessionId) && refreshGeneration == expectedRefresh) {
                        val hasNewRequest = items.any { item -> shown.none { it.approvalId == item.approvalId } }
                        val settled = lookup.getOrNull()
                        val error = unshownDecisionError?.second.takeIf { settled == null }
                        unshownDecisionError = null
                        if (lookup.isFailure) gone.forEach { awaitingOutcome[it.approvalId] = it }
                        if (settled != null) awaitingOutcome.keys.retainAll(pendingIds)
                        _state.update {
                            it.copy(
                                toolApprovals = items.toImmutableList(),
                                approvalsError = error,
                                approvalNotice = settled ?: it.approvalNotice.takeUnless { hasNewRequest },
                                noticeQuestionId = if (settled != null || error != null) lastQuestionId else it.noticeQuestionId,
                            )
                        }
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, sessionId) && refreshGeneration == expectedRefresh) {
                        unshownDecisionError = null
                        _state.update {
                            it.copy(
                                approvalsError = err.message,
                                approvalNotice = it.approvalNotice.takeIf { _ -> it.noticeQuestionId == lastQuestionId },
                                noticeQuestionId = lastQuestionId,
                            )
                        }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, sessionId) && refreshGeneration == expectedRefresh) {
                    _state.update { it.copy(loadingApprovals = false) }
                }
            }
        }
    }

    private suspend fun settledElsewhere(
        host: HostProfile,
        sessionId: String,
        gone: Set<String>,
    ): Result<String?> {
        if (gone.isEmpty()) return Result.success(null)
        return repository.listToolApprovals(host, sessionId, null).map { all ->
            all.filter { it.approvalId in gone }
                .map { settledToolApprovalNotice(it, maybeMine = it.approvalId in unconfirmedHere) }
                .distinct()
                .takeIf { it.isNotEmpty() }
                ?.joinToString("\n")
        }
    }

    fun decideToolApproval(
        approval: SessionToolApproval,
        decision: String,
        reason: String? = null,
        nowEpochMs: Long = System.currentTimeMillis(),
    ) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        if (!_state.value.writable || approval.approvalId in _state.value.busyApprovalIds) return
        val expectedGen = generation
        _state.update {
            it.copy(
                busyApprovalIds = (it.busyApprovalIds + approval.approvalId).toImmutableSet(),
                approvalsError = null,
                approvalNotice = null,
            )
        }
        decidedHere += approval.approvalId
        awaitingOutcome -= approval.approvalId
        if (unshownDecisionError?.first == approval.approvalId) unshownDecisionError = null
        viewModelScope.launch {
            try {
                repository.decideToolApproval(
                    host = host,
                    sessionId = sessionId,
                    approvalId = approval.approvalId,
                    decision = decision,
                    actionHash = approval.actionHash,
                    reason = reason,
                    nowEpochMs = nowEpochMs,
                ).onSuccess {
                    if (isCurrent(expectedGen, host, sessionId)) {
                        _state.update { current ->
                            current.copy(
                                toolApprovals = current.toolApprovals.filterNot { it.approvalId == approval.approvalId }.toImmutableList(),
                                approvalNotice = if (decision == "approve") "도구 실행을 승인했습니다." else "도구 실행을 거절했습니다.",
                                noticeQuestionId = lastQuestionId,
                            )
                        }
                        refreshToolApprovals()
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, sessionId)) {
                        decidedHere -= approval.approvalId
                        _state.update { it.copy(approvalsError = err.message, noticeQuestionId = lastQuestionId) }
                        val failure = err as? ParityFailureException
                        val status = failure?.httpStatus
                        val refused = failure?.isConflict == true || status in SETTLED_STATUSES
                        val resultUnknown = !refused && (status == null || status >= SERVER_ERROR)
                        if (resultUnknown) unconfirmedHere += approval.approvalId
                        if (refused || resultUnknown) {
                            awaitingOutcome[approval.approvalId] = approval
                            unshownDecisionError = err.message?.let { approval.approvalId to it }
                            refreshToolApprovals()
                        }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, sessionId)) {
                    _state.update {
                        it.copy(busyApprovalIds = (it.busyApprovalIds - approval.approvalId).toImmutableSet())
                    }
                }
            }
        }
    }

    fun answerQuestion(requestId: String, answers: Map<String, List<String>>, onSettled: () -> Unit) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val current = _state.value
        if (!current.writable || requestId in current.answeringRequestIds || requestId in current.answeredRequestIds) return
        val expectedGen = generation
        _state.update {
            it.copy(
                answeringRequestIds = (it.answeringRequestIds + requestId).toImmutableSet(),
                questionErrors = (it.questionErrors - requestId).toImmutableMap(),
            )
        }
        viewModelScope.launch {
            val result = repository.respondToQuestion(host, sessionId, requestId, answers)
            if (!isCurrent(expectedGen, host, sessionId)) return@launch
            val error = result.exceptionOrNull()
            _state.update {
                it.copy(
                    answeringRequestIds = (it.answeringRequestIds - requestId).toImmutableSet(),
                    answeredRequestIds = if (error == null) {
                        (it.answeredRequestIds + requestId).toImmutableSet()
                    } else {
                        it.answeredRequestIds
                    },
                    questionErrors = if (error == null) {
                        it.questionErrors
                    } else {
                        (it.questionErrors + (requestId to error.message.orEmpty())).toImmutableMap()
                    },
                )
            }
            if (error == null || (error as? ParityFailureException)?.httpStatus in SETTLED_STATUSES) onSettled()
        }
    }

    private companion object {
        val SETTLED_STATUSES = setOf(404, 409)
        const val SERVER_ERROR = 500
    }
}

internal fun settledToolApprovalNotice(approval: SessionToolApproval, maybeMine: Boolean = false): String {
    val tool = approval.toolName
    return when {
        approval.status == "expired" && approval.decisionReason == "expired" -> "답할 시간이 지나 $tool 요청이 자동으로 거절됐어요."
        approval.status == "expired" -> "작업이 멈춰 $tool 요청이 취소됐어요."
        maybeMine && approval.decision == "approve" -> "$tool 요청이 승인으로 처리됐어요."
        maybeMine -> "$tool 요청이 거절로 처리됐어요."
        approval.decision == "approve" -> "다른 기기에서 $tool 실행을 승인했어요."
        else -> "다른 기기에서 $tool 실행을 거절했어요."
    }
}
