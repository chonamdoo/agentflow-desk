package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ReviewAttemptSignal
import com.agentflow.mobile.core.model.ReviewCandidate
import com.agentflow.mobile.core.model.ReviewConfigError
import com.agentflow.mobile.core.model.ReviewDirection
import com.agentflow.mobile.core.model.ReviewPolicyDraft
import com.agentflow.mobile.core.model.ReviewPolicyDrafts
import com.agentflow.mobile.domain.repository.ReviewConfigContext
import com.agentflow.mobile.domain.repository.ReviewConfigRepository
import com.agentflow.mobile.domain.repository.ReviewProjectOption
import com.agentflow.mobile.domain.repository.ReviewSaveOutcome
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class ReviewConfigUiState(
    val hostId: String? = null,
    val loading: Boolean = false,
    val loadError: String? = null,
    val capabilityAvailable: Boolean? = null,
    val capabilityReason: String? = null,
    val projects: List<ReviewProjectOption> = emptyList(),
    val selectedProjectId: String? = null,
    val context: ReviewConfigContext? = null,
    val attempts: List<ReviewAttemptSignal> = emptyList(),
    val baseline: ReviewPolicyDraft? = null,
    val draft: ReviewPolicyDraft? = null,
    val writable: Boolean = false,
    val saving: Boolean = false,
    val saveError: ReviewConfigError? = null,
    val savedRevision: String? = null,
    val serverMayHaveChanged: Boolean = false,
) {
    val dirty: Boolean get() = draft != null && draft != baseline
    val accountBlockers: List<String>
        get() = draft?.let { d -> context?.status?.let { ReviewPolicyDrafts.accountBlockers(d, it) } }.orEmpty()
    val editable: Boolean
        get() = writable && capabilityAvailable == true && !loading && !saving &&
            context?.status?.let { it.supportsPolicyConfig && it.parseIssues.isEmpty() } == true
    val parallelSelectable: Boolean
        get() = editable && context?.status?.let(ReviewPolicyDrafts::parallelSelectable) == true
    val requiresReload: Boolean
        get() = saveError?.code in RELOAD_REQUIRED_CODES
    val canSave: Boolean
        get() = editable && !requiresReload && accountBlockers.isEmpty() && draft?.slots?.isNotEmpty() == true &&
            (dirty || context?.status?.stackConflict == true)

    private companion object {
        val RELOAD_REQUIRED_CODES = setOf("review_revision_conflict", "saved_policy_unconfirmed")
    }
}

@HiltViewModel
class ReviewConfigViewModel @Inject constructor(
    private val repository: ReviewConfigRepository,
) : ViewModel() {
    private val _state = MutableStateFlow(ReviewConfigUiState())
    val state: StateFlow<ReviewConfigUiState> = _state.asStateFlow()
    private var host: HostProfile? = null
    private var entry: String? = null
    private var job: Job? = null

    private fun sameHost(a: HostProfile?, b: HostProfile?): Boolean =
        a != null && b != null && a.id == b.id && a.baseUrl == b.baseUrl && a.scope == b.scope

    fun bind(host: HostProfile?, writable: Boolean, entry: String? = null) {
        val reentered = entry != this.entry
        this.entry = entry
        if (sameHost(host, this.host) && _state.value.hostId != null) {
            this.host = host
            _state.update { it.copy(writable = writable) }
            if (!reentered) return
            val current = _state.value
            if (current.dirty || current.saving) _state.update { it.copy(serverMayHaveChanged = true) } else reload()
            return
        }
        this.host = host
        job?.cancel()
        _state.value = ReviewConfigUiState(hostId = host?.id, writable = writable)
        if (host != null) loadOverview(host, refresh = false)
    }

    fun leave(entry: String) {
        if (entry == this.entry) this.entry = null
    }

    private fun loadOverview(host: HostProfile, refresh: Boolean) {
        _state.update { it.copy(loading = true, loadError = null) }
        job = viewModelScope.launch {
            repository.overview(host).onSuccess { overview ->
                if (!sameHost(this@ReviewConfigViewModel.host, host)) return@onSuccess
                val selected = _state.value.selectedProjectId?.takeIf { id -> overview.projects.any { it.id == id } }
                    ?: overview.projects.firstOrNull()?.id
                _state.update {
                    it.copy(
                        loading = false,
                        capabilityAvailable = overview.capabilityAvailable,
                        capabilityReason = overview.capabilityReason,
                        projects = overview.projects,
                        selectedProjectId = selected,
                        attempts = selected?.let { id -> overview.attempts[id] }.orEmpty(),
                    )
                }
                if (overview.capabilityAvailable && selected != null) loadProject(host, selected, refresh, overview.providers)
                else _state.update { it.copy(context = null, baseline = null, draft = null) }
            }.onFailure { error ->
                if (sameHost(this@ReviewConfigViewModel.host, host)) {
                    _state.update {
                        it.copy(loading = false, capabilityAvailable = null, capabilityReason = null, loadError = error.message ?: "불러오지 못했습니다.")
                    }
                }
            }
        }
    }

    private suspend fun loadProject(host: HostProfile, projectId: String, refresh: Boolean, providers: ProviderDirectory) {
        _state.update { it.copy(loading = true, loadError = null) }
        repository.load(host, projectId, refresh).onSuccess { context ->
            if (!sameHost(this.host, host) || _state.value.selectedProjectId != projectId) return@onSuccess
            val status = context.status.copy(providers = providers)
            val draft = ReviewPolicyDrafts.fromStatus(status)
            _state.update { it.copy(loading = false, context = context.copy(status = status), baseline = draft, draft = draft, saveError = null, serverMayHaveChanged = false) }
        }.onFailure { error ->
            if (sameHost(this.host, host) && _state.value.selectedProjectId == projectId) {
                _state.update { it.copy(loading = false, loadError = error.message ?: "불러오지 못했습니다.") }
            }
        }
    }

    fun selectProject(projectId: String) {
        val host = host ?: return
        if (_state.value.saving || projectId == _state.value.selectedProjectId) return
        job?.cancel()
        _state.update { it.copy(selectedProjectId = projectId, context = null, baseline = null, draft = null, saveError = null, savedRevision = null) }
        loadOverview(host, refresh = false)
    }

    fun reload() {
        val host = host ?: return
        if (_state.value.saving) return
        job?.cancel()
        _state.update { it.copy(saveError = null, savedRevision = null, serverMayHaveChanged = false) }
        loadOverview(host, refresh = true)
    }

    private fun edit(transform: (ReviewPolicyDraft) -> ReviewPolicyDraft) {
        if (!_state.value.editable) return
        _state.update { s -> s.draft?.let { s.copy(draft = transform(it), savedRevision = null) } ?: s }
    }

    fun setParallel(parallel: Boolean) {
        if (parallel && !_state.value.parallelSelectable) return
        edit { ReviewPolicyDrafts.setParallel(it, parallel) }
    }

    fun setMaxRounds(rounds: Int) {
        val status = _state.value.context?.status ?: return
        edit { ReviewPolicyDrafts.setMaxRounds(it, status, rounds) }
    }

    fun addSlot() {
        val status = _state.value.context?.status ?: return
        edit { ReviewPolicyDrafts.addSlot(it, status) }
    }

    fun removeSlot(slotIndex: Int) = edit { ReviewPolicyDrafts.removeSlot(it, slotIndex) }

    fun addBackup(slotIndex: Int) {
        val status = _state.value.context?.status ?: return
        edit { ReviewPolicyDrafts.addBackup(it, slotIndex, status) }
    }

    fun moveBackup(slotIndex: Int, backupIndex: Int, direction: ReviewDirection) =
        edit { ReviewPolicyDrafts.moveBackup(it, slotIndex, backupIndex, direction) }

    fun removeBackup(slotIndex: Int, backupIndex: Int) = edit { ReviewPolicyDrafts.removeBackup(it, slotIndex, backupIndex) }

    fun editCandidate(
        slotIndex: Int,
        backupIndex: Int?,
        provider: String? = null,
        accountId: String? = null,
        model: String? = null,
        effort: String? = null,
    ) {
        val status = _state.value.context?.status ?: return
        val patch: (ReviewCandidate) -> ReviewCandidate = { ReviewPolicyDrafts.patchCandidate(it, status, provider, accountId, model, effort) }
        edit { draft ->
            if (backupIndex == null) ReviewPolicyDrafts.updatePrimary(draft, slotIndex, patch)
            else ReviewPolicyDrafts.updateBackup(draft, slotIndex, backupIndex, patch)
        }
    }

    fun save() {
        val host = host ?: return
        val snapshot = _state.value
        val projectId = snapshot.selectedProjectId ?: return
        val draft = snapshot.draft ?: return
        if (!snapshot.canSave) return
        job?.cancel()
        _state.update { it.copy(saving = true, saveError = null, savedRevision = null) }
        val launched = viewModelScope.launch(start = CoroutineStart.LAZY) {
            val self = coroutineContext[Job]
            try {
                persist(host, projectId, draft, self)
            } finally {
                if (job === self) _state.update { if (it.saving) it.copy(saving = false) else it }
            }
        }
        job = launched
        launched.start()
    }

    private suspend fun persist(host: HostProfile, projectId: String, draft: ReviewPolicyDraft, self: Job?) {
        val gate = repository.overview(host)
        if (job !== self || !sameHost(this@ReviewConfigViewModel.host, host) || _state.value.selectedProjectId != projectId) return
        val overview = gate.getOrNull()
        if (overview == null || !overview.capabilityAvailable) {
            _state.update {
                it.copy(
                    saving = false,
                    capabilityAvailable = overview?.let { false },
                    capabilityReason = overview?.capabilityReason,
                    loadError = gate.exceptionOrNull()?.let { error -> error.message ?: "불러오지 못했습니다." },
                )
            }
            return
        }
        val result = repository.save(host, projectId, draft)
        if (job !== self || !sameHost(this@ReviewConfigViewModel.host, host) || _state.value.selectedProjectId != projectId) return
        result.onSuccess { outcome ->
            when (outcome) {
                is ReviewSaveOutcome.Saved -> if (outcome.status.policy?.slots.isNullOrEmpty() || outcome.status.parseIssues.isNotEmpty()) {
                    _state.update {
                        it.copy(saving = false, saveError = ReviewPolicyDrafts.describeError("saved_policy_unconfirmed", outcome.status.revision.orEmpty()))
                    }
                } else {
                    val status = outcome.status.copy(providers = overview.providers)
                    val baseline = ReviewPolicyDrafts.fromStatus(status)
                    _state.update {
                        it.copy(
                            saving = false,
                            context = it.context?.copy(status = status),
                            baseline = baseline,
                            draft = baseline,
                            savedRevision = outcome.status.revision ?: "",
                            serverMayHaveChanged = false,
                        )
                    }
                }
                is ReviewSaveOutcome.Rejected -> _state.update { it.copy(saving = false, saveError = outcome.error) }
            }
        }.onFailure { error ->
            _state.update {
                it.copy(saving = false, saveError = ReviewPolicyDrafts.describeError("request_failed", error.message ?: "요청을 처리하지 못했습니다."))
            }
        }
    }
}
