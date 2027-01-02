package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.BotChecklistSnapshot
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardMetricDraft
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotMemoryDraft
import com.agentflow.mobile.core.model.BotMemoryNote
import com.agentflow.mobile.core.model.BotPageBundle
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.BotToneSnapshot
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.domain.repository.BotParityRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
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
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.supervisorScope

internal fun isCrossProjectBot(
    botProjectId: String?,
    currentHostProjectId: String?,
): Boolean {
    val botProject = botProjectId?.trim()?.takeIf { it.isNotEmpty() } ?: return false
    val currentProject = currentHostProjectId?.trim()?.takeIf { it.isNotEmpty() } ?: return false
    return botProject != currentProject
}

@Immutable
data class BotParityUiState(
    val hostId: String? = null,
    val botId: String? = null,
    val writable: Boolean = false,
    val estopActive: Boolean = false,
    val crossProjectBlocked: Boolean = false,
    val hostMode: HostMode = HostMode.NORMAL,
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
) {
    val dashboardMutationBlockedReason: String?
        get() = when {
            !writable -> "보기 권한 연결에서는 대시보드를 바꿀 수 없어요."
            estopActive -> "긴급 정지가 켜져 있어 대시보드를 바꿀 수 없어요."
            hostMode == HostMode.BOOT_HOLD -> "컴퓨터가 재개 대기 상태라 대시보드를 바꿀 수 없어요."
            hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING -> "호스트 점검 중이라 대시보드를 바꿀 수 없어요."
            hostMode == HostMode.UNKNOWN -> "호스트 상태를 확인할 수 없어 대시보드를 바꿀 수 없어요."
            crossProjectBlocked -> "다른 프로젝트에 속한 봇의 대시보드는 여기서 바꿀 수 없어요."
            else -> null
        }

    val canMutateDashboard: Boolean
        get() = dashboardMutationBlockedReason == null
}

@HiltViewModel
class BotParityViewModel private constructor(
    private val repository: BotParityRepository,
    private val pageEvents: () -> Flow<DeskRealtimeEvent>,
) : ViewModel() {
    @Inject
    constructor(
        repository: BotParityRepository,
        realtime: DeskRealtimeRepository,
    ) : this(repository, realtime::observePersonalEvents)

    constructor(repository: BotParityRepository) : this(repository, { emptyFlow() })

    private val _state = MutableStateFlow(BotParityUiState())
    val state: StateFlow<BotParityUiState> = _state.asStateFlow()
    private val pageWatch = OpenBotPageWatch(viewModelScope, repository, pageEvents, _state)

    private var boundHost: HostProfile? = null
    private var boundBotId: String? = null
    private var bindingGeneration: Long = 0L
    private var loadGeneration: Long = 0L
    private var dashboardEdits: Long = 0L
    private var memoryEdits: Long = 0L
    private var loadJob: Job? = null
    private var memoryReloadJob: Job? = null
    private var dashboardReloadJob: Job? = null
    private var checklistLoadGeneration: Long = 0L
    private var checklistLoadJob: Job? = null
    private var pendingConfirmPreviewSha: String? = null
    private var pendingConfirmRequestId: String? = null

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
        memoryReloadJob?.cancel()
        dashboardReloadJob?.cancel()
        checklistLoadJob?.cancel()
        pageWatch.stop()
        pendingConfirmPreviewSha = null
        pendingConfirmRequestId = null
        val sameHost = boundHost == host
        val carriedEstop = if (sameHost) _state.value.estopActive else false
        val carriedHostMode = if (sameHost) _state.value.hostMode else HostMode.NORMAL
        boundHost = host
        boundBotId = cleanBot
        val writable = host != null && ParityPermissionPolicy.isWritable(host.scope)
        _state.value = BotParityUiState(
            hostId = host?.id,
            botId = cleanBot,
            writable = writable,
            estopActive = carriedEstop,
            hostMode = carriedHostMode,
            checklistBlockId = cleanBlock,
        )
        if (host != null && cleanBot != null) {
            refreshAll()
        }
    }

    fun updateDashboardGuards(
        estopActive: Boolean,
        crossProjectBlocked: Boolean = false,
        hostMode: HostMode = HostMode.NORMAL,
    ) {
        if (_state.value.estopActive == estopActive &&
            _state.value.crossProjectBlocked == crossProjectBlocked &&
            _state.value.hostMode == hostMode
        ) {
            return
        }
        _state.update {
            it.copy(
                estopActive = estopActive,
                crossProjectBlocked = crossProjectBlocked,
                hostMode = hostMode,
            )
        }
    }

    fun clear() {
        bindingGeneration++
        loadGeneration++
        checklistLoadGeneration++
        loadJob?.cancel()
        memoryReloadJob?.cancel()
        dashboardReloadJob?.cancel()
        checklistLoadJob?.cancel()
        pageWatch.stop()
        pendingConfirmPreviewSha = null
        pendingConfirmRequestId = null
        boundHost = null
        boundBotId = null
        _state.value = BotParityUiState()
    }

    fun onRealtimeEvent(event: DeskRealtimeEvent) {
        val botId = boundBotId ?: return
        when (event) {
            is DeskRealtimeEvent.BotMemoryChanged -> {
                if (event.botId == botId) reloadMemory()
            }
            is DeskRealtimeEvent.BotDashboardChanged -> {
                if (event.botId == botId) reloadDashboardSilently()
            }
            is DeskRealtimeEvent.Reconnected -> {
                if (event.reason != "ws_connected") {
                    reloadMemory()
                    reloadDashboardSilently()
                }
            }
            else -> Unit
        }
    }

    private fun reloadDashboardSilently() {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        val expectedBinding = bindingGeneration
        val editsBefore = dashboardEdits
        dashboardReloadJob?.cancel()
        dashboardReloadJob = viewModelScope.launch {
            val dashRes = repository.loadDashboard(host, botId)
            if (!isCurrentBinding(expectedBinding, host, botId) || dashboardEdits != editsBefore) return@launch
            dashRes.onSuccess { dash ->
                _state.update {
                    it.copy(dashboard = dash, dashboardError = null, dashboardRevoked = false)
                }
            }.onFailure { err ->
                if ((err as? ParityFailureException)?.isGone == true) {
                    _state.update {
                        it.copy(dashboard = null, dashboardRevoked = true, dashboardError = err.message)
                    }
                }
            }
        }
    }

    fun reloadMemory() {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        val expectedBinding = bindingGeneration
        val editsBefore = memoryEdits
        memoryReloadJob?.cancel()
        memoryReloadJob = viewModelScope.launch {
            val memRes = repository.loadMemory(host, botId, includeInactive = true)
            if (!isCurrentBinding(expectedBinding, host, botId) || memoryEdits != editsBefore) return@launch
            memRes.onSuccess { notes ->
                _state.update { it.copy(memoryNotes = notes.toImmutableList()) }
            }.onFailure { err ->
                _state.update { it.copy(memoryError = err.message) }
            }
        }
    }

    fun adoptLatestMemoryRev(noteId: String) {
        val draft = _state.value.memoryDraft ?: return
        val targetId = draft.noteId ?: noteId
        val latest = _state.value.memoryNotes.firstOrNull { it.noteId == targetId }
        if (latest == null) {
            _state.update {
                it.copy(
                    memoryError = "최신 목록에 이 기억이 없어요. 새 기억으로 저장하거나 닫아 주세요.",
                    memoryConflict = true,
                )
            }
            return
        }
        if (latest.status != "active") {
            _state.update {
                it.copy(
                    memoryError = "이 기억의 최신 상태가 '${latest.status}'라서 덮어쓸 수 없어요.",
                    memoryConflict = true,
                )
            }
            return
        }
        _state.update {
            it.copy(
                memoryDraft = draft.copy(
                    expectedRev = latest.rev,
                    expectedBodySha256 = latest.bodySha256,
                ),
                memoryConflict = false,
                memoryError = null,
            )
        }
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
        val editsBefore = dashboardEdits
        val memoryEditsBefore = memoryEdits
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
                supervisorScope {
                    launch {
                        val toneRes = repository.loadTone(host, botId)
                        if (!isCurrentLoad(expectedBinding, expectedLoad, host, botId)) return@launch
                        toneRes.onSuccess { tone ->
                            _state.update { it.copy(tone = tone, toneError = null) }
                        }.onFailure { err ->
                            _state.update { it.copy(toneError = err.message) }
                        }
                    }

                    launch {
                        val pagesRes = repository.loadPages(host, botId)
                        if (!isCurrentLoad(expectedBinding, expectedLoad, host, botId)) return@launch
                        pagesRes.onSuccess { pages ->
                            _state.update { it.copy(pages = pages.toImmutableList(), pagesError = null) }
                        }.onFailure { err ->
                            _state.update { it.copy(pagesError = err.message) }
                        }
                    }

                    launch {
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
                    }

                    launch {
                        val memRes = repository.loadMemory(host, botId, includeInactive = true)
                        if (!isCurrentLoad(expectedBinding, expectedLoad, host, botId)) return@launch
                        if (memoryEdits == memoryEditsBefore) memRes.onSuccess { notes ->
                            _state.update { it.copy(memoryNotes = notes.toImmutableList(), memoryError = null) }
                        }.onFailure { err ->
                            _state.update { it.copy(memoryError = err.message) }
                        }
                    }

                    if (checklistBlockId != null) {
                        launch {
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
                val asked = askedNow()
                repository.loadPageBundle(host, botId, pageId).onSuccess { bundle ->
                    if (isCurrentBinding(expectedBinding, host, botId)) {
                        val marked = bundle.markedFrom(asked)
                        _state.update { it.copy(selectedPageBundle = marked, pagesError = null) }
                        pageWatch.watch(host, botId, pageId)
                    }
                }.onFailure { err ->
                    if (isCurrentBinding(expectedBinding, host, botId)) {
                        val failure = err as? ParityFailureException
                        val closePage = failure?.isGone == true ||
                            failure?.httpStatus == 401 ||
                            failure?.httpStatus == 403
                        val errorText = when (failure?.httpStatus) {
                            401 -> "인증이 만료되어 미리보기를 닫았습니다. 다시 연결해 주세요."
                            403 -> "접근 권한이 없어 미리보기를 닫았습니다."
                            else -> err.message
                        }
                        if (closePage && _state.value.selectedPageBundle?.page?.pageId == pageId) {
                            pageWatch.stop()
                        }
                        _state.update {
                            it.copy(
                                selectedPageBundle = if (closePage && it.selectedPageBundle?.page?.pageId == pageId) {
                                    null
                                } else {
                                    it.selectedPageBundle
                                },
                                pagesError = errorText,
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
        pageWatch.stop()
        _state.update { it.copy(selectedPageBundle = null) }
    }

    fun recheckOpenPage() = pageWatch.recheck()

    fun pageVisible(shown: Boolean) = pageWatch.visible(shown)

    fun expireOpenPage(pageId: String) = pageWatch.expire(pageId)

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
                        if (_state.value.selectedPageBundle == null) pageWatch.stop()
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

    fun previewDashboardGoalAndFirstMilestone(goal: String, milestoneTitle: String) {
        val active = _state.value.dashboard as? BotDashboardSnapshot.Active
        val baseLayout = active?.preview?.layout ?: active?.confirmed?.layout
        val existingMilestones = baseLayout?.milestones ?: active?.milestones.orEmpty()
        val nextMilestones = if (existingMilestones.isEmpty()) {
            listOf(
                BotDashboardMilestoneDraft(
                    milestoneId = "ms-1",
                    title = milestoneTitle,
                    status = "planned",
                ),
            )
        } else {
            existingMilestones.mapIndexed { index, item ->
                BotDashboardMilestoneDraft(
                    milestoneId = item.milestoneId,
                    title = if (index == 0) milestoneTitle else item.title,
                    status = if (item.status == "completed" || item.status == "done") "in_progress" else item.status,
                    evidenceLinks = item.evidenceLinks,
                )
            }
        }
        previewDashboard(
            goal = goal,
            milestones = nextMilestones,
            widgets = baseLayout?.widgets?.takeIf { it.isNotEmpty() },
            staleAfterSec = baseLayout?.staleAfterSec ?: active?.staleAfterSec,
        )
    }

    fun previewDashboard(
        goal: String,
        milestones: List<BotDashboardMilestoneDraft>,
        widgets: List<String>? = null,
        staleAfterSec: Long? = null,
    ) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.canMutateDashboard || _state.value.mutatingDashboard) return
        val cleanGoal = goal.trim()
        val cleanMilestones = milestones.mapNotNull { draft ->
            val title = draft.title.trim()
            val id = draft.milestoneId.trim().ifBlank { "ms-1" }
            if (title.isEmpty()) null else draft.copy(milestoneId = id, title = title)
        }
        if (cleanGoal.isEmpty() || cleanMilestones.isEmpty()) {
            _state.update { it.copy(dashboardError = "목표와 단계 제목을 모두 입력해 주세요.") }
            return
        }
        val expectedBinding = bindingGeneration
        dashboardEdits++
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null, noticeMessage = null) }
        viewModelScope.launch {
            try {
                repository.previewDashboard(host, botId, cleanGoal, cleanMilestones, widgets, staleAfterSec)
                    .onSuccess { dash ->
                        if (isCurrentBinding(expectedBinding, host, botId)) {
                            pendingConfirmPreviewSha = null
                            pendingConfirmRequestId = null
                            _state.update {
                                it.copy(
                                    dashboard = dash,
                                    dashboardError = null,
                                    dashboardRevoked = false,
                                    noticeMessage = "대시보드 미리보기를 만들었습니다. 확정해야 반영됩니다.",
                                )
                            }
                        }
                    }.onFailure { err ->
                        showDashboardFailure(expectedBinding, host, botId, err)
                    }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    dashboardEdits++
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    fun confirmDashboard(previewSha256: String, requestId: String? = null) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.canMutateDashboard || _state.value.mutatingDashboard) return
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
        dashboardEdits++
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null, noticeMessage = null) }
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
                        showDashboardFailure(expectedBinding, host, botId, err)
                    }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    dashboardEdits++
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    fun recordMetric(
        metricId: String,
        label: String,
        rawValue: String,
        unit: String,
    ) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.canMutateDashboard || _state.value.mutatingDashboard) return
        val cleanId = metricId.trim()
        if (cleanId.isEmpty()) {
            _state.update { it.copy(dashboardError = "지표 ID를 입력해 주세요.") }
            return
        }
        val cleanRawValue = rawValue.trim()
        val parsedValue: Double? = if (cleanRawValue.isEmpty()) {
            null
        } else {
            val number = cleanRawValue.toDoubleOrNull()
            if (number == null || !number.isFinite()) {
                _state.update { it.copy(dashboardError = "지표 값은 숫자로 입력하거나 비워 두세요.") }
                return
            }
            number
        }
        val expectedBinding = bindingGeneration
        dashboardEdits++
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null, noticeMessage = null) }
        viewModelScope.launch {
            try {
                val draft = BotDashboardMetricDraft(
                    metricId = cleanId,
                    label = label.trim().ifBlank { cleanId },
                    value = parsedValue,
                    unit = unit.trim(),
                )
                repository.recordDashboardMetrics(host, botId, listOf(draft))
                    .onSuccess { updatedMetrics ->
                        if (isCurrentBinding(expectedBinding, host, botId)) {
                            val refreshed = repository.loadDashboard(host, botId)
                            if (isCurrentBinding(expectedBinding, host, botId)) {
                                val nextDashboard = refreshed.getOrNull()
                                    ?: (_state.value.dashboard as? BotDashboardSnapshot.Active)
                                        ?.copy(metrics = updatedMetrics)
                                _state.update {
                                    it.copy(
                                        dashboard = nextDashboard ?: it.dashboard,
                                        dashboardError = null,
                                        dashboardRevoked = false,
                                        noticeMessage = "지표를 저장했습니다.",
                                    )
                                }
                            }
                        }
                    }.onFailure { err ->
                        showDashboardFailure(expectedBinding, host, botId, err)
                    }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    dashboardEdits++
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    fun deleteDashboard() {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.canMutateDashboard || _state.value.mutatingDashboard) return
        val expectedBinding = bindingGeneration
        dashboardEdits++
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null, noticeMessage = null) }
        viewModelScope.launch {
            try {
                repository.deleteDashboard(host, botId)
                    .onSuccess { deleted ->
                        if (isCurrentBinding(expectedBinding, host, botId)) {
                            pendingConfirmPreviewSha = null
                            pendingConfirmRequestId = null
                            _state.update {
                                it.copy(
                                    dashboard = deleted,
                                    dashboardError = null,
                                    dashboardRevoked = false,
                                    noticeMessage = "대시보드를 삭제했습니다. 필요하면 복구할 수 있습니다.",
                                )
                            }
                        }
                    }.onFailure { err ->
                        showDashboardFailure(expectedBinding, host, botId, err)
                    }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    dashboardEdits++
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    fun restoreDashboard() {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.canMutateDashboard || _state.value.mutatingDashboard) return
        val expectedBinding = bindingGeneration
        dashboardEdits++
        _state.update { it.copy(mutatingDashboard = true, dashboardError = null, noticeMessage = null) }
        viewModelScope.launch {
            try {
                repository.restoreDashboard(host, botId)
                    .onSuccess { restored ->
                        if (isCurrentBinding(expectedBinding, host, botId)) {
                            _state.update {
                                it.copy(
                                    dashboard = restored,
                                    dashboardError = null,
                                    dashboardRevoked = false,
                                    noticeMessage = "삭제된 대시보드를 복구했습니다.",
                                )
                            }
                        }
                    }.onFailure { err ->
                        showDashboardFailure(expectedBinding, host, botId, err)
                    }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    dashboardEdits++
                    _state.update { it.copy(mutatingDashboard = false) }
                }
            }
        }
    }

    fun confirmDecision(shown: BotDashboardDecisionItem) {
        val host = boundHost ?: return
        val botId = boundBotId ?: return
        if (!_state.value.canMutateDashboard || _state.value.mutatingDashboard) return
        val expectedBinding = bindingGeneration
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
                val items = (latest as? BotDashboardSnapshot.Active)?.decisionItems.orEmpty()
                val position = items.indices.filter { items[it].looksLike(shown) }.singleOrNull()
                if (position == null || shown.status != "open") {
                    _state.update { it.copy(dashboardError = whyDecisionCannotBeConfirmed(shown, items)) }
                    return@launch
                }
                val expectedVersion = (latest as? BotDashboardSnapshot.Active)?.decisionsVersion
                val updated = repository.updateDecisions(
                    host,
                    botId,
                    items.mapIndexed { index, item ->
                        BotDashboardDecisionDraft(
                            itemId = item.itemId,
                            title = item.title,
                            reason = item.reason,
                            status = if (index == position) "resolved" else item.status,
                            evidenceLinks = item.evidenceLinks,
                        )
                    },
                    expectedDecisionsVersion = expectedVersion,
                ).getOrElse { err ->
                    if (isDecisionsConflict(err)) {
                        showDecisionsAgain(expectedBinding, host, botId)
                    } else {
                        showDashboardFailure(expectedBinding, host, botId, err)
                    }
                    return@launch
                }
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    _state.update { current ->
                        val active = current.dashboard as? BotDashboardSnapshot.Active
                        current.copy(
                            dashboard = active?.copy(
                                decisionItems = updated,
                                decisionsVersion = null,
                            ) ?: current.dashboard,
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

    private fun BotDashboardDecisionItem.looksLike(shown: BotDashboardDecisionItem): Boolean =
        status == shown.status && hasSameContent(shown)

    private fun BotDashboardDecisionItem.hasSameContent(shown: BotDashboardDecisionItem): Boolean =
        itemId == shown.itemId && title == shown.title && reason == shown.reason && evidenceLinks == shown.evidenceLinks

    private fun whyDecisionCannotBeConfirmed(
        shown: BotDashboardDecisionItem,
        latest: List<BotDashboardDecisionItem>,
    ): String {
        val sameNumber = latest.filter { it.itemId == shown.itemId }
        return when {
            sameNumber.isEmpty() -> "그 사이 없어진 항목이에요. 목록을 새로 불러왔어요."
            shown.status == "open" && sameNumber.any { it.looksLike(shown) } ->
                "내용까지 똑같은 항목이 둘 이상이라 어느 것인지 알 수 없어 바꾸지 않았어요. 컴퓨터에서 제목을 다르게 적어 새로 더하면 그 항목은 정할 수 있어요."
            sameNumber.any { it.hasSameContent(shown) } || sameNumber.all { it.status != shown.status } ->
                "그 사이 정해졌거나 상태가 바뀐 항목이에요. 목록을 새로 불러왔어요."
            else -> "그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요."
        }
    }

    private suspend fun showDecisionsAgain(expectedBinding: Long, host: HostProfile, botId: String) {
        if (!isCurrentBinding(expectedBinding, host, botId)) return
        val latest = repository.loadDashboard(host, botId).getOrElse { err ->
            if (!isCurrentBinding(expectedBinding, host, botId)) return
            val gone = (err as? ParityFailureException)?.isGone == true
            _state.update {
                it.copy(
                    dashboard = if (gone) null else it.dashboard,
                    dashboardRevoked = gone,
                    dashboardError = when {
                        gone -> err.message
                        isLostOnTheWay(err) -> DECISION_CONFLICT_NOT_READ_AGAIN
                        else -> err.message
                    },
                )
            }
            return
        }
        if (!isCurrentBinding(expectedBinding, host, botId)) return
        _state.update {
            it.copy(
                dashboard = latest,
                dashboardRevoked = false,
                dashboardError = DECISION_CONFLICT_SHOWN_AGAIN,
            )
        }
    }

    private fun isDecisionsConflict(err: Throwable): Boolean {
        val failure = err as? ParityFailureException ?: return false
        return (failure.httpStatus == 409 || failure.isConflict) &&
            failure.code.trim().lowercase() == "dashboard_decisions_conflict"
    }

    private fun isLostOnTheWay(err: Throwable): Boolean {
        val failure = err as? ParityFailureException ?: return false
        val status = failure.httpStatus
        return failure.code == "network_error" ||
            (status != null && status in 500..599) ||
            failure.code.lowercase() in DECISION_SERVER_FAILURE_CODES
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
        memoryEdits++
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
                    memoryEdits++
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
        memoryEdits++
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
                        val refreshed = if (conflict) {
                            repository.loadMemory(host, botId, includeInactive = true).getOrNull()
                        } else {
                            null
                        }
                        if (isCurrentBinding(expectedBinding, host, botId)) {
                            _state.update { current ->
                                current.copy(
                                    memoryNotes = refreshed?.toImmutableList() ?: current.memoryNotes,
                                    memoryConflict = conflict,
                                    memoryError = err.message,
                                )
                            }
                        }
                    }
                }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    memoryEdits++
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
        memoryEdits++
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
                        val refreshed = if (conflict) {
                            repository.loadMemory(host, botId, includeInactive = true).getOrNull()
                        } else {
                            null
                        }
                        if (isCurrentBinding(expectedBinding, host, botId)) {
                            _state.update { current ->
                                current.copy(
                                    memoryNotes = refreshed?.toImmutableList() ?: current.memoryNotes,
                                    memoryConflict = conflict,
                                    memoryError = err.message,
                                )
                            }
                        }
                    }
                }
            } finally {
                if (isCurrentBinding(expectedBinding, host, botId)) {
                    memoryEdits++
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

private const val DECISION_CONFLICT_SHOWN_AGAIN =
    "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요."
private const val DECISION_CONFLICT_NOT_READ_AGAIN =
    "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 불러오지 못했으니 새로 고친 뒤 다시 눌러 주세요."
private val DECISION_SERVER_FAILURE_CODES = setOf(
    "database_error",
    "internal_error",
    "http_500",
    "http_502",
    "http_503",
    "http_504",
)
