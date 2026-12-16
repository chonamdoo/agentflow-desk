package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.ConversationRecallBlockReason
import com.agentflow.mobile.core.model.ConversationRecallCapabilities
import com.agentflow.mobile.core.model.ConversationRecallContract
import com.agentflow.mobile.core.model.ConversationRecallPolicy
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OwnerItemSource
import com.agentflow.mobile.core.model.RecallAuditEntry
import com.agentflow.mobile.core.model.RecallMemory
import com.agentflow.mobile.core.model.RecallNextSessionPlan
import com.agentflow.mobile.domain.recall.ConversationRecallRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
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
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

@Immutable
data class ApprovedMemoriesUiState(
    val hostKey: String = "",
    val selectedProjectId: String? = null,
    val capabilities: ConversationRecallCapabilities? = null,
    val capabilitiesError: ConversationRecallBlockReason? = null,
    val isLoadingCapabilities: Boolean = false,
    val memories: ImmutableList<RecallMemory> = persistentListOf(),
    val nextSessionPlan: RecallNextSessionPlan? = null,
    val isLoadingMemories: Boolean = false,
    val memoriesError: ConversationRecallBlockReason? = null,
    val auditEntries: ImmutableList<RecallAuditEntry> = persistentListOf(),
    val isLoadingAudit: Boolean = false,
    val auditError: ConversationRecallBlockReason? = null,
    val verifiedSourceByMemoryId: ImmutableMap<String, OwnerItemSource> = persistentMapOf(),
    val sourceErrorByMemoryId: ImmutableMap<String, ConversationRecallBlockReason> = persistentMapOf(),
    val loadingSourceMemoryIds: ImmutableSet<String> = persistentSetOf(),
    val pendingRevokeMemory: RecallMemory? = null,
    val isRevoking: Boolean = false,
    val revokeNotice: String? = null,
    val revokeError: ConversationRecallBlockReason? = null,
)

@Immutable
data class ApprovedMemoriesActions(
    val onSelectProject: (String?) -> Unit = {},
    val onRefresh: () -> Unit = {},
    val onInspectSource: (RecallMemory) -> Unit = {},
    val onRequestRevoke: (RecallMemory) -> Unit = {},
    val onDismissRevokeDialog: () -> Unit = {},
    val onConfirmRevoke: () -> Unit = {},
    val onDismissNotice: () -> Unit = {},
)

@HiltViewModel
class ApprovedMemoriesViewModel @Inject constructor(
    private val recallRepository: ConversationRecallRepository,
    private val hostRepository: HostConnectionRepository,
    private val sessionExpiry: SessionExpiry,
) : ViewModel() {

    private val mutableState = MutableStateFlow(ApprovedMemoriesUiState())
    val state: StateFlow<ApprovedMemoriesUiState> = mutableState.asStateFlow()

    val actions: ApprovedMemoriesActions = ApprovedMemoriesActions(
        onSelectProject = ::selectProject,
        onRefresh = ::refresh,
        onInspectSource = ::inspectSource,
        onRequestRevoke = ::requestRevoke,
        onDismissRevokeDialog = ::dismissRevokeDialog,
        onConfirmRevoke = ::confirmRevoke,
        onDismissNotice = ::dismissNotice,
    )

    private var activeHost: HostProfile? = null
    private var epoch: Long = 0L
    private var loadJob: Job? = null
    private var memoriesJob: Job? = null
    private var auditJob: Job? = null
    private var revokeJob: Job? = null
    private val sourceJobs = mutableMapOf<String, Job>()

    fun syncHost(host: HostProfile?, defaultProjectId: String? = null) {
        val nextKey = hostKeyOf(host)
        val previousKey = mutableState.value.hostKey
        activeHost = host
        if (nextKey != previousKey) {
            cancelAllJobs()
            epoch += 1L
            mutableState.value = ApprovedMemoriesUiState(
                hostKey = nextKey,
                selectedProjectId = defaultProjectId?.trim()?.takeIf { it.isNotEmpty() },
            )
            if (host != null) {
                refresh()
            }
        } else if (host != null &&
            mutableState.value.capabilities == null &&
            !mutableState.value.isLoadingCapabilities
        ) {
            refresh()
        }
    }

    fun selectProject(projectId: String?) {
        val clean = projectId?.trim()?.takeIf { it.isNotEmpty() }
        val current = mutableState.value
        if (current.selectedProjectId == clean) return
        mutableState.value = current.copy(
            selectedProjectId = clean,
            memoriesError = null,
            revokeNotice = null,
            revokeError = null,
        )
        loadMemoriesIfAllowed()
    }

    fun refresh() {
        val host = activeHost ?: hostRepository.activeProfile.value ?: return
        val expectedKey = hostKeyOf(host)
        val currentEpoch = ++epoch
        cancelAllJobs()
        mutableState.value = mutableState.value.copy(
            hostKey = expectedKey,
            isLoadingCapabilities = true,
            capabilitiesError = null,
            revokeError = null,
        )
        loadJob = viewModelScope.launch {
            val capsResult = recallRepository.loadCapabilities()
            if (currentEpoch != epoch || hostKeyOf(activeHost ?: hostRepository.activeProfile.value) != expectedKey) {
                return@launch
            }
            capsResult.onSuccess { caps ->
                mutableState.value = mutableState.value.copy(
                    capabilities = caps,
                    capabilitiesError = null,
                    isLoadingCapabilities = false,
                )
                loadMemoriesInternal(host, expectedKey, currentEpoch, caps)
                loadAuditInternal(host, expectedKey, currentEpoch, caps)
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    capabilities = null,
                    capabilitiesError = reason,
                    isLoadingCapabilities = false,
                    isLoadingMemories = false,
                    isLoadingAudit = false,
                )
            }
        }
    }

    fun inspectSource(memory: RecallMemory) {
        val host = activeHost ?: hostRepository.activeProfile.value ?: return
        val expectedKey = hostKeyOf(host)
        val currentEpoch = epoch
        val memoryId = memory.memoryId
        sourceJobs[memoryId]?.cancel()
        mutableState.value = mutableState.value.copy(
            loadingSourceMemoryIds = (mutableState.value.loadingSourceMemoryIds + memoryId).toImmutableSet(),
            sourceErrorByMemoryId = (mutableState.value.sourceErrorByMemoryId - memoryId).toImmutableMap(),
        )
        sourceJobs[memoryId] = viewModelScope.launch {
            val result = recallRepository.fetchItemSource(memory.sourceSessionId, memory.sourceItemId)
            if (currentEpoch != epoch || hostKeyOf(activeHost ?: hostRepository.activeProfile.value) != expectedKey) {
                return@launch
            }
            val latest = mutableState.value
            val remainingLoading = (latest.loadingSourceMemoryIds - memoryId).toImmutableSet()
            result.onSuccess { source ->
                if (source.matchesRevision(memory)) {
                    mutableState.value = latest.copy(
                        loadingSourceMemoryIds = remainingLoading,
                        verifiedSourceByMemoryId = (latest.verifiedSourceByMemoryId + (memoryId to source)).toImmutableMap(),
                        sourceErrorByMemoryId = (latest.sourceErrorByMemoryId - memoryId).toImmutableMap(),
                    )
                } else {
                    mutableState.value = latest.copy(
                        loadingSourceMemoryIds = remainingLoading,
                        verifiedSourceByMemoryId = (latest.verifiedSourceByMemoryId - memoryId).toImmutableMap(),
                        sourceErrorByMemoryId = (latest.sourceErrorByMemoryId + (memoryId to ConversationRecallBlockReason.RevisionChanged)).toImmutableMap(),
                    )
                }
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry.expire(host)
                }
                mutableState.value = latest.copy(
                    loadingSourceMemoryIds = remainingLoading,
                    sourceErrorByMemoryId = (latest.sourceErrorByMemoryId + (memoryId to reason)).toImmutableMap(),
                )
            }
        }
    }

    fun requestRevoke(memory: RecallMemory) {
        val current = mutableState.value
        if (current.isRevoking) return
        mutableState.value = current.copy(
            pendingRevokeMemory = memory,
            revokeError = null,
            revokeNotice = null,
        )
    }

    fun dismissRevokeDialog() {
        val current = mutableState.value
        if (current.isRevoking) return
        mutableState.value = current.copy(pendingRevokeMemory = null)
    }

    fun confirmRevoke() {
        val current = mutableState.value
        val target = current.pendingRevokeMemory ?: return
        if (current.isRevoking) return
        val host = activeHost ?: hostRepository.activeProfile.value
        if (host == null) {
            mutableState.value = current.copy(
                pendingRevokeMemory = null,
                revokeError = ConversationRecallBlockReason.Offline,
            )
            return
        }
        if (!MobileScope.isMobileOwner(host.scope)) {
            mutableState.value = current.copy(
                pendingRevokeMemory = null,
                revokeError = ConversationRecallBlockReason.Readonly,
            )
            return
        }
        val expectedKey = hostKeyOf(host)
        val currentEpoch = epoch
        mutableState.value = current.copy(
            isRevoking = true,
            revokeError = null,
            revokeNotice = null,
        )
        revokeJob?.cancel()
        revokeJob = viewModelScope.launch {
            val result = recallRepository.revokeMemory(target.memoryId)
            if (currentEpoch != epoch || hostKeyOf(activeHost ?: hostRepository.activeProfile.value) != expectedKey) {
                return@launch
            }
            result.onSuccess { outcome ->
                val latest = mutableState.value
                val notice = if (outcome.alreadyRevoked) {
                    "이미 철회된 기억입니다. 원래 대화 기록은 그대로 남습니다."
                } else {
                    "승인한 기억을 철회했습니다. 원래 대화 기록은 남고 이후 새 대화에서는 제외됩니다."
                }
                mutableState.value = latest.copy(
                    isRevoking = false,
                    pendingRevokeMemory = null,
                    revokeNotice = notice,
                    revokeError = null,
                    verifiedSourceByMemoryId = (latest.verifiedSourceByMemoryId - target.memoryId).toImmutableMap(),
                    sourceErrorByMemoryId = (latest.sourceErrorByMemoryId - target.memoryId).toImmutableMap(),
                )
                latest.capabilities?.let { caps ->
                    loadMemoriesInternal(host, expectedKey, currentEpoch, caps)
                    loadAuditInternal(host, expectedKey, currentEpoch, caps)
                }
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    isRevoking = false,
                    pendingRevokeMemory = null,
                    revokeError = reason,
                )
            }
        }
    }

    fun dismissNotice() {
        mutableState.value = mutableState.value.copy(
            revokeNotice = null,
            revokeError = null,
        )
    }

    private fun loadMemoriesIfAllowed() {
        val host = activeHost ?: hostRepository.activeProfile.value ?: return
        val caps = mutableState.value.capabilities ?: return
        loadMemoriesInternal(host, hostKeyOf(host), epoch, caps)
    }

    private fun loadMemoriesInternal(
        host: HostProfile,
        expectedKey: String,
        currentEpoch: Long,
        caps: ConversationRecallCapabilities,
    ) {
        val gate = ConversationRecallPolicy.evaluateApprovedRecallGate(
            capabilities = caps,
            isConnected = true,
            authExpired = sessionExpiry.isExpired(host),
            scope = host.scope,
        )
        if (!gate.isAllowed) {
            mutableState.value = mutableState.value.copy(
                memories = persistentListOf(),
                nextSessionPlan = null,
                isLoadingMemories = false,
                memoriesError = gate.blockReason,
            )
            return
        }
        val projectId = mutableState.value.selectedProjectId
        memoriesJob?.cancel()
        mutableState.value = mutableState.value.copy(
            isLoadingMemories = true,
            memoriesError = null,
        )
        memoriesJob = viewModelScope.launch {
            val result = recallRepository.listMemories(projectId = projectId, excludeMemoryIds = emptyList())
            if (currentEpoch != epoch || hostKeyOf(activeHost ?: hostRepository.activeProfile.value) != expectedKey) {
                return@launch
            }
            result.onSuccess { response ->
                val validIds = response.items.mapTo(HashSet()) { it.memoryId }
                val latest = mutableState.value
                mutableState.value = latest.copy(
                    memories = response.items.toImmutableList(),
                    nextSessionPlan = response.nextSession,
                    isLoadingMemories = false,
                    memoriesError = null,
                    verifiedSourceByMemoryId = latest.verifiedSourceByMemoryId.filterKeys { it in validIds }.toImmutableMap(),
                    sourceErrorByMemoryId = latest.sourceErrorByMemoryId.filterKeys { it in validIds }.toImmutableMap(),
                )
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    memories = persistentListOf(),
                    nextSessionPlan = null,
                    isLoadingMemories = false,
                    memoriesError = reason,
                )
            }
        }
    }

    private fun loadAuditInternal(
        host: HostProfile,
        expectedKey: String,
        currentEpoch: Long,
        caps: ConversationRecallCapabilities,
    ) {
        val gate = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities = caps,
            isConnected = true,
            authExpired = sessionExpiry.isExpired(host),
            scope = host.scope,
            forWrite = false,
        )
        if (!gate.isAllowed) {
            mutableState.value = mutableState.value.copy(
                auditEntries = persistentListOf(),
                isLoadingAudit = false,
                auditError = gate.blockReason,
            )
            return
        }
        auditJob?.cancel()
        mutableState.value = mutableState.value.copy(
            isLoadingAudit = true,
            auditError = null,
        )
        auditJob = viewModelScope.launch {
            val result = recallRepository.listAudit(ConversationRecallContract.DEFAULT_AUDIT_LIMIT)
            if (currentEpoch != epoch || hostKeyOf(activeHost ?: hostRepository.activeProfile.value) != expectedKey) {
                return@launch
            }
            result.onSuccess { response ->
                mutableState.value = mutableState.value.copy(
                    auditEntries = response.items.toImmutableList(),
                    isLoadingAudit = false,
                    auditError = null,
                )
            }.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = ConversationRecallPolicy.classifyError(error)
                if (reason == ConversationRecallBlockReason.Unauthorized) {
                    sessionExpiry.expire(host)
                }
                mutableState.value = mutableState.value.copy(
                    auditEntries = persistentListOf(),
                    isLoadingAudit = false,
                    auditError = reason,
                )
            }
        }
    }

    private fun cancelAllJobs() {
        loadJob?.cancel()
        loadJob = null
        memoriesJob?.cancel()
        memoriesJob = null
        auditJob?.cancel()
        auditJob = null
        revokeJob?.cancel()
        revokeJob = null
        sourceJobs.values.forEach { it.cancel() }
        sourceJobs.clear()
    }

    private fun hostKeyOf(host: HostProfile?): String =
        host?.let { "${it.id}:${it.baseUrl}:${it.scope}:${it.pairedAtEpochMs}" } ?: "no-host"

    override fun onCleared() {
        cancelAllJobs()
        super.onCleared()
    }
}
