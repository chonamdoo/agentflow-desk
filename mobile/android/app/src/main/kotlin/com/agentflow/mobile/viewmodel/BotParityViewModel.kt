package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.BotChecklistSnapshot
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotMemoryDraft
import com.agentflow.mobile.core.model.BotMemoryNote
import com.agentflow.mobile.core.model.BotPageBundle
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.BotToneSnapshot
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.domain.repository.BotParityRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableSet
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@Immutable
data class BotParityUiState(
    val hostId: String? = null,
    val botId: String? = null,
    val writable: Boolean = false,
    val loading: Boolean = false,
    val tone: BotToneSnapshot? = null,
    val toneError: String? = null,
    val pages: ImmutableList<BotPageSummary> = persistentListOf(),
    val selectedPageBundle: BotPageBundle? = null,
    val pagesError: String? = null,
    val busyPageIds: ImmutableSet<String> = persistentSetOf(),
    val dashboard: BotDashboardSnapshot? = null,
    val dashboardError: String? = null,
    val dashboardRevoked: Boolean = false,
    val mutatingDashboard: Boolean = false,
    val memoryNotes: ImmutableList<BotMemoryNote> = persistentListOf(),
    val memoryDraft: BotMemoryDraft? = null,
    val memoryError: String? = null,
    val memoryConflict: Boolean = false,
    val mutatingMemory: Boolean = false,
    val checklist: BotChecklistSnapshot? = null,
    val checklistBlockId: String? = null,
    val availableChecklistBlockIds: ImmutableList<String> = persistentListOf(),
    val checklistUnavailable: Boolean = false,
    val checklistError: String? = null,
    val busyChecklistItemIds: ImmutableSet<String> = persistentSetOf(),
    val noticeMessage: String? = null,
)

@HiltViewModel
class BotParityViewModel @Inject constructor(
    private val repository: BotParityRepository,
) : ViewModel() {
    private val _state = MutableStateFlow(BotParityUiState())
    val state: StateFlow<BotParityUiState> = _state.asStateFlow()

    private var boundHost: HostProfile? = null
    private var boundBotId: String? = null
    private var generation: Long = 0L
    private var loadJob: Job? = null

    fun bind(host: HostProfile?, botId: String?, checklistBlockId: String? = null) {
        val cleanBot = botId?.trim()?.takeIf { it.isNotEmpty() }
        val sameBinding = boundHost == host && boundBotId == cleanBot
        if (sameBinding && checklistBlockId == _state.value.checklistBlockId) return
        generation++
        loadJob?.cancel()
        boundHost = host
        boundBotId = cleanBot
        val writable = host != null && ParityPermissionPolicy.isWritable(host.scope)
        _state.value = BotParityUiState(
            hostId = host?.id,
            botId = cleanBot,
            writable = writable,
            checklistBlockId = checklistBlockId?.trim()?.takeIf { it.isNotEmpty() },
        )
        if (host != null && cleanBot != null) {
            refreshAll()
        }
    }

    fun clear() {
        generation++
        loadJob?.cancel()
        boundHost = null
        boundBotId = null
        _state.value = BotParityUiState()
    }

    private fun isCurrent(expectedGen: Long, host: HostProfile, botId: String): Boolean =
        generation == expectedGen && boundHost == host && boundBotId == botId

    fun refreshAll() {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        val expectedGen = ++generation
        loadJob?.cancel()
        val checklistBlockId = _state.value.checklistBlockId
        _state.update {
            it.copy(
                loading = true,
                toneError = null,
                pagesError = null,
                dashboardError = null,
                memoryError = null,
                checklistError = null,
                noticeMessage = null,
            )
        }
        loadJob = viewModelScope.launch {
            val toneRes = repository.loadTone(host, botId)
            if (!isCurrent(expectedGen, host, botId)) return@launch
            toneRes.onSuccess { tone ->
                _state.update { it.copy(tone = tone, toneError = null) }
            }.onFailure { err ->
                _state.update { it.copy(toneError = err.message) }
            }

            val pagesRes = repository.loadPages(host, botId)
            if (!isCurrent(expectedGen, host, botId)) return@launch
            pagesRes.onSuccess { pages ->
                _state.update { it.copy(pages = pages.toImmutableList(), pagesError = null) }
            }.onFailure { err ->
                _state.update { it.copy(pagesError = err.message) }
            }

            val dashRes = repository.loadDashboard(host, botId)
            if (!isCurrent(expectedGen, host, botId)) return@launch
            dashRes.onSuccess { dash ->
                _state.update {
                    it.copy(dashboard = dash, dashboardError = null, dashboardRevoked = false)
                }
            }.onFailure { err ->
                val gone = (err as? ParityFailureException)?.isGone == true
                _state.update {
                    it.copy(
                        dashboard = if (gone) null else it.dashboard,
                        dashboardRevoked = gone,
                        dashboardError = err.message,
                    )
                }
            }

            val memRes = repository.loadMemory(host, botId, includeInactive = true)
            if (!isCurrent(expectedGen, host, botId)) return@launch
            memRes.onSuccess { notes ->
                _state.update { it.copy(memoryNotes = notes.toImmutableList(), memoryError = null) }
            }.onFailure { err ->
                _state.update { it.copy(memoryError = err.message) }
            }

            if (checklistBlockId != null) {
                val checklistRes = repository.loadChecklist(host, botId, checklistBlockId)
                if (!isCurrent(expectedGen, host, botId)) return@launch
                checklistRes.onSuccess { snap ->
                    _state.update {
                        it.copy(
                            checklist = snap,
                            checklistUnavailable = false,
                            checklistError = null,
                        )
                    }
                }.onFailure { err ->
                    val capUnavailable = (err as? ParityFailureException)?.isCapabilityUnavailable == true
                    _state.update {
                        it.copy(
                            checklist = if (capUnavailable) null else it.checklist,
                            checklistUnavailable = capUnavailable,
                            checklistError = err.message,
                        )
                    }
                }
            }

            _state.update { it.copy(loading = false) }
        }
    }

    fun attemptToneUpdate(fileName: String, content: String) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        val expectedGen = generation
        viewModelScope.launch {
            repository.updateTone(host, botId, fileName, content).onSuccess { updated ->
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update { it.copy(tone = updated, toneError = null) }
                }
            }.onFailure { err ->
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update { it.copy(toneError = err.message) }
                }
            }
        }
    }

    fun openPageBundle(pageId: String) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (pageId in _state.value.busyPageIds) return
        val expectedGen = generation
        _state.update { it.copy(busyPageIds = (it.busyPageIds + pageId).toImmutableSet(), pagesError = null) }
        viewModelScope.launch {
            try {
                repository.loadPageBundle(host, botId, pageId).onSuccess { bundle ->
                    if (isCurrent(expectedGen, host, botId)) {
                        _state.update { it.copy(selectedPageBundle = bundle, pagesError = null) }
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, botId)) {
                        val gone = (err as? ParityFailureException)?.isGone == true
                        _state.update {
                            it.copy(
                                selectedPageBundle = if (gone && it.selectedPageBundle?.page?.pageId == pageId) {
                                    null
                                } else {
                                    it.selectedPageBundle
                                },
                                pagesError = err.message,
                            )
                        }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update { it.copy(busyPageIds = (it.busyPageIds - pageId).toImmutableSet()) }
                }
            }
        }
    }

    fun closePageBundle() {
        _state.update { it.copy(selectedPageBundle = null) }
    }

    fun revokePage(pageId: String) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || pageId in _state.value.busyPageIds) return
        val expectedGen = generation
        _state.update { it.copy(busyPageIds = (it.busyPageIds + pageId).toImmutableSet(), pagesError = null) }
        viewModelScope.launch {
            try {
                repository.revokePage(host, botId, pageId).onSuccess { updated ->
                    if (isCurrent(expectedGen, host, botId)) {
                        _state.update { current ->
                            current.copy(
                                pages = current.pages.map {
                                    if (it.pageId == updated.pageId) updated else it
                                }.toImmutableList(),
                                selectedPageBundle = if (current.selectedPageBundle?.page?.pageId == pageId) {
                                    null
                                } else {
                                    current.selectedPageBundle
                                },
                                noticeMessage = "자료를 철회했습니다.",
                            )
                        }
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, botId)) {
                        _state.update { it.copy(pagesError = err.message) }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update { it.copy(busyPageIds = (it.busyPageIds - pageId).toImmutableSet()) }
                }
            }
        }
    }

    fun previewDashboard(
        goal: String,
        milestones: List<BotDashboardMilestoneDraft>,
        widgets: List<String>? = null,
        staleAfterSec: Long? = null,
    ) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || _state.value.mutatingDashboard) return
        val expectedGen = generation
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null) }
        viewModelScope.launch {
            try {
                repository.previewDashboard(host, botId, goal, milestones, widgets, staleAfterSec)
                    .onSuccess { dash ->
                        if (isCurrent(expectedGen, host, botId)) {
                            _state.update {
                                it.copy(dashboard = dash, dashboardError = null, dashboardRevoked = false)
                            }
                        }
                    }.onFailure { err ->
                        if (isCurrent(expectedGen, host, botId)) {
                            val gone = (err as? ParityFailureException)?.isGone == true
                            _state.update {
                                it.copy(
                                    dashboard = if (gone) null else it.dashboard,
                                    dashboardRevoked = gone,
                                    dashboardError = err.message,
                                )
                            }
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    fun confirmDashboard(previewSha256: String, requestId: String? = null) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || _state.value.mutatingDashboard) return
        val expectedGen = generation
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null) }
        viewModelScope.launch {
            try {
                repository.confirmDashboard(host, botId, previewSha256, requestId, null)
                    .onSuccess {
                        if (isCurrent(expectedGen, host, botId)) {
                            val refreshed = repository.loadDashboard(host, botId)
                            if (isCurrent(expectedGen, host, botId)) {
                                refreshed.onSuccess { dash ->
                                    _state.update {
                                        it.copy(
                                            dashboard = dash,
                                            dashboardError = null,
                                            dashboardRevoked = false,
                                            noticeMessage = "대시보드를 확정했습니다.",
                                        )
                                    }
                                }.onFailure { err ->
                                    _state.update { it.copy(dashboardError = err.message) }
                                }
                            }
                        }
                    }.onFailure { err ->
                        if (isCurrent(expectedGen, host, botId)) {
                            val gone = (err as? ParityFailureException)?.isGone == true
                            _state.update {
                                it.copy(
                                    dashboard = if (gone) null else it.dashboard,
                                    dashboardRevoked = gone,
                                    dashboardError = err.message,
                                )
                            }
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    fun updateDecisions(items: List<BotDashboardDecisionDraft>) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || _state.value.mutatingDashboard) return
        val expectedGen = generation
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null) }
        viewModelScope.launch {
            try {
                repository.updateDecisions(host, botId, items).onSuccess { updated ->
                    if (isCurrent(expectedGen, host, botId)) {
                        _state.update { current ->
                            val nextDash = (current.dashboard as? BotDashboardSnapshot.Active)
                                ?.copy(decisionItems = updated) ?: current.dashboard
                            current.copy(dashboard = nextDash, dashboardError = null)
                        }
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, botId)) {
                        _state.update { it.copy(dashboardError = err.message) }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    fun editMemoryDraft(draft: BotMemoryDraft?) {
        _state.update { it.copy(memoryDraft = draft, memoryConflict = false, memoryError = null) }
    }

    fun saveMemoryDraft() {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        val draft = _state.value.memoryDraft ?: return
        if (!_state.value.writable || _state.value.mutatingMemory) return
        val expectedGen = generation
        _state.update { it.copy(mutatingMemory = true, memoryError = null, memoryConflict = false) }
        viewModelScope.launch {
            try {
                val draftNoteId = draft.noteId
                val res = if (draftNoteId.isNullOrBlank()) {
                    repository.createMemory(host, botId, draft)
                } else {
                    repository.updateMemory(host, botId, draftNoteId, draft)
                }
                res.onSuccess {
                    if (isCurrent(expectedGen, host, botId)) {
                        val reloaded = repository.loadMemory(host, botId, includeInactive = true)
                        if (isCurrent(expectedGen, host, botId)) {
                            _state.update { current ->
                                current.copy(
                                    memoryNotes = reloaded.getOrNull()?.toImmutableList() ?: current.memoryNotes,
                                    memoryDraft = null,
                                    memoryError = null,
                                    memoryConflict = false,
                                    noticeMessage = "기억을 저장했습니다.",
                                )
                            }
                        }
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, botId)) {
                        val conflict = (err as? ParityFailureException)?.isConflict == true
                        val refreshed = if (conflict) {
                            repository.loadMemory(host, botId, includeInactive = true).getOrNull()
                        } else {
                            null
                        }
                        if (isCurrent(expectedGen, host, botId)) {
                            _state.update { current ->
                                current.copy(
                                    memoryNotes = refreshed?.toImmutableList() ?: current.memoryNotes,
                                    memoryDraft = draft,
                                    memoryConflict = conflict,
                                    memoryError = err.message,
                                )
                            }
                        }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update { it.copy(mutatingMemory = false) }
                }
            }
        }
    }

    fun approveMemoryProposal(note: BotMemoryNote) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || _state.value.mutatingMemory) return
        val expectedGen = generation
        val draft = BotMemoryDraft(
            noteId = note.noteId,
            title = note.title,
            body = note.body,
            pinned = note.pinned,
            priority = note.priority,
            scopeRef = note.scopeRef,
            expectedRev = note.rev,
            expectedBodySha256 = note.bodySha256,
        )
        _state.update { it.copy(mutatingMemory = true, memoryError = null, memoryConflict = false) }
        viewModelScope.launch {
            try {
                repository.approveMemory(host, botId, note.noteId, draft).onSuccess {
                    if (isCurrent(expectedGen, host, botId)) {
                        val reloaded = repository.loadMemory(host, botId, includeInactive = true)
                        if (isCurrent(expectedGen, host, botId)) {
                            _state.update { current ->
                                current.copy(
                                    memoryNotes = reloaded.getOrNull()?.toImmutableList() ?: current.memoryNotes,
                                    memoryError = null,
                                    noticeMessage = "기억 제안을 승인했습니다.",
                                )
                            }
                        }
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, botId)) {
                        val conflict = (err as? ParityFailureException)?.isConflict == true
                        _state.update { it.copy(memoryConflict = conflict, memoryError = err.message) }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update { it.copy(mutatingMemory = false) }
                }
            }
        }
    }

    fun forgetMemory(note: BotMemoryNote) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || _state.value.mutatingMemory) return
        val expectedGen = generation
        _state.update { it.copy(mutatingMemory = true, memoryError = null, memoryConflict = false) }
        viewModelScope.launch {
            try {
                repository.forgetMemory(host, botId, note.noteId, note.rev).onSuccess {
                    if (isCurrent(expectedGen, host, botId)) {
                        val reloaded = repository.loadMemory(host, botId, includeInactive = true)
                        if (isCurrent(expectedGen, host, botId)) {
                            _state.update { current ->
                                current.copy(
                                    memoryNotes = reloaded.getOrNull()?.toImmutableList() ?: current.memoryNotes,
                                    memoryError = null,
                                    noticeMessage = "기억을 삭제했습니다.",
                                )
                            }
                        }
                    }
                }.onFailure { err ->
                    if (isCurrent(expectedGen, host, botId)) {
                        val conflict = (err as? ParityFailureException)?.isConflict == true
                        _state.update { it.copy(memoryConflict = conflict, memoryError = err.message) }
                    }
                }
            } finally {
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update { it.copy(mutatingMemory = false) }
                }
            }
        }
    }

    fun syncChecklistBlockIds(blockIds: List<String>) {
        val valid = blockIds
            .map { it.trim() }
            .filter { ParityPermissionPolicy.isValidChecklistId(it) }
            .distinct()
            .toImmutableList()
        if (valid == _state.value.availableChecklistBlockIds) return
        _state.update { it.copy(availableChecklistBlockIds = valid) }
        if (_state.value.checklistBlockId == null && valid.isNotEmpty()) {
            selectChecklistBlock(valid.first())
        }
    }

    fun selectChecklistBlock(blockId: String) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        val cleanBlock = blockId.trim()
        if (!ParityPermissionPolicy.isValidChecklistId(cleanBlock)) {
            _state.update {
                it.copy(checklistError = "체크리스트 블록 ID는 영문/숫자/._:- 1~128자여야 합니다.")
            }
            return
        }
        val expectedGen = generation
        _state.update {
            it.copy(
                checklistBlockId = cleanBlock,
                checklist = null,
                checklistUnavailable = false,
                checklistError = null,
            )
        }
        viewModelScope.launch {
            repository.loadChecklist(host, botId, cleanBlock).onSuccess { snap ->
                if (isCurrent(expectedGen, host, botId) && _state.value.checklistBlockId == cleanBlock) {
                    _state.update {
                        it.copy(
                            checklist = snap,
                            checklistUnavailable = false,
                            checklistError = null,
                        )
                    }
                }
            }.onFailure { err ->
                if (isCurrent(expectedGen, host, botId) && _state.value.checklistBlockId == cleanBlock) {
                    val capUnavailable = (err as? ParityFailureException)?.isCapabilityUnavailable == true
                    _state.update {
                        it.copy(
                            checklist = null,
                            checklistUnavailable = capUnavailable,
                            checklistError = err.message,
                        )
                    }
                }
            }
        }
    }

    fun toggleChecklistItem(itemId: String, checked: Boolean, conversationId: String?) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        val blockId = _state.value.checklistBlockId ?: return
        if (!_state.value.writable || itemId in _state.value.busyChecklistItemIds) return
        val expectedGen = generation
        _state.update {
            it.copy(
                busyChecklistItemIds = (it.busyChecklistItemIds + itemId).toImmutableSet(),
                checklistError = null,
            )
        }
        viewModelScope.launch {
            try {
                repository.setChecklistItem(host, botId, blockId, itemId, checked, conversationId)
                    .onSuccess { updated ->
                        if (isCurrent(expectedGen, host, botId)) {
                            _state.update { it.copy(checklist = updated, checklistError = null) }
                        }
                    }.onFailure { err ->
                        if (isCurrent(expectedGen, host, botId)) {
                            val conflict = (err as? ParityFailureException)?.isConflict == true
                            if (conflict) {
                                val refreshed = repository.loadChecklist(host, botId, blockId).getOrNull()
                                if (isCurrent(expectedGen, host, botId)) {
                                    _state.update { current ->
                                        current.copy(
                                            checklist = refreshed ?: current.checklist,
                                            checklistError = err.message,
                                        )
                                    }
                                }
                            } else {
                                _state.update { it.copy(checklistError = err.message) }
                            }
                        }
                    }
            } finally {
                if (isCurrent(expectedGen, host, botId)) {
                    _state.update {
                        it.copy(busyChecklistItemIds = (it.busyChecklistItemIds - itemId).toImmutableSet())
                    }
                }
            }
        }
    }
}
