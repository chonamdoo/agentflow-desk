package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.BotChecklistSnapshot
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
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
import java.util.UUID
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableSet
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

private const val WATCHED_NUMBER_LABEL_LIMIT = 120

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
    val numberDraft: String? = null,
    val numberError: String? = null,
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
    private var bindingGeneration: Long = 0L
    private var loadGeneration: Long = 0L
    private var dashboardEdits: Long = 0L
    private var loadJob: Job? = null
    private var checklistLoadGeneration: Long = 0L
    private var checklistLoadJob: Job? = null
    private var pendingConfirmPreviewSha: String? = null
    private var pendingConfirmRequestId: String? = null
    private var pendingNumber: Pair<String, String>? = null
    private val messageChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = messageChannel.receiveAsFlow()

    fun bind(host: HostProfile?, botId: String?, checklistBlockId: String? = null) {
        val cleanBot = botId?.trim()?.takeIf { it.isNotEmpty() }
        val cleanBlock = checklistBlockId?.trim()?.takeIf { it.isNotEmpty() }
        val sameBinding = boundHost == host && boundBotId == cleanBot
        if (sameBinding) {
            if (cleanBlock != null && cleanBlock != _state.value.checklistBlockId) {
                selectChecklistBlock(cleanBlock)
            }
            return
        }
        bindingGeneration++
        loadGeneration++
        checklistLoadGeneration++
        loadJob?.cancel()
        checklistLoadJob?.cancel()
        pendingConfirmPreviewSha = null
        pendingConfirmRequestId = null
        pendingNumber = null
        boundHost = host
        boundBotId = cleanBot
        val writable = host != null && ParityPermissionPolicy.isWritable(host.scope)
        _state.value = BotParityUiState(
            hostId = host?.id,
            botId = cleanBot,
            writable = writable,
            checklistBlockId = cleanBlock,
        )
        if (host != null && cleanBot != null) {
            refreshAll()
        }
    }

    fun clear() {
        bindingGeneration++
        loadGeneration++
        checklistLoadGeneration++
        loadJob?.cancel()
        checklistLoadJob?.cancel()
        pendingConfirmPreviewSha = null
        pendingConfirmRequestId = null
        pendingNumber = null
        boundHost = null
        boundBotId = null
        _state.value = BotParityUiState()
    }

    private fun isCurrentBinding(expectedBinding: Long, host: HostProfile, botId: String): Boolean =
        bindingGeneration == expectedBinding && boundHost == host && boundBotId == botId

    private fun isCurrentLoad(
        expectedBinding: Long,
        expectedLoad: Long,
        host: HostProfile,
        botId: String,
    ): Boolean =
        isCurrentBinding(expectedBinding, host, botId) && loadGeneration == expectedLoad

    private fun isMemoryVersionConflict(err: Throwable): Boolean {
        val parity = err as? ParityFailureException ?: return false
        return parity.isConflict && parity.code != "invalid_note_status"
    }

    fun refreshAll() {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        val expectedBinding = bindingGeneration
        val expectedLoad = ++loadGeneration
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
            try {
                val toneRes = repository.loadTone(host, botId)
                if (!isCurrentLoad(expectedBinding, expectedLoad, host, botId)) return@launch
                toneRes.onSuccess { tone ->
                    _state.update { it.copy(tone = tone, toneError = null) }
                }.onFailure { err ->
                    _state.update { it.copy(toneError = err.message) }
                }

                val pagesRes = repository.loadPages(host, botId)
                if (!isCurrentLoad(expectedBinding, expectedLoad, host, botId)) return@launch
                pagesRes.onSuccess { pages ->
                    _state.update { it.copy(pages = pages.toImmutableList(), pagesError = null) }
                }.onFailure { err ->
                    _state.update { it.copy(pagesError = err.message) }
                }

                val editsBefore = dashboardEdits
                val dashRes = repository.loadDashboard(host, botId)
                if (!isCurrentLoad(expectedBinding, expectedLoad, host, botId)) return@launch
                if (dashboardEdits == editsBefore) dashRes.onSuccess { dash ->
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
                if (!isCurrentLoad(expectedBinding, expectedLoad, host, botId)) return@launch
                memRes.onSuccess { notes ->
                    _state.update { it.copy(memoryNotes = notes.toImmutableList(), memoryError = null) }
                }.onFailure { err ->
                    _state.update { it.copy(memoryError = err.message) }
                }

                if (checklistBlockId != null) {
                    val checklistRes = repository.loadChecklist(host, botId, checklistBlockId)
                    if (!isCurrentLoad(expectedBinding, expectedLoad, host, botId)) return@launch
                    if (_state.value.checklistBlockId == checklistBlockId) {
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
                }
            } finally {
                if (isCurrentLoad(expectedBinding, expectedLoad, host, botId)) {
                    _state.update { it.copy(loading = false) }
                }
            }
        }
    }

    fun attemptToneUpdate(fileName: String, content: String) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        val expectedBinding = bindingGeneration
        viewModelScope.launch {
            repository.updateTone(host, botId, fileName, content).onSuccess { updated ->
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    _state.update { it.copy(tone = updated, toneError = null) }
                }
            }.onFailure { err ->
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    _state.update { it.copy(toneError = err.message) }
                }
            }
        }
    }

    fun openPageBundle(pageId: String) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (pageId in _state.value.busyPageIds) return
        val expectedBinding = bindingGeneration
        _state.update { it.copy(busyPageIds = (it.busyPageIds + pageId).toImmutableSet(), pagesError = null) }
        viewModelScope.launch {
            try {
                repository.loadPageBundle(host, botId, pageId).onSuccess { bundle ->
                    if (isCurrentBinding(expectedBinding, host, botId)) {
                        _state.update { it.copy(selectedPageBundle = bundle, pagesError = null) }
                    }
                }.onFailure { err ->
                    if (isCurrentBinding(expectedBinding, host, botId)) {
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
                if (isCurrentBinding(expectedBinding, host, botId)) {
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
        val expectedBinding = bindingGeneration
        _state.update { it.copy(busyPageIds = (it.busyPageIds + pageId).toImmutableSet(), pagesError = null) }
        viewModelScope.launch {
            try {
                repository.revokePage(host, botId, pageId).onSuccess { updated ->
                    if (isCurrentBinding(expectedBinding, host, botId)) {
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
                    if (isCurrentBinding(expectedBinding, host, botId)) {
                        _state.update { it.copy(pagesError = err.message) }
                    }
                }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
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
        val expectedBinding = bindingGeneration
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null) }
        viewModelScope.launch {
            try {
                repository.previewDashboard(host, botId, goal, milestones, widgets, staleAfterSec)
                    .onSuccess { dash ->
                        if (isCurrentBinding(expectedBinding, host, botId)) {
                            pendingConfirmPreviewSha = null
                            pendingConfirmRequestId = null
                            _state.update {
                                it.copy(dashboard = dash, dashboardError = null, dashboardRevoked = false)
                            }
                        }
                    }.onFailure { err ->
                        if (isCurrentBinding(expectedBinding, host, botId)) {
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
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    fun confirmDashboard(previewSha256: String, requestId: String? = null) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || _state.value.mutatingDashboard) return
        val expectedBinding = bindingGeneration
        val cleanSha = previewSha256.trim()
        val effectiveRequestId = requestId?.trim()?.takeIf { it.isNotEmpty() }
            ?: if (pendingConfirmPreviewSha == cleanSha && pendingConfirmRequestId != null) {
                pendingConfirmRequestId!!
            } else {
                UUID.randomUUID().toString().also {
                    pendingConfirmPreviewSha = cleanSha
                    pendingConfirmRequestId = it
                }
            }
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null) }
        viewModelScope.launch {
            try {
                repository.confirmDashboard(host, botId, cleanSha, effectiveRequestId, null)
                    .onSuccess {
                        if (isCurrentBinding(expectedBinding, host, botId)) {
                            pendingConfirmPreviewSha = null
                            pendingConfirmRequestId = null
                            val refreshed = repository.loadDashboard(host, botId)
                            if (isCurrentBinding(expectedBinding, host, botId)) {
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
                        if (isCurrentBinding(expectedBinding, host, botId)) {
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
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    fun editNumberDraft(text: String?) {
        _state.update { it.copy(numberDraft = text?.take(WATCHED_NUMBER_LABEL_LIMIT), numberError = null) }
    }

    fun addWatchedNumber() {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || _state.value.mutatingDashboard) return
        val label = _state.value.numberDraft?.trim() ?: return
        if (label.isEmpty()) {
            _state.update { it.copy(numberError = "지켜볼 숫자를 써 주세요.") }
            return
        }
        val metricId = pendingNumber?.takeIf { it.first == label }?.second
            ?: "n${System.currentTimeMillis()}-${UUID.randomUUID()}"
        pendingNumber = label to metricId
        val expectedBinding = bindingGeneration
        dashboardEdits++
        _state.update { it.copy(mutatingDashboard = true, numberError = null, dashboardError = null) }
        viewModelScope.launch {
            try {
                repository.addWatchedNumber(host, botId, metricId, label).getOrElse { err ->
                    showNumberFailure(expectedBinding, host, botId, err)
                    return@launch
                }
                if (!isCurrentBinding(expectedBinding, host, botId)) return@launch
                pendingNumber = null
                _state.update { it.copy(numberDraft = null) }
                messageChannel.trySend("지켜볼 숫자를 추가했어요.")
                val latest = repository.loadDashboard(host, botId).getOrElse { err ->
                    showDashboardFailure(expectedBinding, host, botId, err)
                    return@launch
                }
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    _state.update { it.copy(dashboard = latest) }
                }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    dashboardEdits++
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    private fun showNumberFailure(expectedBinding: Long, host: HostProfile, botId: String, err: Throwable) {
        if (!isCurrentBinding(expectedBinding, host, botId)) return
        if ((err as? ParityFailureException)?.isGone == true || _state.value.numberDraft == null) {
            showDashboardFailure(expectedBinding, host, botId, err)
            return
        }
        _state.update { it.copy(numberError = err.message) }
    }

    fun confirmDecision(itemId: String) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || _state.value.mutatingDashboard) return
        val expectedBinding = bindingGeneration
        val shown = _state.value.decisionItem(itemId)
        dashboardEdits++
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null, noticeMessage = null) }
        viewModelScope.launch {
            try {
                val latest = repository.loadDashboard(host, botId).getOrElse { err ->
                    showDashboardFailure(expectedBinding, host, botId, err)
                    return@launch
                }
                if (!isCurrentBinding(expectedBinding, host, botId)) return@launch
                _state.update { it.copy(dashboard = latest) }
                val active = latest as? BotDashboardSnapshot.Active
                val items = active?.decisionItems.orEmpty()
                val changed = whyDecisionCannotBeConfirmed(shown, items.filter { it.itemId == itemId })
                if (changed != null) {
                    _state.update { it.copy(dashboardError = changed) }
                    return@launch
                }
                val updated = repository.updateDecisions(
                    host,
                    botId,
                    items.map { item ->
                        BotDashboardDecisionDraft(
                            itemId = item.itemId,
                            title = item.title,
                            reason = item.reason,
                            status = if (item.itemId == itemId) "resolved" else item.status,
                            evidenceLinks = item.evidenceLinks,
                        )
                    },
                    active?.decisionsVersion,
                ).getOrElse { err ->
                    if (BotDecisionConflict.matches(err)) {
                        showDecisionsAgain(expectedBinding, host, botId)
                    } else {
                        showDashboardFailure(expectedBinding, host, botId, err)
                    }
                    return@launch
                }
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    _state.update { current ->
                        val shownNow = current.dashboard as? BotDashboardSnapshot.Active
                        current.copy(
                            dashboard = shownNow?.copy(decisionItems = updated.items, decisionsVersion = updated.version)
                                ?: current.dashboard,
                        )
                    }
                }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    dashboardEdits++
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    private suspend fun showDecisionsAgain(expectedBinding: Long, host: HostProfile, botId: String) {
        val latest = repository.loadDashboard(host, botId).getOrElse { err ->
            showDashboardFailure(expectedBinding, host, botId, err)
            if (isCurrentBinding(expectedBinding, host, botId) && !_state.value.dashboardRevoked) {
                _state.update { it.copy(dashboardError = BotDecisionConflict.NOT_READ_AGAIN) }
            }
            return
        }
        if (!isCurrentBinding(expectedBinding, host, botId)) return
        _state.update { it.copy(dashboard = latest, dashboardError = BotDecisionConflict.SHOWN_AGAIN) }
    }

    private fun BotParityUiState.decisionItem(itemId: String): BotDashboardDecisionItem? =
        (dashboard as? BotDashboardSnapshot.Active)?.decisionItems?.firstOrNull { it.itemId == itemId }

    private fun whyDecisionCannotBeConfirmed(
        shown: BotDashboardDecisionItem?,
        found: List<BotDashboardDecisionItem>,
    ): String? = when {
        found.isEmpty() -> "그 사이 없어진 항목이에요. 목록을 새로 불러왔어요."
        found.size > 1 -> "번호가 같은 항목이 둘 이상 있어 바꾸지 않았어요. 컴퓨터에서 확인해 주세요."
        found.single().status != "open" -> "그 사이 정해졌거나 상태가 바뀐 항목이에요. 목록을 새로 불러왔어요."
        found.single().let { it.title != shown?.title || it.reason != shown.reason || it.evidenceLinks != shown.evidenceLinks } ->
            "그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요."
        else -> null
    }

    private fun showDashboardFailure(expectedBinding: Long, host: HostProfile, botId: String, err: Throwable) {
        if (!isCurrentBinding(expectedBinding, host, botId)) return
        val gone = (err as? ParityFailureException)?.isGone == true
        _state.update {
            it.copy(
                dashboard = if (gone) null else it.dashboard,
                dashboardRevoked = gone,
                dashboardError = err.message,
            )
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
        val expectedBinding = bindingGeneration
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
                    if (isCurrentBinding(expectedBinding, host, botId)) {
                        val reloaded = repository.loadMemory(host, botId, includeInactive = true)
                        if (isCurrentBinding(expectedBinding, host, botId)) {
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
                    if (isCurrentBinding(expectedBinding, host, botId)) {
                        val conflict = isMemoryVersionConflict(err)
                        val refreshed = if (conflict) {
                            repository.loadMemory(host, botId, includeInactive = true).getOrNull()
                        } else {
                            null
                        }
                        if (isCurrentBinding(expectedBinding, host, botId)) {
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
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    _state.update { it.copy(mutatingMemory = false) }
                }
            }
        }
    }

    fun approveMemoryProposal(
        note: BotMemoryNote,
        editedTitle: String? = null,
        editedBody: String? = null,
    ) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || _state.value.mutatingMemory) return
        val expectedBinding = bindingGeneration
        val changedTitle = editedTitle?.takeIf { it != note.title }
        val changedBody = editedBody?.takeIf { it != note.body }
        val draft = BotMemoryDraft(
            noteId = note.noteId,
            title = changedTitle ?: note.title,
            body = changedBody ?: note.body,
            pinned = note.pinned,
            priority = note.priority,
            scopeRef = note.scopeRef,
            expectedRev = note.rev,
            expectedBodySha256 = note.bodySha256,
            editedTitle = changedTitle,
            editedBody = changedBody,
        )
        _state.update { it.copy(mutatingMemory = true, memoryError = null, memoryConflict = false) }
        viewModelScope.launch {
            try {
                repository.approveMemory(host, botId, note.noteId, draft).onSuccess {
                    if (isCurrentBinding(expectedBinding, host, botId)) {
                        val reloaded = repository.loadMemory(host, botId, includeInactive = true)
                        if (isCurrentBinding(expectedBinding, host, botId)) {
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
                    if (isCurrentBinding(expectedBinding, host, botId)) {
                        val conflict = isMemoryVersionConflict(err)
                        _state.update { it.copy(memoryConflict = conflict, memoryError = err.message) }
                    }
                }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    _state.update { it.copy(mutatingMemory = false) }
                }
            }
        }
    }

    fun forgetMemory(note: BotMemoryNote) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.writable || _state.value.mutatingMemory) return
        val expectedBinding = bindingGeneration
        _state.update { it.copy(mutatingMemory = true, memoryError = null, memoryConflict = false) }
        viewModelScope.launch {
            try {
                repository.forgetMemory(host, botId, note.noteId, note.rev).onSuccess {
                    if (isCurrentBinding(expectedBinding, host, botId)) {
                        val reloaded = repository.loadMemory(host, botId, includeInactive = true)
                        if (isCurrentBinding(expectedBinding, host, botId)) {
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
                    if (isCurrentBinding(expectedBinding, host, botId)) {
                        val conflict = isMemoryVersionConflict(err)
                        _state.update { it.copy(memoryConflict = conflict, memoryError = err.message) }
                    }
                }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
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
        val expectedBinding = bindingGeneration
        val expectedChecklistLoad = ++checklistLoadGeneration
        checklistLoadJob?.cancel()
        _state.update {
            it.copy(
                checklistBlockId = cleanBlock,
                checklist = null,
                checklistUnavailable = false,
                checklistError = null,
            )
        }
        checklistLoadJob = viewModelScope.launch {
            repository.loadChecklist(host, botId, cleanBlock).onSuccess { snap ->
                if (isCurrentBinding(expectedBinding, host, botId) &&
                    checklistLoadGeneration == expectedChecklistLoad &&
                    _state.value.checklistBlockId == cleanBlock
                ) {
                    _state.update {
                        it.copy(
                            checklist = snap,
                            checklistUnavailable = false,
                            checklistError = null,
                        )
                    }
                }
            }.onFailure { err ->
                if (isCurrentBinding(expectedBinding, host, botId) &&
                    checklistLoadGeneration == expectedChecklistLoad &&
                    _state.value.checklistBlockId == cleanBlock
                ) {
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
        val expectedBinding = bindingGeneration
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
                        if (isCurrentBinding(expectedBinding, host, botId) &&
                            _state.value.checklistBlockId == blockId
                        ) {
                            _state.update { it.copy(checklist = updated, checklistError = null) }
                        }
                    }.onFailure { err ->
                        if (isCurrentBinding(expectedBinding, host, botId) &&
                            _state.value.checklistBlockId == blockId
                        ) {
                            val conflict = (err as? ParityFailureException)?.isConflict == true
                            if (conflict) {
                                val refreshed = repository.loadChecklist(host, botId, blockId).getOrNull()
                                if (isCurrentBinding(expectedBinding, host, botId) &&
                                    _state.value.checklistBlockId == blockId
                                ) {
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
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    _state.update {
                        it.copy(busyChecklistItemIds = (it.busyChecklistItemIds - itemId).toImmutableSet())
                    }
                }
            }
        }
    }
}
