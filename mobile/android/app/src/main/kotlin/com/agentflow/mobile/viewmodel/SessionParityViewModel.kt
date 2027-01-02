package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionCheckFirstState
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDockCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDockState
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionOutcomeState
import com.agentflow.mobile.core.model.A2UiExpressBlockKey
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.SessionCompactReceipt
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.domain.mvi.formatUserFacingNetworkError
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionParityRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import dagger.hilt.android.lifecycle.HiltViewModel
import java.io.IOException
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
import kotlinx.coroutines.CancellationException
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
    val settledRequestIds: ImmutableSet<String> = persistentSetOf(),
    val questionErrors: ImmutableMap<String, String> = persistentMapOf(),
    val questionOutcomeStates: ImmutableMap<String, NaraQuestionOutcomeState> = persistentMapOf(),
    val questionOutcomeNotices: ImmutableMap<String, String> = persistentMapOf(),
    val questionDockStates: ImmutableMap<String, NaraQuestionDockState> = persistentMapOf(),
    val submittedExpressBlockKeys: ImmutableSet<A2UiExpressBlockKey> = persistentSetOf(),
    val savingCompactionPolicy: Boolean = false,
    val compactionPolicyError: String? = null,
    val compactionPolicyNotice: String? = null,
    val compactionPolicyRevision: Long = 0L,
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
    private var compactRequestSeq: Long = 0L
    private var refreshJob: Job? = null
    private val decidedHere = mutableSetOf<String>()
    private val unconfirmedHere = mutableSetOf<String>()
    private val awaitingOutcome = mutableMapOf<String, SessionToolApproval>()
    private var lastQuestionId: String? = null
    private var unshownDecisionError: Pair<String, String>? = null
    private var unshownGlobalApprovalError: String? = null
    private var globalHost: HostProfile? = null
    private var globalGeneration: Long = 0L
    private var globalRefreshJob: Job? = null

    fun bind(host: HostProfile?, sessionId: String?) {
        val cleanSession = sessionId?.trim()?.takeIf { it.isNotEmpty() }
        if (boundHost == host && boundSessionId == cleanSession) {
            refreshToolApprovals()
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
        }
    }

    fun followQuestion(sessionId: String, questionId: String?) {
        if (boundSessionId != sessionId.trim() || questionId == null) return
        if (lastQuestionId == null) _state.update { it.copy(noticeQuestionId = questionId) }
        lastQuestionId = questionId
    }

    private fun isCurrent(expectedGen: Long, host: HostProfile, sessionId: String): Boolean =
        generation == expectedGen && boundHost == host && boundSessionId == sessionId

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
                            _state.update {
                                it.copy(
                                    compactionPolicyNotice = "압축 정책을 저장했어요.",
                                    compactionPolicyError = null,
                                    compactionPolicyRevision = it.compactionPolicyRevision + 1L,
                                )
                            }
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

    fun exportSessionJson(onExported: suspend (String) -> Unit) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        if (_state.value.exportingSession) return
        val expectedGen = generation
        _state.update { it.copy(exportingSession = true, answerMenuError = null, answerMenuNotice = null) }
        viewModelScope.launch {
            try {
                repository.exportSessionJson(host, sessionId)
                    .onSuccess { jsonText ->
                        if (isCurrent(expectedGen, host, sessionId)) {
                            try {
                                onExported(jsonText)
                                if (isCurrent(expectedGen, host, sessionId)) {
                                    _state.update { it.copy(answerMenuNotice = "대화 JSON을 복사했어요.") }
                                }
                            } catch (cancelled: CancellationException) {
                                throw cancelled
                            } catch (copyErr: Throwable) {
                                if (isCurrent(expectedGen, host, sessionId)) {
                                    _state.update { it.copy(answerMenuError = copyErr.message ?: "대화 JSON을 복사하지 못했어요.") }
                                }
                            }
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
        turnHasNonEmptyPlan: Boolean = false,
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
                    turnHasNonEmptyPlan = turnHasNonEmptyPlan,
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
        val expectedSeq = ++compactRequestSeq
        _state.update { it.copy(isCompacting = true, compactError = null, noticeMessage = null) }
        viewModelScope.launch {
            try {
                repository.compactSession(host, sessionId).onSuccess { receipt ->
                    if (isCurrent(expectedGen, host, sessionId) && compactRequestSeq == expectedSeq) {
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
                    if (isCurrent(expectedGen, host, sessionId) && compactRequestSeq == expectedSeq) {
                        _state.update { it.copy(compactError = err.message) }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, sessionId) && compactRequestSeq == expectedSeq) {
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
        turnHasNonEmptyPlan: Boolean = false,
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
                    turnHasNonEmptyPlan = turnHasNonEmptyPlan,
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

    fun updateQuestionDockState(key: String, next: NaraQuestionDockState) {
        _state.update {
            it.copy(questionDockStates = (it.questionDockStates + (key to next)).toImmutableMap())
        }
    }

    fun markExpressQuestionSubmitted(key: A2UiExpressBlockKey) {
        _state.update {
            it.copy(submittedExpressBlockKeys = (it.submittedExpressBlockKeys + key).toImmutableSet())
        }
    }

    fun answerQuestion(requestId: String, answers: Map<String, List<String>>, onSettled: () -> Unit) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val current = _state.value
        if (
            !current.writable ||
            requestId in current.answeringRequestIds ||
            requestId in current.answeredRequestIds ||
            requestId in current.settledRequestIds ||
            requestId in current.questionOutcomeStates
        ) {
            return
        }
        val expectedGen = generation
        _state.update {
            it.copy(
                answeringRequestIds = (it.answeringRequestIds + requestId).toImmutableSet(),
                questionErrors = (it.questionErrors - requestId).toImmutableMap(),
                questionOutcomeNotices = (it.questionOutcomeNotices - requestId).toImmutableMap(),
            )
        }
        viewModelScope.launch {
            val result = repository.respondToQuestion(host, sessionId, requestId, answers)
            if (!isCurrent(expectedGen, host, sessionId)) return@launch
            val error = result.exceptionOrNull()
            val failure = error as? ParityFailureException
            val settledByServer = failure != null && (
                failure.httpStatus in SETTLED_STATUSES ||
                    failure.code in SETTLED_ERROR_CODES
                )
            val outcomeUncertain = error != null &&
                !settledByServer &&
                error !is UnauthorizedSessionException &&
                isUncertainParityOutcome(failure)
            _state.update {
                it.copy(
                    answeringRequestIds = (it.answeringRequestIds - requestId).toImmutableSet(),
                    answeredRequestIds = if (error == null) {
                        (it.answeredRequestIds + requestId).toImmutableSet()
                    } else {
                        it.answeredRequestIds
                    },
                    settledRequestIds = if (settledByServer) {
                        (it.settledRequestIds + requestId).toImmutableSet()
                    } else {
                        it.settledRequestIds
                    },
                    questionErrors = if (error == null || outcomeUncertain) {
                        it.questionErrors - requestId
                    } else {
                        it.questionErrors + (requestId to error.message.orEmpty())
                    }.toImmutableMap(),
                    questionOutcomeStates = if (outcomeUncertain) {
                        (it.questionOutcomeStates + (
                            requestId to NaraQuestionOutcomeState(
                                state = NaraQuestionCheckFirstState.IDLE,
                                message = NaraQuestionDockCopy.UNKNOWN_OUTCOME_NOTICE,
                            )
                            )).toImmutableMap()
                    } else {
                        it.questionOutcomeStates
                    },
                )
            }
            if (error == null || settledByServer) onSettled()
        }
    }

    fun checkQuestionOutcome(
        requestId: String,
        loadSession: suspend () -> Result<ProjectSessionDetail>,
        onSettled: () -> Unit,
    ) {
        val host = boundHost ?: return
        val sessionId = boundSessionId ?: return
        val current = _state.value
        if (current.questionOutcomeStates[requestId]?.state == NaraQuestionCheckFirstState.CHECKING) return
        val expectedGen = generation
        _state.update {
            it.copy(
                questionOutcomeStates = (it.questionOutcomeStates + (
                    requestId to NaraQuestionOutcomeState(
                        state = NaraQuestionCheckFirstState.CHECKING,
                        message = null,
                    )
                    )).toImmutableMap(),
            )
        }
        viewModelScope.launch {
            val result = try {
                loadSession()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Throwable) {
                Result.failure(error)
            }
            if (!isCurrent(expectedGen, host, sessionId)) return@launch
            val detail = result.getOrNull()
            if (detail == null) {
                val err = result.exceptionOrNull()
                val raw = err?.message?.takeIf { it.isNotBlank() }
                val errMessage = if (err is IOException) {
                    val formatted = raw?.let(::formatUserFacingNetworkError)
                    if (formatted != null && formatted != raw && formatted.isNotBlank()) {
                        formatted
                    } else if (raw != null && HomeBriefingHelpers.isConnectivityError(raw)) {
                        HomeBriefingHelpers.formatUserFacingError(raw)
                    } else {
                        formatUserFacingNetworkError("")
                    }
                } else {
                    raw?.let { HomeBriefingHelpers.formatUserFacingError(formatUserFacingNetworkError(it)) }
                        ?: NaraQuestionDockCopy.CHECK_FAILED_NOTICE
                }
                _state.update {
                    it.copy(
                        questionOutcomeStates = (it.questionOutcomeStates + (
                            requestId to NaraQuestionOutcomeState(
                                state = NaraQuestionCheckFirstState.ERROR,
                                message = errMessage,
                            )
                            )).toImmutableMap(),
                    )
                }
                return@launch
            }
            val matched = detail.messages
                .mapNotNull { it.userQuestion }
                .firstOrNull { it.requestId == requestId }
            when {
                matched == null -> {
                    _state.update {
                        it.copy(
                            questionOutcomeStates = (it.questionOutcomeStates + (
                                requestId to NaraQuestionOutcomeState(
                                    state = NaraQuestionCheckFirstState.ERROR,
                                    message = NaraQuestionDockCopy.MISSING_OUTCOME_NOTICE,
                                )
                                )).toImmutableMap(),
                        )
                    }
                }
                !matched.isPending -> {
                    _state.update {
                        it.copy(
                            questionOutcomeStates = (it.questionOutcomeStates - requestId).toImmutableMap(),
                            questionOutcomeNotices = (it.questionOutcomeNotices - requestId).toImmutableMap(),
                            questionErrors = (it.questionErrors - requestId).toImmutableMap(),
                            settledRequestIds = (it.settledRequestIds + requestId).toImmutableSet(),
                        )
                    }
                    onSettled()
                }
                else -> {
                    _state.update {
                        it.copy(
                            questionOutcomeStates = (it.questionOutcomeStates - requestId).toImmutableMap(),
                            questionOutcomeNotices = (it.questionOutcomeNotices + (
                                requestId to NaraQuestionDockCopy.STILL_OPEN_NOTICE
                                )).toImmutableMap(),
                            questionErrors = (it.questionErrors - requestId).toImmutableMap(),
                        )
                    }
                }
            }
        }
    }

    private fun isUncertainParityOutcome(failure: ParityFailureException?): Boolean {
        if (failure == null) return true
        if (failure.code in DEFINITE_REFUSAL_CODES) return false
        if (failure.code in UNCERTAIN_ERROR_CODES) return true
        val status = failure.httpStatus
        if (status != null) {
            return status == 0 || status in HTTP_SUCCESS_RANGE || status == REQUEST_TIMEOUT_STATUS || status >= SERVER_ERROR
        }
        return true
    }

    private companion object {
        val SETTLED_STATUSES = setOf(404, 409)
        val SETTLED_ERROR_CODES = setOf("request_already_settled", "turn_not_active")
        val DEFINITE_REFUSAL_CODES = setOf("host_changed", "readonly_forbidden", "forbidden", "invalid_id")
        val UNCERTAIN_ERROR_CODES = setOf("empty_response", "invalid_response", "network_error", "timeout", "af_timeout")
        val HTTP_SUCCESS_RANGE = 200..299
        const val REQUEST_TIMEOUT_STATUS = 408
        const val SERVER_ERROR = 500
    }
}

internal fun settledToolApprovalNotice(approval: SessionToolApproval, maybeMine: Boolean = false): String {
    val tool = approval.toolName
    return when {
        approval.status == "expired" && approval.decisionReason == "expired" -> "답할 시간이 지나 $tool 요청이 자동으로 거절됐어요."
        approval.status == "expired" && approval.decisionReason == "provider_timeout" ->
            "기다리는 시간이 지나 CLI가 $tool 요청을 취소했어요."
        approval.status == "expired" && approval.decisionReason == "tool_ended" ->
            "도구가 먼저 끝나 $tool 요청에 답할 필요가 없어졌어요."
        approval.status == "expired" -> "작업이 멈춰 $tool 요청이 취소됐어요."
        maybeMine && approval.decision == "approve" -> "$tool 요청이 승인으로 처리됐어요."
        maybeMine -> "$tool 요청이 거절로 처리됐어요."
        approval.decision == "approve" -> "다른 기기에서 $tool 실행을 승인했어요."
        else -> "다른 기기에서 $tool 실행을 거절했어요."
    }
}
