package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.ParsedScheduleDraft
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.core.model.SchedulePreviewRequest
import com.agentflow.mobile.core.model.SchedulePreviewState
import com.agentflow.mobile.core.model.ScheduleUpcomingItem
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.ui.screens.SchedulePreview
import dagger.hilt.android.lifecycle.HiltViewModel
import java.util.TimeZone
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableSet
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch

@Immutable
data class SchedulesUiState(
    val hostKey: String? = null,
    val isLoading: Boolean = false,
    val errorMessage: String? = null,
    val timezone: String = "",
    val routines: ImmutableList<BotRoutineSummary> = persistentListOf(),
    val upcoming: ImmutableList<ScheduleUpcomingItem> = persistentListOf(),
    val busyRoutineIds: ImmutableSet<String> = persistentSetOf(),
    val previewState: SchedulePreviewState = SchedulePreviewState(),
    val quickInput: String = "",
    val quickSelectedBotId: String = "",
    val quickDeepDrill: Boolean = false,
    val userToggledDeepDrill: Boolean = false,
    val isParsingQuickInput: Boolean = false,
    val parsedDraft: ParsedScheduleDraft? = null,
    val parsedSourceText: String? = null,
    val parsedDraftVersion: Int = 0,
    val parseErrorMessage: String? = null,
    val editorErrorMessage: String? = null,
    val editorErrorSeq: Int = 0,
    val detailErrorRoutineId: String? = null,
    val detailErrorMessage: String? = null,
    val isSubmittingQuickCreate: Boolean = false,
    val isSavingEditor: Boolean = false,
)

@HiltViewModel
class SchedulesViewModel @Inject constructor(
    private val botOperations: BotOperationsRepository,
) : ViewModel() {
    private val mutableState = MutableStateFlow(SchedulesUiState())
    val state: StateFlow<SchedulesUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val effects: Flow<String> = effectChannel.receiveAsFlow()

    private var refreshJob: Job? = null
    private var refreshGeneration: Long = 0L
    private var parseGeneration: Long = 0L
    private var hostGeneration: Long = 0L
    private var hasLoadedOnce: Boolean = false
    private val previewCoordinator = SchedulePreviewCoordinator(
        botOperations = botOperations,
        scope = viewModelScope,
        onStateChanged = { next ->
            mutableState.value = mutableState.value.copy(previewState = next)
        },
    )

    private fun localTzOffsetMinutes(): Int =
        TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 60_000

    fun bindHost(nextHostKey: String?) {
        if (nextHostKey == mutableState.value.hostKey) return
        hostGeneration += 1L
        refreshGeneration += 1L
        parseGeneration += 1L
        refreshJob?.cancel()
        refreshJob = null
        hasLoadedOnce = false
        previewCoordinator.onHostChanged()
        mutableState.value = SchedulesUiState(hostKey = nextHostKey)
    }

    fun requestPreview(
        request: SchedulePreviewRequest?,
        forceRetry: Boolean = false,
        debounceMs: Long = 250L,
    ) {
        previewCoordinator.request(request, forceRetry = forceRetry, debounceMs = debounceMs)
    }

    fun clearPreview() {
        previewCoordinator.clear()
    }

    fun onRealtimeEvent(event: DeskRealtimeEvent) {
        if (!hasLoadedOnce) return
        val shouldRefresh = when (event) {
            is DeskRealtimeEvent.ScheduleUpdated,
            is DeskRealtimeEvent.BotRoutineChanged,
            is DeskRealtimeEvent.AutomationChanged,
            -> true
            is DeskRealtimeEvent.Reconnected -> event.reason != "ws_connected"
            else -> false
        }
        if (shouldRefresh) refresh()
    }

    fun refresh() {
        hasLoadedOnce = true
        val reqHostGeneration = hostGeneration
        val generation = ++refreshGeneration
        refreshJob?.cancel()
        mutableState.value = mutableState.value.copy(isLoading = true, errorMessage = null)
        refreshJob = viewModelScope.launch {
            val result = botOperations.loadScheduleCalendar(localTzOffsetMinutes())
            if (reqHostGeneration != hostGeneration || generation != refreshGeneration) return@launch
            result
                .onSuccess { snapshot ->
                    if (reqHostGeneration != hostGeneration || generation != refreshGeneration) return@onSuccess
                    mutableState.value = mutableState.value.copy(
                        isLoading = false,
                        errorMessage = null,
                        timezone = snapshot.timezone,
                        routines = snapshot.routines,
                        upcoming = snapshot.upcoming,
                    )
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (reqHostGeneration != hostGeneration || generation != refreshGeneration) return@onFailure
                    mutableState.value = mutableState.value.copy(
                        isLoading = false,
                        errorMessage = err.message ?: "스케줄을 불러오지 못했습니다",
                    )
                }
        }
    }

    fun updateQuickInput(text: String) {
        parseGeneration += 1
        val cur = mutableState.value
        val autoDeepDrill = text.contains("딥드릴") ||
            text.contains("딥 드릴") ||
            text.contains("deep drill", ignoreCase = true)
        val resetToggle = text.isBlank()
        mutableState.value = cur.copy(
            quickInput = text,
            isParsingQuickInput = false,
            quickDeepDrill = when {
                resetToggle -> false
                cur.userToggledDeepDrill -> cur.quickDeepDrill
                autoDeepDrill -> true
                else -> false
            },
            userToggledDeepDrill = if (resetToggle) false else cur.userToggledDeepDrill,
            parsedDraft = null,
            parsedSourceText = null,
            parseErrorMessage = null,
        )
    }

    fun selectQuickBot(botId: String) {
        mutableState.value = mutableState.value.copy(quickSelectedBotId = botId)
    }

    fun setQuickDeepDrill(enabled: Boolean) {
        mutableState.value = mutableState.value.copy(
            quickDeepDrill = enabled,
            userToggledDeepDrill = true,
        )
    }

    fun parseQuickInput() {
        val text = mutableState.value.quickInput.trim()
        if (text.isEmpty() || mutableState.value.isParsingQuickInput) return
        val reqHostGeneration = hostGeneration
        val generation = ++parseGeneration
        mutableState.value = mutableState.value.copy(
            isParsingQuickInput = true,
            parseErrorMessage = null,
        )
        viewModelScope.launch {
            botOperations.parseNaturalLanguageSchedule(text, localTzOffsetMinutes())
                .onSuccess { draft ->
                    if (reqHostGeneration != hostGeneration || generation != parseGeneration) return@onSuccess
                    val latest = mutableState.value
                    if (latest.quickInput.trim() != text) return@onSuccess
                    val nextDeepDrill = if (latest.userToggledDeepDrill) {
                        latest.quickDeepDrill
                    } else {
                        draft.deepDrill
                    }
                    mutableState.value = latest.copy(
                        isParsingQuickInput = false,
                        parsedDraft = draft,
                        parsedSourceText = text,
                        parsedDraftVersion = latest.parsedDraftVersion + 1,
                        parseErrorMessage = null,
                        quickDeepDrill = nextDeepDrill,
                    )
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (reqHostGeneration != hostGeneration || generation != parseGeneration) return@onFailure
                    val message = err.message ?: "스케줄 문장을 해석하지 못했습니다"
                    mutableState.value = mutableState.value.copy(
                        isParsingQuickInput = false,
                        parseErrorMessage = message,
                    )
                    effectChannel.trySend(message)
                }
        }
    }

    fun submitQuickCreate(fallbackBotId: String) {
        val cur = mutableState.value
        val text = cur.quickInput.trim()
        val targetBotId = cur.quickSelectedBotId.ifBlank { fallbackBotId }
        if (text.isEmpty() || targetBotId.isBlank() || cur.isSubmittingQuickCreate) return
        val reqHostGeneration = hostGeneration
        mutableState.value = cur.copy(isSubmittingQuickCreate = true)
        viewModelScope.launch {
            val reusableDraft = cur.parsedDraft?.takeIf { cur.parsedSourceText == text }
            val parsed = reusableDraft ?: botOperations
                .parseNaturalLanguageSchedule(text, localTzOffsetMinutes())
                .getOrElse { err ->
                    if (err is CancellationException) throw err
                    if (reqHostGeneration != hostGeneration) return@launch
                    mutableState.value = mutableState.value.copy(isSubmittingQuickCreate = false)
                    effectChannel.trySend(err.message ?: "스케줄 문장을 해석하지 못했습니다")
                    return@launch
                }
            if (reqHostGeneration != hostGeneration) return@launch
            val latest = mutableState.value
            val effectiveDeepDrill = if (latest.userToggledDeepDrill) {
                latest.quickDeepDrill
            } else {
                parsed.deepDrill || latest.quickDeepDrill
            }
            val parsedTz = parsed.timezone
                ?.let(SchedulePreview::normalizeTimezone)
                ?.takeIf(SchedulePreview::isValidIanaTimezone)
            val calendarTz = SchedulePreview.normalizeTimezone(latest.timezone)
                .takeIf(SchedulePreview::isValidIanaTimezone)
            val resolvedTimezone = SchedulePreview.deviceDefaultIanaTimezone()
                ?: parsedTz
                ?: calendarTz
            if (resolvedTimezone == null) {
                val message = "알 수 없는 시간대입니다. '+ 새 일정'에서 지역을 직접 선택해 주세요."
                mutableState.value = latest.copy(
                    isSubmittingQuickCreate = false,
                    parseErrorMessage = message,
                )
                effectChannel.trySend(message)
                return@launch
            }
            val spec = RoutineWriteSpec(
                title = parsed.title.ifBlank { text.take(60) },
                promptMd = parsed.promptMd.ifBlank { text },
                scheduleMode = parsed.scheduleMode,
                timeOfDay = parsed.timeOfDay?.let { SchedulePreview.normalizeTimeOfDay(it) ?: it },
                daysOfWeek = parsed.daysOfWeek.takeIf { it.isNotEmpty() },
                dayOfMonth = parsed.dayOfMonth,
                intervalMinutes = parsed.intervalMinutes,
                intervalHours = parsed.intervalHours,
                cron = parsed.cron,
                timezone = resolvedTimezone,
                timezoneRule = "local",
                deepDrill = effectiveDeepDrill,
                paused = true,
                includeTimezoneRule = true,
            )
            botOperations.createRoutine(targetBotId, spec)
                .onSuccess {
                    if (reqHostGeneration != hostGeneration) return@onSuccess
                    mutableState.value = mutableState.value.copy(
                        isSubmittingQuickCreate = false,
                        quickInput = "",
                        parsedDraft = null,
                        parsedSourceText = null,
                        parseErrorMessage = null,
                        quickDeepDrill = false,
                        userToggledDeepDrill = false,
                    )
                    effectChannel.trySend("새 스케줄을 일시 멈춤 상태로 등록했습니다")
                    refresh()
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (reqHostGeneration != hostGeneration) return@onFailure
                    val message = err.message ?: "스케줄을 만들지 못했습니다"
                    mutableState.value = mutableState.value.copy(
                        isSubmittingQuickCreate = false,
                        parseErrorMessage = message,
                    )
                    effectChannel.trySend(message)
                }
        }
    }

    fun createRoutine(botId: String, spec: RoutineWriteSpec, onDone: () -> Unit = {}) {
        if (mutableState.value.isSavingEditor) return
        val reqHostGeneration = hostGeneration
        val pausedSpec = spec.copy(
            paused = true,
            timezoneRule = "local",
            includeTimezoneRule = true,
        )
        mutableState.value = mutableState.value.copy(
            isSavingEditor = true,
            editorErrorMessage = null,
        )
        viewModelScope.launch {
            botOperations.createRoutine(botId, pausedSpec)
                .onSuccess {
                    if (reqHostGeneration != hostGeneration) return@onSuccess
                    parseGeneration += 1
                    previewCoordinator.clear()
                    mutableState.value = mutableState.value.copy(
                        isSavingEditor = false,
                        editorErrorMessage = null,
                        quickInput = "",
                        isParsingQuickInput = false,
                        parsedDraft = null,
                        parsedSourceText = null,
                        parseErrorMessage = null,
                        quickDeepDrill = false,
                        userToggledDeepDrill = false,
                    )
                    effectChannel.trySend("새 일정을 일시 멈춤 상태로 추가했습니다")
                    onDone()
                    refresh()
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (reqHostGeneration != hostGeneration) return@onFailure
                    val message = err.message ?: "스케줄을 만들지 못했습니다"
                    mutableState.value = mutableState.value.copy(
                        isSavingEditor = false,
                        editorErrorMessage = message,
                        editorErrorSeq = mutableState.value.editorErrorSeq + 1,
                    )
                    effectChannel.trySend(message)
                }
        }
    }

    fun updateRoutine(
        botId: String,
        routineId: String,
        spec: RoutineWriteSpec,
        onDone: () -> Unit = {},
    ) {
        if (mutableState.value.isSavingEditor) return
        val reqHostGeneration = hostGeneration
        mutableState.value = mutableState.value.copy(
            isSavingEditor = true,
            editorErrorMessage = null,
        )
        viewModelScope.launch {
            botOperations.updateRoutine(botId, routineId, spec)
                .onSuccess {
                    if (reqHostGeneration != hostGeneration) return@onSuccess
                    previewCoordinator.clear()
                    mutableState.value = mutableState.value.copy(
                        isSavingEditor = false,
                        editorErrorMessage = null,
                    )
                    effectChannel.trySend("스케줄을 수정했습니다")
                    onDone()
                    refresh()
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (reqHostGeneration != hostGeneration) return@onFailure
                    val message = err.message ?: "스케줄을 수정하지 못했습니다"
                    mutableState.value = mutableState.value.copy(
                        isSavingEditor = false,
                        editorErrorMessage = message,
                        editorErrorSeq = mutableState.value.editorErrorSeq + 1,
                        detailErrorRoutineId = if (!spec.includeMetadata) routineId else mutableState.value.detailErrorRoutineId,
                        detailErrorMessage = if (!spec.includeMetadata) message else mutableState.value.detailErrorMessage,
                    )
                    effectChannel.trySend(message)
                }
        }
    }

    fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) {
        if (routineId in mutableState.value.busyRoutineIds) return
        val reqHostGeneration = hostGeneration
        mutableState.value = mutableState.value.copy(
            busyRoutineIds = (mutableState.value.busyRoutineIds + routineId).toImmutableSet(),
            detailErrorRoutineId = if (mutableState.value.detailErrorRoutineId == routineId) null else mutableState.value.detailErrorRoutineId,
            detailErrorMessage = if (mutableState.value.detailErrorRoutineId == routineId) null else mutableState.value.detailErrorMessage,
        )
        viewModelScope.launch {
            botOperations.toggleRoutinePaused(botId, routineId, paused)
                .onSuccess { updated ->
                    if (reqHostGeneration != hostGeneration) return@onSuccess
                    val nextList = mutableState.value.routines.map {
                        if (it.routineId == routineId && it.botId == botId) {
                            it.copy(
                                botName = updated.botName.ifBlank { it.botName },
                                paused = updated.paused,
                                state = updated.state.ifBlank { if (updated.paused) "paused" else "enabled" },
                                scheduleSummary = updated.scheduleSummary ?: it.scheduleSummary,
                                nextRunAtEpochMs = updated.nextRunAtEpochMs ?: it.nextRunAtEpochMs,
                                deepDrill = updated.deepDrill || it.deepDrill,
                            )
                        } else {
                            it
                        }
                    }.toImmutableList()
                    mutableState.value = mutableState.value.copy(
                        routines = nextList,
                        busyRoutineIds = (mutableState.value.busyRoutineIds - routineId).toImmutableSet(),
                    )
                    effectChannel.trySend(if (paused) "스케줄을 일시 멈춤했습니다" else "스케줄을 다시 켰습니다")
                    refresh()
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (reqHostGeneration != hostGeneration) return@onFailure
                    val message = err.message ?: "스케줄 상태를 변경하지 못했습니다"
                    mutableState.value = mutableState.value.copy(
                        busyRoutineIds = (mutableState.value.busyRoutineIds - routineId).toImmutableSet(),
                        detailErrorRoutineId = routineId,
                        detailErrorMessage = message,
                    )
                    effectChannel.trySend(message)
                }
        }
    }

    fun deleteRoutine(botId: String, routineId: String, onDone: () -> Unit = {}) {
        if (routineId in mutableState.value.busyRoutineIds) return
        val reqHostGeneration = hostGeneration
        mutableState.value = mutableState.value.copy(
            busyRoutineIds = (mutableState.value.busyRoutineIds + routineId).toImmutableSet(),
            detailErrorRoutineId = if (mutableState.value.detailErrorRoutineId == routineId) null else mutableState.value.detailErrorRoutineId,
            detailErrorMessage = if (mutableState.value.detailErrorRoutineId == routineId) null else mutableState.value.detailErrorMessage,
        )
        viewModelScope.launch {
            botOperations.deleteRoutine(botId, routineId)
                .onSuccess {
                    if (reqHostGeneration != hostGeneration) return@onSuccess
                    mutableState.value = mutableState.value.copy(
                        routines = mutableState.value.routines.filterNot { it.routineId == routineId && it.botId == botId }.toImmutableList(),
                        busyRoutineIds = (mutableState.value.busyRoutineIds - routineId).toImmutableSet(),
                    )
                    effectChannel.trySend("스케줄을 삭제했습니다")
                    onDone()
                    refresh()
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (reqHostGeneration != hostGeneration) return@onFailure
                    val message = err.message ?: "스케줄을 삭제하지 못했습니다"
                    mutableState.value = mutableState.value.copy(
                        busyRoutineIds = (mutableState.value.busyRoutineIds - routineId).toImmutableSet(),
                        detailErrorRoutineId = routineId,
                        detailErrorMessage = message,
                    )
                    effectChannel.trySend(message)
                }
        }
    }

    fun runRoutineNow(botId: String, routineId: String) {
        if (routineId in mutableState.value.busyRoutineIds) return
        val reqHostGeneration = hostGeneration
        mutableState.value = mutableState.value.copy(
            busyRoutineIds = (mutableState.value.busyRoutineIds + routineId).toImmutableSet(),
            detailErrorRoutineId = if (mutableState.value.detailErrorRoutineId == routineId) null else mutableState.value.detailErrorRoutineId,
            detailErrorMessage = if (mutableState.value.detailErrorRoutineId == routineId) null else mutableState.value.detailErrorMessage,
        )
        viewModelScope.launch {
            botOperations.runRoutineNow(botId, routineId)
                .onSuccess {
                    if (reqHostGeneration != hostGeneration) return@onSuccess
                    mutableState.value = mutableState.value.copy(
                        busyRoutineIds = (mutableState.value.busyRoutineIds - routineId).toImmutableSet(),
                    )
                    effectChannel.trySend("스케줄을 지금 실행했습니다")
                    refresh()
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (reqHostGeneration != hostGeneration) return@onFailure
                    val message = err.message ?: "스케줄을 지금 실행하지 못했습니다"
                    mutableState.value = mutableState.value.copy(
                        busyRoutineIds = (mutableState.value.busyRoutineIds - routineId).toImmutableSet(),
                        detailErrorRoutineId = routineId,
                        detailErrorMessage = message,
                    )
                    effectChannel.trySend(message)
                }
        }
    }
}
