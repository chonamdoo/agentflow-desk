package com.agentflow.mobile.viewmodel

import android.net.Uri
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.BusyInterval
import com.agentflow.mobile.core.model.DeviceCalendarOption
import com.agentflow.mobile.core.model.DevicePermissionStatus
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PendingDeviceQueryRequest
import com.agentflow.mobile.core.model.PersonalAccessPolicy
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.PersonalActionSummaryModel
import com.agentflow.mobile.core.model.PersonalAssistCapabilities
import com.agentflow.mobile.core.model.PersonalConnectionAccessStatus
import com.agentflow.mobile.core.model.PersonalDeviceScope
import com.agentflow.mobile.core.model.PersonalQueryKind
import com.agentflow.mobile.core.model.PersonalWebHandoffState
import com.agentflow.mobile.core.model.PersonalWebHandoffStatusModel
import com.agentflow.mobile.core.model.SelectedContactShare
import com.agentflow.mobile.domain.repository.PersonalAssistRepository
import com.agentflow.mobile.domain.repository.PersonalAssistResult
import com.agentflow.mobile.personal.CalendarBusyReadResult
import com.agentflow.mobile.personal.DeviceCalendarBusyProvider
import com.agentflow.mobile.personal.DeviceSelectedContactReader
import com.agentflow.mobile.personal.SelectedContactReadResult
import dagger.hilt.android.lifecycle.HiltViewModel
import java.time.Instant
import java.util.concurrent.atomic.AtomicLong
import javax.inject.Inject
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.supervisorScope
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

sealed interface DeviceConsentPreview {
    val request: PendingDeviceQueryRequest

    data class CalendarBusy(
        override val request: PendingDeviceQueryRequest,
        val selectedCalendars: List<DeviceCalendarOption>,
        val intervals: List<BusyInterval>,
    ) : DeviceConsentPreview

    data class ContactSelected(
        override val request: PendingDeviceQueryRequest,
        val selectedContact: SelectedContactShare,
    ) : DeviceConsentPreview
}

data class PersonalActionFeedback(val message: String, val isError: Boolean)

data class PersonalAssistantUiState(
    val loading: Boolean = false,
    val connected: Boolean = false,
    val activeScope: String = MobileScope.MOBILE_READONLY.wire,
    val estopActive: Boolean = false,
    val hostMode: HostMode = HostMode.NORMAL,
    val capabilities: PersonalAssistCapabilities = PersonalAssistCapabilities.UNVERIFIED,
    val connections: List<PersonalConnectionAccessStatus> = emptyList(),
    val pendingDeviceQueries: List<PendingDeviceQueryRequest> = emptyList(),
    val availableCalendars: List<DeviceCalendarOption> = emptyList(),
    val selectedCalendarIds: Set<Long> = emptySet(),
    val calendarPermissionStatus: DevicePermissionStatus = DevicePermissionStatus.DENIED,
    val contactPermissionStatus: DevicePermissionStatus = DevicePermissionStatus.EMPTY_NO_TARGET,
    val consentPreview: DeviceConsentPreview? = null,
    val actions: List<PersonalActionSummaryModel> = emptyList(),
    val busyActionIds: Set<String> = emptySet(),
    val actionFeedback: Map<String, PersonalActionFeedback> = emptyMap(),
    val busyQueryRequestIds: Set<String> = emptySet(),
    val webHandoffStatus: PersonalWebHandoffStatusModel =
        PersonalAccessPolicy.defaultMobileHandoffStatus(PersonalAssistCapabilities.UNVERIFIED),
    val webHandoffSessionInput: String = "",
    val notice: String? = null,
    val error: String? = null,
) {
    val scopeBlockReason: String?
        get() = PersonalAccessPolicy.blockReasonForScope(
            scope = activeScope,
            capabilities = capabilities,
            estopActive = estopActive,
            hostMode = hostMode,
            connected = connected,
        )

    val canShareDeviceData: Boolean
        get() = PersonalAccessPolicy.canShareDeviceData(
            scope = activeScope,
            capabilities = capabilities,
            estopActive = estopActive,
            hostMode = hostMode,
            connected = connected,
        )

    val showWebHandoffCard: Boolean
        get() = capabilities.verified && capabilities.webHandoff

    fun canDecideAction(action: PersonalActionSummaryModel): Boolean =
        PersonalAccessPolicy.canDecidePersonalAction(
            scope = activeScope,
            capabilities = capabilities,
            estopActive = estopActive,
            hostMode = hostMode,
            connected = connected,
            action = action,
        ) && action.actionId !in busyActionIds

    fun canExecuteAction(action: PersonalActionSummaryModel, nowEpochMs: Long = System.currentTimeMillis()): Boolean =
        canOperateAction(action) && action.isExecutable(nowEpochMs)

    fun canReconcileAction(action: PersonalActionSummaryModel): Boolean =
        canOperateAction(action) && action.effectiveState == PersonalActionState.OUTCOME_UNCERTAIN

    private fun canOperateAction(action: PersonalActionSummaryModel): Boolean =
        PersonalAccessPolicy.canOperatePersonalAction(
            scope = activeScope,
            capabilities = capabilities,
            estopActive = estopActive,
            hostMode = hostMode,
            connected = connected,
        ) && action.actionId !in busyActionIds
}

@HiltViewModel
class PersonalAssistantViewModel @Inject constructor(
    private val repository: PersonalAssistRepository,
    private val calendarProvider: DeviceCalendarBusyProvider,
    private val contactReader: DeviceSelectedContactReader,
) : ViewModel() {

    private val _state = MutableStateFlow(PersonalAssistantUiState())
    val state: StateFlow<PersonalAssistantUiState> = _state.asStateFlow()

    private val generation = AtomicLong(0L)
    private val presenceSeq = AtomicLong(0L)
    private val presenceMutex = Mutex()
    private var screenVisible = false
    private var calendarPreviouslyGranted = false
    private var calendarSelectionExplicitlyModified = false
    private var activeLoadJob: Job? = null
    private var activePreviewJob: Job? = null
    private var activeQueryJob: Job? = null
    private var activeActionJob: Job? = null
    private val actionOperations = SupervisorJob(viewModelScope.coroutineContext[Job])
    private var activeHandoffJob: Job? = null
    private var pollingJob: Job? = null
    private val removeInvalidationListener: () -> Unit

    internal var ioDispatcher: CoroutineDispatcher = Dispatchers.IO

    init {
        val granted = calendarProvider.hasCalendarPermission()
        if (granted) {
            calendarPreviouslyGranted = true
            _state.update {
                it.copy(calendarPermissionStatus = DevicePermissionStatus.GRANTED)
            }
        }
        removeInvalidationListener = repository.onHostInvalidated {
            onDeviceDisconnected()
        }
    }

    override fun onCleared() {
        screenVisible = false
        pollingJob?.cancel()
        removeInvalidationListener()
        super.onCleared()
    }

    private fun advanceGenerationAndCancelWork(): Long {
        val next = generation.incrementAndGet()
        activeLoadJob?.cancel()
        activePreviewJob?.cancel()
        activeQueryJob?.cancel()
        activeActionJob?.cancel()
        actionOperations.cancelChildren()
        activeHandoffJob?.cancel()
        pollingJob?.cancel()
        pollingJob = null
        _state.update { it.copy(busyActionIds = emptySet()) }
        return next
    }

    private fun cancelWorkAfterCalendarRevocation() {
        val interruptedActionIds = _state.value.busyActionIds
        advanceGenerationAndCancelWork()
        interruptedActionIds.forEach(::refreshActionStatus)
    }

    private fun isCurrentGeneration(expected: Long): Boolean = generation.get() == expected

    private fun supportedKindsNow(): List<PersonalQueryKind> = buildList {
        if (calendarProvider.hasCalendarPermission() && _state.value.selectedCalendarIds.isNotEmpty()) {
            add(PersonalQueryKind.CALENDAR_BUSY)
        }
        add(PersonalQueryKind.CONTACT_SELECTED)
    }

    private suspend fun sendPresenceSerialized(
        online: Boolean,
        supportedKinds: List<PersonalQueryKind>,
    ) {
        val seq = presenceSeq.incrementAndGet()
        presenceMutex.withLock {
            if (presenceSeq.get() != seq) return
            repository.updateDevicePresence(
                online = online,
                supportedKinds = supportedKinds,
            )
        }
    }

    fun onScreenVisible(triggerRefresh: Boolean = true) {
        screenVisible = true
        if (triggerRefresh) {
            refreshAll()
        }
        startForegroundPolling()
    }

    fun onScreenHidden() {
        screenVisible = false
        stopForegroundPolling()
    }

    fun onAppForegrounded() {
        if (!screenVisible) return
        refreshAll()
        startForegroundPolling()
    }

    fun startForegroundPolling() {
        if (pollingJob?.isActive == true) return
        val gen = generation.get()
        pollingJob = viewModelScope.launch {
            var ticks = 0
            while (isActive && isCurrentGeneration(gen)) {
                delay(3_000L)
                if (!isCurrentGeneration(gen)) break
                pruneExpiredPendingQueries()
                if (!_state.value.canShareDeviceData) continue
                ticks += 1
                if (ticks % 10 == 0) {
                    sendPresenceSerialized(
                        online = true,
                        supportedKinds = supportedKindsNow(),
                    )
                }
                if (!isCurrentGeneration(gen)) break
                when (val pendingRes = repository.fetchPendingDeviceQueries()) {
                    is PersonalAssistResult.Success -> {
                        if (!isCurrentGeneration(gen)) break
                        val fresh = pendingRes.value.filterNot { isRequestExpired(it.expiresAtIso) }
                        _state.update { it.copy(pendingDeviceQueries = fresh) }
                    }
                    else -> Unit
                }
            }
        }
    }

    fun stopForegroundPolling() {
        pollingJob?.cancel()
        pollingJob = null
    }

    private fun pruneExpiredPendingQueries() {
        _state.update { current ->
            val valid = current.pendingDeviceQueries.filterNot { isRequestExpired(it.expiresAtIso) }
            val previewExpired = current.consentPreview?.let { isRequestExpired(it.request.expiresAtIso) } == true
            if (valid.size == current.pendingDeviceQueries.size && !previewExpired) {
                current
            } else {
                current.copy(
                    pendingDeviceQueries = valid,
                    consentPreview = if (previewExpired) null else current.consentPreview,
                )
            }
        }
    }

    fun onAppBackgrounded() {
        val wasShareable = _state.value.canShareDeviceData
        advanceGenerationAndCancelWork()
        _state.update {
            it.copy(
                loading = false,
                consentPreview = null,
                busyQueryRequestIds = emptySet(),
            )
        }
        if (wasShareable) {
            viewModelScope.launch {
                sendPresenceSerialized(online = false, supportedKinds = emptyList())
            }
        }
    }

    fun onEstopChanged(active: Boolean) {
        if (_state.value.estopActive == active) return
        _state.update { it.copy(estopActive = active) }
        if (screenVisible) refreshAll()
    }

    fun onDeviceDisconnected() {
        advanceGenerationAndCancelWork()
        _state.update {
            it.copy(
                loading = false,
                connected = false,
                capabilities = PersonalAssistCapabilities.UNVERIFIED,
                pendingDeviceQueries = emptyList(),
                consentPreview = null,
                actionFeedback = emptyMap(),
                busyQueryRequestIds = emptySet(),
                calendarPermissionStatus = DevicePermissionStatus.OFFLINE,
                contactPermissionStatus = DevicePermissionStatus.OFFLINE,
                webHandoffStatus = PersonalAccessPolicy.defaultMobileHandoffStatus(
                    PersonalAssistCapabilities.UNVERIFIED,
                ),
                notice = if (it.connected) "기기 연결이 해제되어 대기 중이던 응답을 폐기했습니다." else it.notice,
            )
        }
    }

    fun onCalendarPermissionResult(granted: Boolean, restricted: Boolean = false) {
        if (granted) {
            calendarPreviouslyGranted = true
            calendarSelectionExplicitlyModified = false
            val gen = generation.get()
            viewModelScope.launch {
                val calendars = withContext(ioDispatcher) { calendarProvider.listCalendars() }
                if (!isCurrentGeneration(gen)) return@launch
                _state.update {
                    it.copy(
                        calendarPermissionStatus = if (calendars.isEmpty()) {
                            DevicePermissionStatus.EMPTY_NO_TARGET
                        } else {
                            DevicePermissionStatus.GRANTED
                        },
                        availableCalendars = calendars,
                        selectedCalendarIds = calendars.map { c -> c.calendarId }.toSet(),
                    )
                }
            }
        } else {
            val revoked = calendarPreviouslyGranted
            val wasShareable = _state.value.canShareDeviceData
            val nextStatus = when {
                revoked -> DevicePermissionStatus.GRANTED_THEN_REVOKED
                restricted -> DevicePermissionStatus.RESTRICTED_LIMITED
                else -> DevicePermissionStatus.DENIED
            }
            if (revoked) {
                cancelWorkAfterCalendarRevocation()
            }
            _state.update { current ->
                val dropPreview = current.consentPreview is DeviceConsentPreview.CalendarBusy
                current.copy(
                    calendarPermissionStatus = nextStatus,
                    availableCalendars = emptyList(),
                    selectedCalendarIds = emptySet(),
                    consentPreview = if (dropPreview) null else current.consentPreview,
                    busyQueryRequestIds = if (revoked) emptySet() else current.busyQueryRequestIds,
                    notice = if (revoked) "일정 권한이 철회되어 대기 응답을 즉시 폐기했습니다." else current.notice,
                )
            }
            if (revoked && wasShareable) {
                viewModelScope.launch {
                    sendPresenceSerialized(
                        online = true,
                        supportedKinds = listOf(PersonalQueryKind.CONTACT_SELECTED),
                    )
                }
                if (screenVisible) {
                    startForegroundPolling()
                }
            }
        }
    }

    fun toggleCalendarSelection(calendarId: Long) {
        calendarSelectionExplicitlyModified = true
        _state.update { current ->
            val updated = if (calendarId in current.selectedCalendarIds) {
                current.selectedCalendarIds - calendarId
            } else {
                current.selectedCalendarIds + calendarId
            }
            current.copy(
                selectedCalendarIds = updated,
                consentPreview = if (updated.isEmpty() && current.consentPreview is DeviceConsentPreview.CalendarBusy) {
                    null
                } else {
                    current.consentPreview
                },
            )
        }
    }

    fun refreshAll() {
        val gen = generation.get()
        activeLoadJob?.cancel()
        activeLoadJob = viewModelScope.launch {
            _state.update { it.copy(loading = true, error = null) }
            when (val overviewRes = repository.fetchOverview()) {
                is PersonalAssistResult.Success -> {
                    if (!isCurrentGeneration(gen)) return@launch
                    val overview = overviewRes.value
                    val canShare = PersonalAccessPolicy.canShareDeviceData(
                        scope = overview.activeScope,
                        capabilities = overview.capabilities,
                        estopActive = overview.estopActive,
                        hostMode = overview.hostMode,
                        connected = true,
                    )
                    val calendarGrantedNow = calendarProvider.hasCalendarPermission()
                    if (calendarGrantedNow) {
                        calendarPreviouslyGranted = true
                    }
                    val calendars = if (calendarGrantedNow) {
                        withContext(ioDispatcher) { calendarProvider.listCalendars() }
                    } else {
                        emptyList()
                    }
                    if (!isCurrentGeneration(gen)) return@launch
                    val calendarStatus = when {
                        calendarGrantedNow && calendars.isEmpty() -> DevicePermissionStatus.EMPTY_NO_TARGET
                        calendarGrantedNow -> DevicePermissionStatus.GRANTED
                        calendarPreviouslyGranted -> DevicePermissionStatus.GRANTED_THEN_REVOKED
                        else -> DevicePermissionStatus.DENIED
                    }
                    val webHandoffAvailable =
                        overview.capabilities.verified && overview.capabilities.webHandoff
                    if (!webHandoffAvailable) {
                        activeHandoffJob?.cancel()
                    }
                    _state.update { current ->
                        val allIds = calendars.map { it.calendarId }.toSet()
                        val nextSelection = if (!calendarSelectionExplicitlyModified && current.selectedCalendarIds.isEmpty()) {
                            allIds
                        } else {
                            current.selectedCalendarIds.intersect(allIds)
                        }
                        current.copy(
                            loading = false,
                            connected = true,
                            activeScope = overview.activeScope,
                            estopActive = overview.estopActive,
                            hostMode = overview.hostMode,
                            capabilities = overview.capabilities,
                            connections = overview.connections,
                            availableCalendars = calendars,
                            selectedCalendarIds = nextSelection,
                            calendarPermissionStatus = calendarStatus,
                            contactPermissionStatus = current.contactPermissionStatus
                                .takeUnless { it == DevicePermissionStatus.OFFLINE }
                                ?: DevicePermissionStatus.EMPTY_NO_TARGET,
                            webHandoffStatus = if (!webHandoffAvailable || !current.connected || !current.showWebHandoffCard || current.webHandoffSessionInput.isBlank()) {
                                overview.webHandoffStatus
                            } else {
                                current.webHandoffStatus
                            },
                            notice = current.notice.takeUnless {
                                !webHandoffAvailable && it == PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE
                            },
                        )
                    }
                    supervisorScope {
                        if (canShare) {
                            launch {
                                sendPresenceSerialized(
                                    online = true,
                                    supportedKinds = supportedKindsNow(),
                                )
                                if (isCurrentGeneration(gen) && screenVisible) {
                                    startForegroundPolling()
                                }
                            }
                            launch {
                                when (val pendingRes = repository.fetchPendingDeviceQueries()) {
                                    is PersonalAssistResult.Success -> {
                                        if (!isCurrentGeneration(gen)) return@launch
                                        val fresh = pendingRes.value.filterNot { isRequestExpired(it.expiresAtIso) }
                                        _state.update { it.copy(pendingDeviceQueries = fresh) }
                                    }
                                    else -> Unit
                                }
                            }
                        } else {
                            _state.update { it.copy(pendingDeviceQueries = emptyList(), consentPreview = null) }
                        }
                        if (MobileScope.isMobileOwner(overview.activeScope) &&
                            overview.capabilities.verified &&
                            overview.capabilities.action
                        ) {
                            launch {
                                when (val actionsRes = repository.listPersonalActions()) {
                                    is PersonalAssistResult.Success -> {
                                        if (!isCurrentGeneration(gen)) return@launch
                                        _state.update { it.copy(actions = actionsRes.value) }
                                    }
                                    else -> Unit
                                }
                            }
                        } else {
                            _state.update { it.copy(actions = emptyList()) }
                        }
                    }
                }
                is PersonalAssistResult.Offline -> {
                    if (!isCurrentGeneration(gen)) return@launch
                    _state.update {
                        it.copy(
                            loading = false,
                            connected = false,
                            calendarPermissionStatus = DevicePermissionStatus.OFFLINE,
                            contactPermissionStatus = DevicePermissionStatus.OFFLINE,
                            error = overviewRes.message,
                        )
                    }
                }
                else -> {
                    if (!isCurrentGeneration(gen)) return@launch
                    _state.update {
                        it.copy(
                            loading = false,
                            error = describeResultFailure(overviewRes),
                        )
                    }
                }
            }
        }
    }

    fun prepareCalendarConsentPreview(request: PendingDeviceQueryRequest) {
        val current = _state.value
        if (!current.canShareDeviceData) {
            _state.update { it.copy(error = current.scopeBlockReason ?: "공유 권한이 없습니다.") }
            return
        }
        val scope = request.scope as? PersonalDeviceScope.CalendarBusy ?: return
        if (isRequestExpired(request.expiresAtIso)) {
            discardExpiredQuery(request.requestId)
            return
        }
        val selectedIds = current.selectedCalendarIds
        if (selectedIds.isEmpty()) {
            _state.update {
                it.copy(
                    calendarPermissionStatus = DevicePermissionStatus.EMPTY_NO_TARGET,
                    consentPreview = null,
                    error = "조회할 캘린더를 하나 이상 선택하세요.",
                )
            }
            return
        }
        val gen = generation.get()
        activePreviewJob?.cancel()
        activePreviewJob = viewModelScope.launch {
            val result = withContext(ioDispatcher) {
                calendarProvider.readBusyIntervals(
                    calendarIds = selectedIds,
                    windowStartIso = scope.startIso,
                    windowEndIso = scope.endIso,
                    previouslyGranted = calendarPreviouslyGranted,
                )
            }
            if (!isCurrentGeneration(gen)) return@launch
            when (result) {
                is CalendarBusyReadResult.Success -> {
                    val chosenCalendars = _state.value.availableCalendars.filter { it.calendarId in selectedIds }
                    _state.update {
                        it.copy(
                            calendarPermissionStatus = DevicePermissionStatus.GRANTED,
                            consentPreview = DeviceConsentPreview.CalendarBusy(
                                request = request,
                                selectedCalendars = chosenCalendars,
                                intervals = result.intervals,
                            ),
                            error = null,
                        )
                    }
                }
                is CalendarBusyReadResult.Unavailable -> {
                    if (result.status == DevicePermissionStatus.GRANTED_THEN_REVOKED) {
                        cancelWorkAfterCalendarRevocation()
                    }
                    _state.update {
                        it.copy(
                            calendarPermissionStatus = result.status,
                            consentPreview = null,
                            error = "일정 조회 불가: ${result.status.labelKo}",
                        )
                    }
                }
            }
        }
    }

    fun prepareContactConsentPreview(request: PendingDeviceQueryRequest, contactUri: Uri?) {
        val current = _state.value
        if (!current.canShareDeviceData) {
            _state.update { it.copy(error = current.scopeBlockReason ?: "공유 권한이 없습니다.") }
            return
        }
        val scope = request.scope as? PersonalDeviceScope.ContactSelected ?: return
        if (isRequestExpired(request.expiresAtIso)) {
            discardExpiredQuery(request.requestId)
            return
        }
        when (val result = contactReader.readSelectedContact(contactUri, scope.allowedFields)) {
            is SelectedContactReadResult.Success -> {
                _state.update {
                    it.copy(
                        contactPermissionStatus = DevicePermissionStatus.GRANTED,
                        consentPreview = DeviceConsentPreview.ContactSelected(
                            request = request,
                            selectedContact = result.contact,
                        ),
                        error = null,
                    )
                }
            }
            is SelectedContactReadResult.Unavailable -> {
                _state.update {
                    it.copy(
                        contactPermissionStatus = result.status,
                        consentPreview = null,
                        error = "연락처 조회 불가: ${result.status.labelKo}",
                    )
                }
            }
        }
    }

    fun clearConsentPreview() {
        _state.update { it.copy(consentPreview = null) }
    }

    fun confirmShareConsent() {
        val current = _state.value
        val preview = current.consentPreview ?: return
        if (!current.canShareDeviceData) {
            _state.update {
                it.copy(
                    consentPreview = null,
                    error = current.scopeBlockReason ?: "권한이 없어 자료 공유가 차단되었습니다.",
                )
            }
            return
        }
        if (isRequestExpired(preview.request.expiresAtIso)) {
            discardExpiredQuery(preview.request.requestId)
            return
        }
        if (preview is DeviceConsentPreview.CalendarBusy && !calendarProvider.hasCalendarPermission()) {
            onCalendarPermissionResult(granted = false)
            return
        }
        val gen = generation.get()
        activeQueryJob?.cancel()
        activeQueryJob = viewModelScope.launch {
            _state.update {
                it.copy(
                    busyQueryRequestIds = it.busyQueryRequestIds + preview.request.requestId,
                    error = null,
                )
            }
            val result = when (preview) {
                is DeviceConsentPreview.CalendarBusy -> repository.respondToDeviceQuery(
                    request = preview.request,
                    accepted = true,
                    busyIntervals = preview.intervals,
                )
                is DeviceConsentPreview.ContactSelected -> repository.respondToDeviceQuery(
                    request = preview.request,
                    accepted = true,
                    selectedContact = preview.selectedContact,
                )
            }
            if (!isCurrentGeneration(gen)) return@launch
            when (result) {
                is PersonalAssistResult.Success -> {
                    _state.update {
                        it.copy(
                            pendingDeviceQueries = it.pendingDeviceQueries.filterNot { q ->
                                q.requestId == preview.request.requestId
                            },
                            consentPreview = null,
                            busyQueryRequestIds = it.busyQueryRequestIds - preview.request.requestId,
                            notice = "요청된 최소 범위만 공유했습니다.",
                        )
                    }
                }
                is PersonalAssistResult.Expired,
                is PersonalAssistResult.PermissionChanged,
                is PersonalAssistResult.AlreadyDecided,
                -> {
                    _state.update {
                        it.copy(
                            pendingDeviceQueries = it.pendingDeviceQueries.filterNot { q ->
                                q.requestId == preview.request.requestId
                            },
                            consentPreview = null,
                            busyQueryRequestIds = it.busyQueryRequestIds - preview.request.requestId,
                            notice = describeResultFailure(result),
                        )
                    }
                }
                else -> {
                    _state.update {
                        it.copy(
                            busyQueryRequestIds = it.busyQueryRequestIds - preview.request.requestId,
                            error = describeResultFailure(result),
                        )
                    }
                }
            }
        }
    }

    fun denyDeviceQuery(request: PendingDeviceQueryRequest) {
        val current = _state.value
        if (!current.canShareDeviceData) {
            _state.update { it.copy(error = current.scopeBlockReason ?: "권한이 없습니다.") }
            return
        }
        val gen = generation.get()
        activeQueryJob?.cancel()
        activeQueryJob = viewModelScope.launch {
            _state.update {
                it.copy(
                    busyQueryRequestIds = it.busyQueryRequestIds + request.requestId,
                    error = null,
                )
            }
            val result = repository.respondToDeviceQuery(
                request = request,
                accepted = false,
            )
            if (!isCurrentGeneration(gen)) return@launch
            _state.update {
                it.copy(
                    pendingDeviceQueries = it.pendingDeviceQueries.filterNot { q -> q.requestId == request.requestId },
                    consentPreview = it.consentPreview?.takeUnless { p -> p.request.requestId == request.requestId },
                    busyQueryRequestIds = it.busyQueryRequestIds - request.requestId,
                    notice = if (result is PersonalAssistResult.Success) {
                        "기기 조회 요청을 거절했습니다."
                    } else {
                        describeResultFailure(result)
                    },
                )
            }
        }
    }

    fun approveActionAfterBiometric(action: PersonalActionSummaryModel) = decideAction(
        action = action,
        blockedMessage = "현재 상태에서는 승인할 수 없습니다.",
        doneMessage = "외부 작업을 승인했습니다.",
    ) { repository.approvePersonalAction(action) }

    fun rejectAction(action: PersonalActionSummaryModel, reason: String? = null) = decideAction(
        action = action,
        blockedMessage = "현재 상태에서는 거절할 수 없습니다.",
        doneMessage = "외부 작업을 거절했습니다.",
    ) { repository.rejectPersonalAction(action.actionId, reason) }

    private fun decideAction(
        action: PersonalActionSummaryModel,
        blockedMessage: String,
        doneMessage: String,
        call: suspend () -> PersonalAssistResult<PersonalActionSummaryModel>,
    ) {
        val current = _state.value
        if (!current.canDecideAction(action)) {
            _state.update { it.copy(error = current.scopeBlockReason ?: blockedMessage) }
            return
        }
        val gen = generation.get()
        activeActionJob?.cancel()
        activeActionJob = viewModelScope.launch {
            _state.update {
                it.copy(
                    busyActionIds = it.busyActionIds + action.actionId,
                    actionFeedback = it.actionFeedback - action.actionId,
                    error = null,
                )
            }
            val result = call()
            if (!isCurrentGeneration(gen)) return@launch
            when (result) {
                is PersonalAssistResult.Success ->
                    settleAction(action.actionId, result.value, PersonalActionFeedback(doneMessage, isError = false))
                is PersonalAssistResult.AlreadyDecided ->
                    settleAction(action.actionId, result.latestAction, PersonalActionFeedback(result.message, isError = false))
                else ->
                    settleAction(action.actionId, null, PersonalActionFeedback(describeResultFailure(result), isError = true))
            }
            val mustReload = when (result) {
                is PersonalAssistResult.AlreadyDecided -> result.latestAction == null
                is PersonalAssistResult.Expired, is PersonalAssistResult.PermissionChanged -> true
                else -> false
            }
            if (mustReload) refreshActionStatus(action.actionId)
        }
    }

    private fun settleAction(actionId: String, latest: PersonalActionSummaryModel?, feedback: PersonalActionFeedback) {
        _state.update { state ->
            state.copy(
                actions = latest?.let { replaceOrAppendAction(state.actions, it) } ?: state.actions,
                busyActionIds = state.busyActionIds - actionId,
                actionFeedback = state.actionFeedback + (actionId to feedback),
                notice = if (feedback.isError) state.notice else feedback.message,
                error = if (feedback.isError) feedback.message else state.error,
            )
        }
    }

    fun executeAction(action: PersonalActionSummaryModel) {
        if (!_state.value.canExecuteAction(action)) {
            _state.update {
                it.copy(error = it.scopeBlockReason ?: "현재 상태에서는 외부 작업을 실행할 수 없습니다.")
            }
            return
        }
        runActionOperation(action.actionId, { repository.executePersonalAction(action) }) { latest ->
            when (latest.effectiveState) {
                PersonalActionState.SUCCEEDED -> PersonalActionFeedback("외부 작업을 실행했습니다.", isError = false)
                PersonalActionState.FAILED_CONFIRMED -> failure(
                    listOfNotNull("외부 작업 실행에 실패했습니다.", latest.outcomeReasonKo).joinToString(" "),
                    needsNewApproval = true,
                )
                PersonalActionState.OUTCOME_UNCERTAIN ->
                    failure("실행 결과를 확정하지 못했습니다. 다시 실행하지 말고 실행 결과 확인을 눌러 주세요.")
                else ->
                    failure("아직 실행 결과가 나오지 않았습니다 (${latest.effectiveState.labelKo}). 다시 실행하지 말고 잠시 후 새로고침해 주세요.")
            }
        }
    }

    fun reconcileAction(action: PersonalActionSummaryModel) {
        if (!_state.value.canReconcileAction(action)) {
            _state.update {
                it.copy(error = it.scopeBlockReason ?: "결과 확인은 결과 미확인 상태의 작업에서만 할 수 있습니다.")
            }
            return
        }
        runActionOperation(action.actionId, { repository.reconcilePersonalAction(action.actionId) }) { latest ->
            when (latest.effectiveState) {
                PersonalActionState.OUTCOME_UNCERTAIN ->
                    failure("아직 외부 결과를 확정하지 못했습니다. 잠시 후 다시 확인해 주세요.")
                PersonalActionState.FAILED_CONFIRMED -> failure(
                    listOfNotNull("실행되지 않은 것을 확인했습니다.", latest.outcomeReasonKo).joinToString(" "),
                    needsNewApproval = true,
                )
                else -> PersonalActionFeedback("실행 결과를 확인했습니다: ${latest.effectiveState.labelKo}", isError = false)
            }
        }
    }

    private fun runActionOperation(
        actionId: String,
        call: suspend () -> PersonalAssistResult<PersonalActionSummaryModel>,
        describe: (PersonalActionSummaryModel) -> PersonalActionFeedback,
    ) {
        val gen = generation.get()
        _state.update {
            it.copy(
                busyActionIds = it.busyActionIds + actionId,
                actionFeedback = it.actionFeedback - actionId,
                notice = null,
                error = null,
            )
        }
        viewModelScope.launch(actionOperations) {
            val result = call()
            if (!isCurrentGeneration(gen)) return@launch
            val latest = when (result) {
                is PersonalAssistResult.Success -> result.value
                is PersonalAssistResult.AlreadyDecided -> result.latestAction
                else -> null
            } ?: (repository.getPersonalAction(actionId) as? PersonalAssistResult.Success)?.value
            if (!isCurrentGeneration(gen)) return@launch
            val feedback = when (result) {
                is PersonalAssistResult.Success -> describe(result.value)
                is PersonalAssistResult.Offline -> failure(
                    "${result.message} 요청이 처리됐을 수 있으니 최신 상태를 확인한 뒤 진행해 주세요.",
                )
                else -> failure(
                    describeResultFailure(result),
                    needsNewApproval = latest?.effectiveState == PersonalActionState.FAILED_CONFIRMED,
                )
            }
            settleAction(actionId, latest, feedback)
        }
    }

    private fun failure(message: String, needsNewApproval: Boolean = false): PersonalActionFeedback =
        PersonalActionFeedback(
            message = if (needsNewApproval && "새로 승인" !in message) "$message $REAPPROVAL_KO" else message,
            isError = true,
        )

    fun refreshActionStatus(actionId: String) {
        val gen = generation.get()
        viewModelScope.launch {
            when (val res = repository.getPersonalAction(actionId)) {
                is PersonalAssistResult.Success -> {
                    if (!isCurrentGeneration(gen)) return@launch
                    _state.update { state ->
                        state.copy(actions = replaceOrAppendAction(state.actions, res.value))
                    }
                }
                else -> Unit
            }
        }
    }

    fun updateWebHandoffSessionInput(value: String) {
        _state.update { it.copy(webHandoffSessionInput = value) }
    }

    fun refreshWebHandoffStatus(sessionId: String = _state.value.webHandoffSessionInput) {
        if (!_state.value.showWebHandoffCard) {
            activeHandoffJob?.cancel()
            _state.update {
                it.copy(
                    webHandoffStatus = PersonalAccessPolicy.defaultMobileHandoffStatus(it.capabilities),
                )
            }
            return
        }
        val gen = generation.get()
        activeHandoffJob?.cancel()
        activeHandoffJob = viewModelScope.launch {
            val trimmed = sessionId.trim()
            if (trimmed.isEmpty()) {
                _state.update {
                    it.copy(
                        webHandoffStatus = PersonalAccessPolicy.defaultMobileHandoffStatus(it.capabilities),
                        notice = PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE,
                    )
                }
                return@launch
            }
            when (val res = repository.fetchWebHandoffSessionStatus(trimmed)) {
                is PersonalAssistResult.Success -> {
                    if (!isCurrentGeneration(gen)) return@launch
                    _state.update {
                        it.copy(
                            webHandoffStatus = res.value,
                            error = null,
                        )
                    }
                }
                is PersonalAssistResult.OwnerHostRequired -> {
                    if (!isCurrentGeneration(gen)) return@launch
                    _state.update {
                        it.copy(
                            webHandoffStatus = PersonalWebHandoffStatusModel(
                                sessionId = trimmed,
                                botId = "",
                                siteId = "",
                                origin = "",
                                accountId = "",
                                persistenceMode = "",
                                state = PersonalWebHandoffState.OWNER_HOST_REQUIRED,
                                supportsDirectHandoffOnDevice = false,
                                guidance = res.guidance,
                            ),
                            notice = res.guidance,
                        )
                    }
                }
                else -> {
                    if (!isCurrentGeneration(gen)) return@launch
                    _state.update {
                        it.copy(
                            webHandoffStatus = PersonalWebHandoffStatusModel(
                                sessionId = trimmed,
                                botId = "",
                                siteId = "",
                                origin = "",
                                accountId = "",
                                persistenceMode = "",
                                state = PersonalWebHandoffState.UNAVAILABLE,
                                supportsDirectHandoffOnDevice = false,
                                guidance = describeResultFailure(res),
                            ),
                        )
                    }
                }
            }
        }
    }

    private fun discardExpiredQuery(requestId: String) {
        _state.update {
            it.copy(
                pendingDeviceQueries = it.pendingDeviceQueries.filterNot { q -> q.requestId == requestId },
                consentPreview = it.consentPreview?.takeUnless { p -> p.request.requestId == requestId },
                notice = "조회 요청 시간이 초과되어 응답을 폐기했습니다.",
            )
        }
    }

    private fun isRequestExpired(expiresAtIso: String): Boolean {
        val parsed = runCatching { Instant.parse(expiresAtIso) }.getOrNull() ?: return false
        return !Instant.now().isBefore(parsed)
    }

    private fun replaceOrAppendAction(
        list: List<PersonalActionSummaryModel>,
        updated: PersonalActionSummaryModel,
    ): List<PersonalActionSummaryModel> {
        val exists = list.any { it.actionId == updated.actionId }
        return if (exists) {
            list.map { if (it.actionId == updated.actionId) updated else it }
        } else {
            listOf(updated) + list
        }
    }

    private fun describeResultFailure(result: PersonalAssistResult<*>): String = when (result) {
        is PersonalAssistResult.Forbidden -> result.message
        is PersonalAssistResult.CapabilityUnavailable -> result.message
        is PersonalAssistResult.PermissionChanged -> result.message
        is PersonalAssistResult.AlreadyDecided -> result.message
        is PersonalAssistResult.Expired -> result.message
        is PersonalAssistResult.InvalidPayload -> result.message
        is PersonalAssistResult.OwnerHostRequired -> result.guidance
        is PersonalAssistResult.Offline -> result.message
        is PersonalAssistResult.Failure -> result.message
        is PersonalAssistResult.Success -> ""
    }

    private companion object {
        const val REAPPROVAL_KO = "이 승인은 다시 실행할 수 없습니다. 다시 하려면 새로 승인해 주세요."
    }
}
