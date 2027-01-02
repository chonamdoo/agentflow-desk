package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.core.model.CompactCommand
import com.agentflow.mobile.domain.repository.RecentProjectMaterial
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.lifecycle.ViewModel
import com.agentflow.mobile.domain.repository.SessionParityRepository
import com.agentflow.mobile.NoOpPendingPairingDraftStore
import com.agentflow.mobile.PendingPairingDraftStore
import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ComposerDirectoryItem
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.domain.repository.AccountFailoverRepository
import kotlinx.coroutines.flow.update
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.BoundedPaging
import com.agentflow.mobile.core.model.ResumableSession
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.mvi.BotChatComposerReducer
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableMap
import kotlinx.collections.immutable.toImmutableSet
import android.os.Build
import com.agentflow.mobile.core.model.ApprovalAlertPolicy
import com.agentflow.mobile.core.model.stoppedRunTarget
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.GenUiAlreadySubmittedException
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.mvi.FormSubmitState
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import kotlinx.coroutines.CancellationException
import com.agentflow.mobile.domain.repository.BiometricKeyRepository
import com.agentflow.mobile.domain.repository.DeviceRepository
import com.agentflow.mobile.domain.repository.EvidenceImageRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.core.model.DeviceOverview
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.notification.ApprovalNotifier
import com.agentflow.mobile.push.PushRegistrar
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import com.agentflow.mobile.core.model.AfActionAnswer
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.ConfirmHomeProjectRequestInput
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.HomeProjectCandidate
import com.agentflow.mobile.core.model.HomeProjectRequestInput
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import java.io.IOException
import com.agentflow.mobile.core.model.HomeProjectRequestResult
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.parseHomeProjectDirective
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.ComposerDraftSnapshot
import com.agentflow.mobile.domain.mvi.DiffMode
import com.agentflow.mobile.domain.mvi.HomeDraftTargetKey
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.mvi.NotificationsUiState
import com.agentflow.mobile.domain.mvi.PairingFailure
import com.agentflow.mobile.domain.mvi.StarterDraftApplyMode
import com.agentflow.mobile.domain.mvi.WorkActionAttempt
import com.agentflow.mobile.domain.mvi.WorkActionReducer
import com.agentflow.mobile.domain.mvi.WorkActionWait
import kotlinx.collections.immutable.toPersistentMap
import com.agentflow.mobile.domain.repository.AccessForbiddenException
import com.agentflow.mobile.domain.repository.AfActionRepository
import com.agentflow.mobile.domain.repository.EvidenceRepository
import com.agentflow.mobile.domain.repository.IncidentRepository
import com.agentflow.mobile.domain.repository.NotificationReadStore
import com.agentflow.mobile.domain.repository.QuickInstructionRepository
import com.agentflow.mobile.domain.repository.RecentSessionLogin
import com.agentflow.mobile.domain.repository.SessionRecoveryRepository
import com.agentflow.mobile.domain.repository.UsageRepository
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import com.agentflow.mobile.domain.usecase.GenUiHold
import com.agentflow.mobile.domain.usecase.GenUiThread
import com.agentflow.mobile.domain.usecase.holdUnverifiedCards
import com.agentflow.mobile.domain.usecase.withoutDamagedReplacements
import com.agentflow.mobile.notification.OngoingStatusNotifier
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.prefs.ReadAloudScope
import java.time.LocalTime
import kotlinx.coroutines.delay
import kotlinx.coroutines.supervisorScope
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.flow.first
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiEventParser
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalLifecycleState
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.approval.ApproveOutboundSendUseCase
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.mvi.BotHistoryRequestBinding
import com.agentflow.mobile.domain.mvi.filterMessagesForConversation
import com.agentflow.mobile.domain.mvi.resolveBotHistoryTarget
import kotlinx.serialization.json.JsonObject
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.serialization.SerializationException
import kotlinx.coroutines.isActive
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.BotStopPhase
import com.agentflow.mobile.domain.mvi.BotStopState
import com.agentflow.mobile.domain.mvi.BotStopTarget
import com.agentflow.mobile.domain.mvi.isValidBotStopSegment
import com.agentflow.mobile.domain.mvi.ConnectionReducer
import com.agentflow.mobile.domain.mvi.ConnectionUiEffect
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.GlobalHaltReducer
import com.agentflow.mobile.domain.mvi.GlobalHaltUiIntent
import com.agentflow.mobile.domain.mvi.GlobalHaltUiState
import com.agentflow.mobile.domain.mvi.HomeReducer
import com.agentflow.mobile.domain.mvi.HomeUiEffect
import com.agentflow.mobile.domain.mvi.HomeUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxReducer
import com.agentflow.mobile.domain.mvi.InboxUiEffect
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.hasLeftSendList
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.HostSessionKey
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.toSessionKey
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import com.agentflow.mobile.domain.usecase.LoadHomeDashboardUseCase
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import com.agentflow.mobile.domain.usecase.ToggleGlobalHaltUseCase
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

@HiltViewModel
class HomeViewModel internal constructor(
    private val loadHomeDashboard: LoadHomeDashboardUseCase,
    private val hostRepository: HostConnectionRepository,
    private val sessionExpiry: SessionExpiry,
    private val onSnapshotAlerts: (DeskSnapshot) -> Unit,
    private val onClearAlerts: () -> Unit,
    private val onSyncPush: suspend () -> Unit,
    private val pollIntervalMs: Long = POLL_INTERVAL_MS,
    private val onSyncHostDevice: suspend (HostProfile) -> Unit = {},
    private val onReachabilityChanged: (HostProfile?, Boolean) -> Unit = { _, _ -> },
    private val realtimeRepository: DeskRealtimeRepository? = null,
    private val safetyPollIntervalMs: Long = SAFETY_POLL_INTERVAL_MS,
    private val eventRefreshDebounceMs: Long = EVENT_REFRESH_DEBOUNCE_MS,
) : ViewModel() {

    @Inject
    constructor(
        loadHomeDashboard: LoadHomeDashboardUseCase,
        hostRepository: HostConnectionRepository,
        sessionExpiry: SessionExpiry,
        notifier: OngoingStatusNotifier,
        approvalNotifier: ApprovalNotifier,
        devicePrefs: DevicePrefs,
        pushRegistrar: PushRegistrar,
        deviceRepository: com.agentflow.mobile.domain.repository.DeviceRepository,
        deviceIdentityStore: com.agentflow.mobile.notification.ActiveDeviceIdentityStore,
        realtimeRepository: DeskRealtimeRepository,
    ) : this(
        loadHomeDashboard = loadHomeDashboard,
        hostRepository = hostRepository,
        sessionExpiry = sessionExpiry,
        onSnapshotAlerts = { snapshot ->
            val prefs = devicePrefs.state.value
            val quiet = prefs.isQuietNow(LocalTime.now())
            val allowAlerts = prefs.notificationsEnabled && !quiet
            val activeHost = hostRepository.activeProfile.value
            if (activeHost != null) {
                deviceIdentityStore.updateReachability(activeHost.id, true)
            }
            if (allowAlerts) notifier.update(snapshot.boardCards) else notifier.clear()
            if (snapshot.isApprovalFeedAuthoritative) {
                alertNewApprovals(
                    approvals = snapshot.approvals.filterNot { it.awaitingSend },
                    allowAlerts = allowAlerts,
                    devicePrefs = devicePrefs,
                    approvalNotifier = approvalNotifier,
                    hostId = activeHost?.id,
                    environmentId = activeHost?.environmentId,
                    deviceId = deviceIdentityStore.deviceIdFor(activeHost?.id),
                )
            }
        },
        onClearAlerts = {
            notifier.clear()
            approvalNotifier.clearDeferred()
            deviceIdentityStore.clear()
        },
        onSyncPush = { pushRegistrar.sync() },
        pollIntervalMs = POLL_INTERVAL_MS,
        onSyncHostDevice = { host ->
            deviceRepository.load().onSuccess { overview ->
                if (hostRepository.activeProfile.value?.id != host.id) return@onSuccess
                val currentDeviceId = overview.devices.firstOrNull { it.isCurrent }?.id
                deviceIdentityStore.updateDeviceId(host.id, currentDeviceId)
                deviceIdentityStore.updateReachability(host.id, true)
            }
        },
        onReachabilityChanged = { host, reachable ->
            if (host != null) {
                deviceIdentityStore.updateReachability(host.id, reachable)
            } else {
                deviceIdentityStore.clear()
            }
        },
        realtimeRepository = realtimeRepository,
    )

    private val mutableState = MutableStateFlow(HomeUiState())
    val state: StateFlow<HomeUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<HomeUiEffect>(Channel.BUFFERED)
    val effects: Flow<HomeUiEffect> = effectChannel.receiveAsFlow()

    private val isForeground = MutableStateFlow(true)
    private val isRealtimeOpen = MutableStateFlow(false)
    private val lastRefreshSucceeded = MutableStateFlow(false)
    private val canSlowPoll = MutableStateFlow(false)
    private var wasForeground = isForeground.value
    private var pollJob: Job? = null
    private var realtimeJob: Job? = null
    private var eventRefreshJob: Job? = null
    private var deviceSyncJob: Job? = null
    private var lastSyncedHost: HostProfile? = null

    private fun updateCanSlowPoll() {
        canSlowPoll.value = isRealtimeOpen.value && lastRefreshSucceeded.value
    }

    private fun scheduleEventRefresh(host: HostProfile) {
        eventRefreshJob?.cancel()
        eventRefreshJob = viewModelScope.launch {
            if (eventRefreshDebounceMs > 0L) {
                delay(eventRefreshDebounceMs)
            }
            if (!isActive || sessionExpiry.isExpired(host) || host != hostRepository.activeProfile.value) return@launch
            refreshNow(forceFresh = true)
        }
    }

    init {
        viewModelScope.launch {
            combine(
                hostRepository.activeProfile,
                hostRepository.vpnState,
                isForeground,
                sessionExpiry.epochs,
            ) { host, vpn, foreground, epochs ->
                PollingInputs(host, vpn, foreground, host != null && epochs[host.id] == host.pairedAtEpochMs)
            }.collect { (host, vpn, foreground, halted) ->
                val becameForeground = foreground && !wasForeground
                wasForeground = foreground
                val previousHost = lastSyncedHost
                val hostChanged = host != previousHost
                lastSyncedHost = host
                dispatch(HomeUiIntent.HostChanged(host, vpn))
                pollJob?.cancel()
                pollJob = null
                realtimeJob?.cancel()
                realtimeJob = null
                eventRefreshJob?.cancel()
                eventRefreshJob = null
                isRealtimeOpen.value = false
                lastRefreshSucceeded.value = false
                updateCanSlowPoll()
                if (host == null) {
                    deviceSyncJob?.cancel()
                    deviceSyncJob = null
                    mutableState.value = mutableState.value.copy(
                        snapshot = null,
                        isLoading = false,
                        errorMessage = null,
                        authExpired = false,
                        connectionLost = false,
                        failedLoads = 0,
                        reconnectRequested = false,
                    )
                    onClearAlerts()
                    return@collect
                }
                if (halted) {
                    deviceSyncJob?.cancel()
                    deviceSyncJob = null
                    if (!mutableState.value.authExpired) {
                        onClearAlerts()
                        dispatch(HomeUiIntent.LoadFailed(UnauthorizedSessionException().message.orEmpty(), authExpired = true))
                    }
                    return@collect
                }
                if (hostChanged || becameForeground) {
                    if (hostChanged && previousHost != null) {
                        onClearAlerts()
                    }
                    if (hostChanged) {
                        deviceSyncJob?.cancel()
                        deviceSyncJob = viewModelScope.launch { onSyncHostDevice(host) }
                    }
                    viewModelScope.launch { onSyncPush() }
                }
                if (!foreground) return@collect
                val rt = realtimeRepository
                if (rt != null) {
                    realtimeJob = viewModelScope.launch {
                        rt.observePersonalEvents().collect { event ->
                            when (event) {
                                is DeskRealtimeEvent.Reconnected -> {
                                    isRealtimeOpen.value = true
                                    updateCanSlowPoll()
                                    if (!sessionExpiry.isExpired(host)) {
                                        refreshNow(forceFresh = true)
                                    }
                                }
                                is DeskRealtimeEvent.Disconnected,
                                is DeskRealtimeEvent.PersonalAccessRevoked,
                                -> {
                                    isRealtimeOpen.value = false
                                    updateCanSlowPoll()
                                }
                                is DeskRealtimeEvent.SessionUpdated,
                                is DeskRealtimeEvent.SessionDeleted,
                                is DeskRealtimeEvent.SessionLifecycleChanged,
                                is DeskRealtimeEvent.AgentTurnTerminal,
                                is DeskRealtimeEvent.SessionToolApprovalsChanged,
                                is DeskRealtimeEvent.BotApprovalsChanged,
                                is DeskRealtimeEvent.BotUpdated,
                                is DeskRealtimeEvent.BotPageUpdated,
                                is DeskRealtimeEvent.EstopChanged,
                                is DeskRealtimeEvent.InboxChanged,
                                is DeskRealtimeEvent.ProjectUpdated,
                                is DeskRealtimeEvent.WorkspaceDomainUpdated,
                                is DeskRealtimeEvent.SettingsUpdated,
                                is DeskRealtimeEvent.ProvidersUpdated,
                                is DeskRealtimeEvent.SwarmBatchUpdated,
                                -> {
                                    if (!sessionExpiry.isExpired(host)) {
                                        scheduleEventRefresh(host)
                                    }
                                }
                                else -> Unit
                            }
                        }
                    }
                }
                pollJob = viewModelScope.launch {
                    refreshNow(forceFresh = false)
                    if (sessionExpiry.isExpired(host)) return@launch
                    while (isActive) {
                        val wasOpen = isRealtimeOpen.value
                        val waitMs = if (canSlowPoll.value) safetyPollIntervalMs else pollIntervalMs
                        val stateFlipped = withTimeoutOrNull(waitMs) {
                            if (canSlowPoll.value) {
                                canSlowPoll.first { !it }
                            } else {
                                canSlowPoll.first { it }
                            }
                            true
                        } ?: false
                        if (!isActive || sessionExpiry.isExpired(host)) break
                        if (stateFlipped) {
                            if (wasOpen && !isRealtimeOpen.value) {
                                refreshNow(forceFresh = true)
                                if (sessionExpiry.isExpired(host)) break
                            }
                        } else {
                            refreshNow(forceFresh = false)
                            if (sessionExpiry.isExpired(host)) break
                        }
                    }
                }
            }
        }
    }

    fun setForeground(inForeground: Boolean) {
        isForeground.value = inForeground
    }

    fun dispatch(intent: HomeUiIntent) {
        if (intent == HomeUiIntent.Refresh && mutableState.value.authExpired) return
        val reduction = HomeReducer.reduce(mutableState.value, intent)
        mutableState.value = reduction.state
        reduction.effects.forEach { effectChannel.trySend(it) }
        if (intent == HomeUiIntent.Refresh || intent == HomeUiIntent.Reconnect) {
            refresh()
        }
    }

    fun reconnect() = dispatch(HomeUiIntent.Reconnect)

    fun selectFilter(filter: BoardFilter) = dispatch(HomeUiIntent.SelectFilter(filter))

    fun removeBotLocally(botId: String) {
        dispatch(HomeUiIntent.BotDeleted(botId))
        refresh()
    }

    fun refresh() {
        viewModelScope.launch { refreshNow(forceFresh = true) }
    }

    private var refreshGeneration = 0L

    @Volatile
    internal var activePinOverridesForHost: (HostProfile) -> Map<String, String?> = { emptyMap() }

    private suspend fun refreshNow(forceFresh: Boolean = false) {
        val host = hostRepository.activeProfile.value ?: return
        if (sessionExpiry.isExpired(host)) return
        val generation = ++refreshGeneration
        mutableState.value = HomeReducer.reduce(mutableState.value, HomeUiIntent.Refresh).state
        val result = loadHomeDashboard(forceFresh = forceFresh)
        if (host != hostRepository.activeProfile.value || host != mutableState.value.activeHost) return
        if (result.exceptionOrNull() is UnauthorizedSessionException) {
            lastRefreshSucceeded.value = false
            updateCanSlowPoll()
            sessionExpiry.expire(host)
            return
        }
        if (generation != refreshGeneration || sessionExpiry.isExpired(host)) return
        result.onSuccess { snapshot ->
                lastRefreshSucceeded.value = true
                updateCanSlowPoll()
                val mergedSnapshot = applyPinOverridesToSnapshot(
                    snapshot = snapshot,
                    overrides = activePinOverridesForHost(host),
                )
                mutableState.value = HomeReducer.reduce(
                    mutableState.value,
                    HomeUiIntent.SnapshotLoaded(mergedSnapshot),
                ).state
                onSnapshotAlerts(mergedSnapshot)
            }
            .onFailure { error ->
                lastRefreshSucceeded.value = false
                updateCanSlowPoll()
                onReachabilityChanged(host, false)
                dispatch(HomeUiIntent.LoadFailed(error.message ?: "상태를 불러오지 못했습니다"))
            }
    }

    private data class PollingInputs(
        val host: HostProfile?,
        val vpn: VpnTransportState,
        val foreground: Boolean,
        val halted: Boolean,
    )

    internal companion object {
        const val POLL_INTERVAL_MS = 15_000L
        const val SAFETY_POLL_INTERVAL_MS = 120_000L
        const val EVENT_REFRESH_DEBOUNCE_MS = 300L

        internal fun alertNewApprovals(
            approvals: List<BotApprovalItem>,
            allowAlerts: Boolean,
            devicePrefs: DevicePrefs,
            approvalNotifier: ApprovalNotifier,
            hostId: String? = null,
            environmentId: String? = null,
            deviceId: String? = null,
        ) {
            val notified = devicePrefs.notifiedApprovalIds()
            val stillPending = ApprovalAlertPolicy.retain(approvals, notified)
            (notified - stillPending).forEach(approvalNotifier::cancel)
            if (!allowAlerts) {
                devicePrefs.setNotifiedApprovalIds(stillPending)
                return
            }
            val reconciled = approvalNotifier.reconcileAfterPermissionGrant(
                pendingApprovals = approvals,
                hostId = hostId,
                environmentId = environmentId,
                deviceId = deviceId,
            )
            val fresh = ApprovalAlertPolicy.newApprovals(approvals, stillPending + reconciled)
            val postedFresh = fresh.mapNotNull { item ->
                if (approvalNotifier.post(item = item, hostId = hostId, environmentId = environmentId, deviceId = deviceId)) {
                    item.approvalId
                } else {
                    null
                }
            }
            devicePrefs.setNotifiedApprovalIds(stillPending + reconciled + postedFresh)
        }
    }
}

@HiltViewModel
class InboxViewModel internal constructor(
    private val resolveApproval: ResolveApprovalUseCase,
    private val approvalFeedStore: ApprovalFeedStateStore,
    private val dispatchLedger: ApprovalDispatchLedger,
    private val hostRepository: HostConnectionRepository,
    private val sessionExpiry: SessionExpiry,
    private val approveOutboundSend: ApproveOutboundSendUseCase,
    private val clockMs: () -> Long,
) : ViewModel() {
    @Inject
    constructor(
        resolveApproval: ResolveApprovalUseCase,
        approvalFeedStore: ApprovalFeedStateStore,
        dispatchLedger: ApprovalDispatchLedger,
        hostRepository: HostConnectionRepository,
        sessionExpiry: SessionExpiry,
        approveOutboundSend: ApproveOutboundSendUseCase,
    ) : this(
        resolveApproval,
        approvalFeedStore,
        dispatchLedger,
        hostRepository,
        sessionExpiry,
        approveOutboundSend,
        System::currentTimeMillis,
    )

    private val mutableState = MutableStateFlow(
        InboxUiState(readState = ApprovalScreenReadState.Loading),
    )
    val state: StateFlow<InboxUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<InboxUiEffect>(Channel.BUFFERED)
    val effects: Flow<InboxUiEffect> = effectChannel.receiveAsFlow()

    private var lastSessionKey: HostSessionKey? = null

    init {
        viewModelScope.launch {
            combine(
                hostRepository.activeProfile,
                sessionExpiry.epochs,
                approvalFeedStore.state,
            ) { host, epochs, storedEntry ->
                Triple(host, epochs, storedEntry)
            }.collect { (host, epochs, storedEntry) ->
                val currentKey = host?.toSessionKey()
                val sessionChanged = lastSessionKey != null && currentKey != lastSessionKey
                lastSessionKey = currentKey
                val matchedFeed = storedEntry
                    ?.takeIf { currentKey != null && it.sessionKey == currentKey }
                    ?.feedState
                val nextReadState = when {
                    host == null -> ApprovalScreenReadState.Disconnected
                    epochs[host.id] == host.pairedAtEpochMs -> ApprovalScreenReadState.AuthExpired
                    matchedFeed == null -> ApprovalScreenReadState.Loading
                    matchedFeed is ApprovalFeedState.Error -> ApprovalScreenReadState.Error(
                        kind = matchedFeed.kind,
                        message = matchedFeed.message,
                        httpStatus = matchedFeed.httpStatus,
                    )
                    else -> ApprovalScreenReadState.Authoritative
                }
                if (sessionChanged) {
                    dispatchLedger.reset()
                    dispatch(InboxUiIntent.HostSessionReset(nextReadState))
                } else {
                    dispatch(InboxUiIntent.FeedReadStateChanged(nextReadState))
                }
            }
        }
        viewModelScope.launch {
            dispatchLedger.state.collect { snapshot ->
                val terminalIds = snapshot.states
                    .filterValues { it == ApprovalLifecycleState.TERMINAL_CONFLICT }
                    .keys
                dispatch(InboxUiIntent.DispatchMetricsChanged(snapshot.metrics, terminalIds))
            }
        }
    }

    fun dispatch(intent: InboxUiIntent) {
        val reduction = InboxReducer.reduce(mutableState.value, intent)
        mutableState.value = reduction.state
        reduction.effects.forEach { effect ->
            when (effect) {
                is InboxUiEffect.ExecuteDecision -> submitDecision(effect.item, effect.scope, effect.rejectionReason)
                is InboxUiEffect.ExecuteOutboundSend -> submitOutboundSend(effect.item, effect.needsApproval)
                is InboxUiEffect.CheckOutboundSend -> checkOutboundSend(effect.item)
                else -> effectChannel.trySend(effect)
            }
        }
    }

    private fun submitDecision(item: BotApprovalItem, scope: ApprovalScopeChoice, rejectionReason: String?) {
        val sessionKey = lastSessionKey
        viewModelScope.launch {
            if (lastSessionKey != sessionKey) return@launch
            decisionBlock(item, sessionKey)?.let { reason ->
                dispatch(InboxUiIntent.DecisionFailed(item.approvalId, reason))
                return@launch
            }
            resolveApproval(
                item = item,
                decision = decisionFor(item, scope, rejectionReason),
            ).onSuccess { outcome ->
                dispatch(InboxUiIntent.DecisionCompleted(outcome))
            }.onFailure { error ->
                dispatch(InboxUiIntent.DecisionFailed(item.approvalId, error.message ?: "승인 요청 전송 실패"))
            }
        }
    }

    private fun decisionBlock(item: BotApprovalItem, sessionKey: HostSessionKey?, sendsOnly: Boolean = false): String? {
        val entry = approvalFeedStore.state.value
        val feed = entry?.feedState as? ApprovalFeedState.Loaded
        val unconfirmed = "현재 승인 요청과 권한을 목록에서 다시 확인하세요."
        if (sendingHost(sessionKey) == null || entry?.sessionKey != sessionKey || feed == null) return unconfirmed
        if (sendsOnly && state.value.hasLeftSendList(item, feed.items)) return null
        if (!InboxReducer.matchesCurrentApproval(state.value, item, feed.items)) return unconfirmed
        val isExpired = item.expiresAtEpochMs > 0L && clockMs() >= item.expiresAtEpochMs
        return if (isExpired) "승인 요청이 만료되었습니다. 목록을 새로고침하세요." else null
    }

    private fun sendingHost(sessionKey: HostSessionKey?): HostProfile? =
        hostRepository.activeProfile.value?.takeIf {
            it.toSessionKey() == sessionKey && !sessionExpiry.isExpired(it) && MobileScope.isMobileOwner(it.scope)
        }

    private fun decisionFor(item: BotApprovalItem, scope: ApprovalScopeChoice, rejectionReason: String?) =
        ApprovalDecision(
            approvalId = item.approvalId,
            scope = scope,
            rejectionReason = rejectionReason,
            cardId = item.cardId.ifBlank { "apr:${item.approvalId}" },
            payloadSha256 = item.descriptor.payloadSha256,
            policyEpoch = item.descriptor.policyEpoch,
            stoppedRun = item.stoppedRunTarget,
        )

    private fun submitOutboundSend(item: BotApprovalItem, needsApproval: Boolean) {
        val sessionKey = lastSessionKey
        viewModelScope.launch {
            if (lastSessionKey != sessionKey) return@launch
            val blocked = decisionBlock(item, sessionKey, sendsOnly = !needsApproval)
            val host = sendingHost(sessionKey)
            val result = if (blocked != null || host == null) {
                OutboundSendResult.Refused(blocked.orEmpty())
            } else {
                approveOutboundSend(
                    host = host,
                    item = item,
                    decision = if (needsApproval) decisionFor(item, ApprovalScopeChoice.ONCE, null) else null,
                    onApproved = { if (lastSessionKey == sessionKey) dispatch(InboxUiIntent.OutboundSendApproved(item.approvalId)) },
                )
            }
            if (lastSessionKey == sessionKey) dispatch(InboxUiIntent.OutboundSendSettled(item.approvalId, result))
        }
    }

    private fun checkOutboundSend(item: BotApprovalItem) {
        val sessionKey = lastSessionKey
        viewModelScope.launch {
            val host = sendingHost(sessionKey)
            val answered = host?.let { approveOutboundSend(it, item, decision = null, onApproved = {}) }
            val result = answered?.takeUnless { it is OutboundSendResult.Refused } ?: OutboundSendResult.Unanswered
            if (lastSessionKey == sessionKey) dispatch(InboxUiIntent.OutboundSendSettled(item.approvalId, result))
        }
    }

    /** Approvals always come from the latest snapshot; the phone keeps no copy of its own. */
    fun setApprovals(items: List<BotApprovalItem>) = dispatch(InboxUiIntent.Loaded(items))
}

@HiltViewModel
class BotLiveViewModel @Inject constructor(
    private val observeBotLiveRun: ObserveBotLiveRunUseCase,
    private val genUi: GenUiRepository,
    private val botChat: BotChatRepository,
    private val botBrowser: BotBrowserRepository,
    private val botOperations: BotOperationsRepository,
    private val deskRealtime: DeskRealtimeRepository,
) : ViewModel() {

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()

    private val submittedChannel = Channel<String>(Channel.BUFFERED)

    /** Ids of approvals the host created from a submitted form; the shell refreshes the board when one arrives. */
    val submittedApprovals: Flow<String> = submittedChannel.receiveAsFlow()

    private val deletedChannel = Channel<String>(Channel.BUFFERED)
    val deletedBots: Flow<String> = deletedChannel.receiveAsFlow()

    private val formsByBot = mutableMapOf<String, MutableMap<String, FormSubmitState>>()
    private var activeFormBotId: String? = null
    private var connectionGeneration = 0L
    private val botSubmitEpoch = mutableMapOf<String, Long>()
    private val formSubmitJobsByBot = mutableMapOf<String, MutableSet<Job>>()
    private val mutableForms = MutableStateFlow<ImmutableMap<String, FormSubmitState>>(persistentMapOf())
    val formStates: StateFlow<ImmutableMap<String, FormSubmitState>> = mutableForms.asStateFlow()

    private val mutableBrowserScreenshots =
        MutableStateFlow<ImmutableMap<String, EvidenceViewModel.ImageState>>(persistentMapOf())
    val browserScreenshots: StateFlow<ImmutableMap<String, EvidenceViewModel.ImageState>> =
        mutableBrowserScreenshots.asStateFlow()

    private fun updateFormState(
        targetBotId: String,
        blockId: String,
        state: FormSubmitState,
        createIfMissing: Boolean = false,
    ) {
        val botForms = if (createIfMissing) {
            formsByBot.getOrPut(targetBotId) { mutableMapOf() }
        } else {
            formsByBot[targetBotId] ?: return
        }
        botForms[blockId] = state
        if (activeFormBotId == targetBotId) {
            mutableForms.value = botForms.toImmutableMap()
        }
    }

    private fun submissionThread(botId: String): GenUiThread? =
        (genUiThread ?: genUi.threadFor(botId).takeIf { connectionGeneration == 0L })?.takeIf { it.botId == botId }

    fun formOrigin(shown: BotLiveUiState, previous: GenUiThread?): GenUiThread? =
        genUiThread.takeIf { shown == mutableState.value } ?: previous

    fun submitForm(
        botId: String,
        block: GenUiGateResult.Allowed,
        values: Map<String, String>,
        origin: GenUiThread? = submissionThread(botId),
    ) {
        val thread = submissionThread(botId)?.takeIf { it == origin } ?: return
        val current = formsByBot[botId]?.get(block.id)
        if (
            !block.isOpen ||
            genUiAccessDeniedBotId == botId ||
            genUi.currentHold(thread).covers(block.blockId) ||
            current is FormSubmitState.Submitting ||
            current is FormSubmitState.Accepted ||
            current is FormSubmitState.AlreadySubmitted
        ) {
            return
        }
        val generation = botGeneration
        val connGeneration = connectionGeneration
        val targetBotEpoch = botSubmitEpoch[botId] ?: 0L
        if (activeFormBotId == null) {
            activeFormBotId = botId
        }
        updateFormState(botId, block.id, FormSubmitState.Submitting, createIfMissing = true)
        val submitted = block.payload.fields.associate { field -> field.id to (values[field.id] ?: field.value).trim() }
            .filterValues { it.isNotEmpty() }
        lateinit var submitJob: Job
        submitJob = viewModelScope.launch {
            genUi.submit(thread, block.blockId, submitted)
                .onSuccess {
                    if (connGeneration != connectionGeneration || targetBotEpoch != (botSubmitEpoch[botId] ?: 0L)) return@onSuccess
                    updateFormState(botId, block.id, FormSubmitState.Accepted(it.approvalId))
                    submittedChannel.trySend(it.approvalId)
                    if (generation == botGeneration && activeFormBotId == botId) {
                        effectChannel.trySend("접수했습니다 · 승인 카드로 올라갔습니다")
                        hydrateGenUiBlocks(botId, mutableState.value.bot?.displayName.orEmpty())
                    }
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (connGeneration != connectionGeneration || targetBotEpoch != (botSubmitEpoch[botId] ?: 0L)) return@onFailure
                    when (error) {
                        is GenUiAlreadySubmittedException -> {
                            val message = error.message ?: "이미 보낸 폼입니다"
                            updateFormState(botId, block.id, FormSubmitState.AlreadySubmitted(message))
                            submittedChannel.trySend(block.blockId)
                            if (generation == botGeneration && activeFormBotId == botId) {
                                effectChannel.trySend("$message · 확인 대기 승인 카드를 확인하세요")
                                hydrateGenUiBlocks(botId, mutableState.value.bot?.displayName.orEmpty())
                            }
                        }
                        is UnauthorizedSessionException -> {
                            val message = "연결이 만료됐습니다. 기기를 다시 연결하세요."
                            updateFormState(botId, block.id, FormSubmitState.Failed(message))
                            if (generation == botGeneration && activeFormBotId == botId) {
                                effectChannel.trySend(message)
                            }
                        }
                        is HostNotConnectedException, is IOException -> {
                            val message = "호스트 연결을 확인한 뒤 다시 시도하세요."
                            updateFormState(botId, block.id, FormSubmitState.Failed(message))
                            if (generation == botGeneration && activeFormBotId == botId) {
                                effectChannel.trySend(message)
                            }
                        }
                        else -> {
                            val message = error.message ?: "봇에 보내지 못했습니다"
                            updateFormState(botId, block.id, FormSubmitState.Failed(message))
                            if (generation == botGeneration && activeFormBotId == botId) {
                                effectChannel.trySend(message)
                            }
                        }
                    }
                }
        }
        val jobsForBot = formSubmitJobsByBot.getOrPut(botId) { mutableSetOf() }
        jobsForBot.add(submitJob)
        submitJob.invokeOnCompletion {
            formSubmitJobsByBot[botId]?.let { set ->
                set.remove(submitJob)
                if (set.isEmpty()) formSubmitJobsByBot.remove(botId)
            }
        }
    }

    private val mutableState = MutableStateFlow(BotLiveUiState())
    val state: StateFlow<BotLiveUiState> = mutableState.asStateFlow()

    private val mutableComposerState = MutableStateFlow(BotChatComposerState())
    val composerState: StateFlow<BotChatComposerState> = mutableComposerState.asStateFlow()

    private var streamJob: Job? = null
    private var realtimeJob: Job? = null
    private var genUiHoldJob: Job? = null
    private var genUiThread: GenUiThread? = null
    private var historyJob: Job? = null
    private var historySyncJob: Job? = null
    private var genUiHydrateJob: Job? = null
    private var pendingReplyPollJob: Job? = null
    private var deleteBotJob: Job? = null
    private var attachedRunId: String? = null
    private var isThreadVisible: Boolean = true
    private var botGeneration = 0L
    private var loadHistoryGeneration = 0L
    private var freshEpoch = 0
    private var hasSeenRealtimeDisconnect = false
    private var genUiHydrateGeneration = 0L
    private var hydratedGenUiBotId: String? = null
    private var hydratedGenUiBlocks: List<GenUiGateResult> = emptyList()
    private var genUiAccessDeniedBotId: String? = null
    private val invalidatedGenUiActivitiesByBot = mutableMapOf<String, MutableMap<String, Long>>()
    private data class PendingReplyRefresh(
        val conversationId: String,
        val contentRevision: Long?,
        val phase: BotMessagePhase,
    )

    private data class RefreshedReplyKey(
        val contentRevision: Long?,
        val phase: BotMessagePhase,
    )

    private val refreshedReplies = mutableMapOf<String, RefreshedReplyKey>()
    private val pendingReplies = mutableMapOf<String, PendingReplyRefresh>()
    private var replyRefreshJob: Job? = null
    private val screenshotLoadSemaphore = Semaphore(BoundedPaging.MAX_CONCURRENT_MEDIA_LOADS)
    private val stagedHandoffDrafts = mutableMapOf<String, String>()
    private val draftsByBotId = mutableMapOf<String, ComposerDraftSnapshot>()
    private val sendingBotIds = mutableSetOf<String>()
    private data class BotStopKey(
        val connectionGeneration: Long,
        val target: BotStopTarget,
    )

    private data class BotStopRecord(
        val requestId: Long,
        val state: BotStopState,
    )

    private val stopsByTurn = mutableMapOf<BotStopKey, BotStopRecord>()
    private val stopJobs = mutableMapOf<BotStopKey, Job>()
    private val liveProgressMessageIds = mutableMapOf<Pair<String, String>, String>()
    private var nextStopRequestId = 0L

    private fun isFinalBotMessage(message: BotChatMessage): Boolean =
        message.phase.isFinal || message.isFinal == true

    private fun isActivePendingAssistantMessage(message: BotChatMessage): Boolean =
        message.role == BotChatRole.ASSISTANT &&
            !isFinalBotMessage(message) &&
            (message.phase.isActiveProgress || (!message.phase.isFinal && message.isFinal == false))

    private fun resolveStopTarget(state: BotLiveUiState): BotStopTarget? {
        val botId = state.bot?.botId ?: return null
        val conversationId = state.conversationId ?: return null
        if (!isValidBotStopSegment(botId) || !isValidBotStopSegment(conversationId)) return null
        val terminalIds = state.streamState.terminalMessageIds
        val liveMessageId = liveProgressMessageIds[botId to conversationId]
        if (liveMessageId != null &&
            liveMessageId.isNotBlank() &&
            liveMessageId !in terminalIds &&
            state.chatMessages.none { it.messageId == liveMessageId && isFinalBotMessage(it) }
        ) {
            return BotStopTarget(botId = botId, conversationId = conversationId, messageId = liveMessageId)
        }
        val pendingChatMessage = state.chatMessages.lastOrNull { message ->
            message.conversationId == conversationId &&
                message.messageId.isNotBlank() &&
                message.messageId !in terminalIds &&
                isActivePendingAssistantMessage(message)
        }
        return pendingChatMessage?.let {
            BotStopTarget(
                botId = botId,
                conversationId = conversationId,
                messageId = it.messageId,
            )
        }
    }

    private fun projectConversationStop() {
        val current = mutableState.value
        val activeTarget = resolveStopTarget(current)
        val stopState = activeTarget?.let { target ->
            stopsByTurn[BotStopKey(connectionGeneration, target)]?.state
        }
        if (current.activeStopTarget != activeTarget || current.conversationStop != stopState) {
            mutableState.value = current.copy(
                activeStopTarget = activeTarget,
                conversationStop = stopState,
            )
        }
    }

    private fun recordConversationTerminal(
        botId: String,
        conversationId: String,
        messageId: String,
    ) {
        val key = BotStopKey(
            connectionGeneration = connectionGeneration,
            target = BotStopTarget(
                botId = botId,
                conversationId = conversationId,
                messageId = messageId,
            ),
        )
        if (stopsByTurn.remove(key)?.state?.phase?.isInProgress == true) {
            freshEpoch += 1
        }
        val scope = botId to conversationId
        if (liveProgressMessageIds[scope] == messageId) {
            liveProgressMessageIds.remove(scope)
        }
    }

    private fun reconcileConversationStops(
        botId: String,
        conversationId: String,
        messages: List<BotChatMessage>,
    ) {
        val activeIds = mutableSetOf<String>()
        for (message in messages) {
            if (message.role == BotChatRole.ASSISTANT && message.messageId.isNotBlank()) {
                if (isFinalBotMessage(message)) {
                    recordConversationTerminal(botId, conversationId, message.messageId)
                } else if (isActivePendingAssistantMessage(message)) {
                    activeIds += message.messageId
                }
            }
        }
        val iterator = stopsByTurn.entries.iterator()
        while (iterator.hasNext()) {
            val (key, record) = iterator.next()
            if (key.connectionGeneration == connectionGeneration &&
                key.target.botId == botId &&
                key.target.conversationId == conversationId &&
                !record.state.phase.isInProgress &&
                key.target.messageId !in activeIds
            ) {
                iterator.remove()
            }
        }
    }

    fun stopConversation(target: BotStopTarget) {
        val current = mutableState.value
        if (current.bot?.botId != target.botId) return
        if (current.conversationId != target.conversationId) return
        if (!isValidBotStopSegment(target.botId) ||
            !isValidBotStopSegment(target.conversationId) ||
            target.messageId.isBlank()
        ) {
            return
        }
        val activeTarget = resolveStopTarget(current)
        val matchingPending = current.chatMessages.any { message ->
            message.conversationId == target.conversationId &&
                message.messageId == target.messageId &&
                isActivePendingAssistantMessage(message)
        }
        if (activeTarget != target && !matchingPending) return
        val connGen = connectionGeneration
        val key = BotStopKey(connGen, target)
        val existing = stopsByTurn[key]
        if (existing != null && existing.state.phase.isInProgress) return
        if (stopJobs[key]?.isActive == true) return
        val requestId = ++nextStopRequestId
        stopsByTurn[key] = BotStopRecord(
            requestId = requestId,
            state = BotStopState(target = target, phase = BotStopPhase.IN_FLIGHT),
        )
        projectConversationStop()
        lateinit var launchedJob: Job
        launchedJob = viewModelScope.launch {
            try {
                val result = botChat.stopConversation(target.botId, target.conversationId)
                if (connGen != connectionGeneration) return@launch
                val existing = stopsByTurn[key]
                if (existing == null || existing.requestId != requestId) return@launch
                result.onSuccess {
                    stopsByTurn[key] = BotStopRecord(
                        requestId = requestId,
                        state = BotStopState(target = target, phase = BotStopPhase.REQUESTED),
                    )
                }.onFailure { error ->
                    val message = error.message ?: "답변 중지 요청을 확인하지 못했습니다"
                    stopsByTurn[key] = BotStopRecord(
                        requestId = requestId,
                        state = BotStopState(
                            target = target,
                            phase = BotStopPhase.UNCONFIRMED,
                            error = message,
                        ),
                    )
                    val shown = mutableState.value
                    if (shown.bot?.botId == target.botId && shown.conversationId == target.conversationId) {
                        effectChannel.trySend(message)
                    }
                }
                projectConversationStop()
            } finally {
                if (stopJobs[key] === launchedJob) {
                    stopJobs.remove(key)
                }
            }
        }
        stopJobs[key] = launchedJob
    }

    private val schedulePreviewCoordinator = SchedulePreviewCoordinator(
        botOperations = botOperations,
        scope = viewModelScope,
    )
    val schedulePreviewState: StateFlow<com.agentflow.mobile.core.model.SchedulePreviewState> =
        schedulePreviewCoordinator.state

    fun requestSchedulePreview(
        request: com.agentflow.mobile.core.model.SchedulePreviewRequest?,
        forceRetry: Boolean = false,
    ) {
        schedulePreviewCoordinator.request(request, forceRetry = forceRetry)
    }

    fun clearSchedulePreview() {
        schedulePreviewCoordinator.clear()
    }

    fun resetConnection() {
        isThreadVisible = false
        attachedRunId = null
        botGeneration++
        schedulePreviewCoordinator.onHostChanged()
        connectionGeneration++
        loadHistoryGeneration++
        genUiHydrateGeneration++
        botSubmitEpoch.clear()
        formSubmitJobsByBot.values.flatten().forEach { it.cancel() }
        formSubmitJobsByBot.clear()
        deleteBotJob?.cancel()
        deleteBotJob = null
        streamJob?.cancel()
        streamJob = null
        realtimeJob?.cancel()
        realtimeJob = null
        genUiHoldJob?.cancel()
        genUiHoldJob = null
        genUiThread = null
        historyJob?.cancel()
        historyJob = null
        historySyncJob?.cancel()
        historySyncJob = null
        genUiHydrateJob?.cancel()
        genUiHydrateJob = null
        hydratedGenUiBotId = null
        hydratedGenUiBlocks = emptyList()
        genUiAccessDeniedBotId = null
        invalidatedGenUiActivitiesByBot.clear()
        pendingReplyPollJob?.cancel()
        pendingReplyPollJob = null
        hasSeenRealtimeDisconnect = false
        replyRefreshJob?.cancel()
        replyRefreshJob = null
        refreshedReplies.clear()
        pendingReplies.clear()
        stopJobs.values.forEach { it.cancel() }
        stopJobs.clear()
        stopsByTurn.clear()
        liveProgressMessageIds.clear()
        stagedHandoffDrafts.clear()
        draftsByBotId.clear()
        sendingBotIds.clear()
        formsByBot.clear()
        activeFormBotId = null
        mutableForms.value = persistentMapOf()
        while (submittedChannel.tryReceive().isSuccess) {}
        while (deletedChannel.tryReceive().isSuccess) {}
        while (effectChannel.tryReceive().isSuccess) {}
        mutableBrowserScreenshots.value = persistentMapOf()
        mutableState.value = BotLiveUiState()
        mutableComposerState.value = BotChatComposerState()
    }

    private fun saveCurrentBotDraft() {
        val currentBotId = mutableState.value.bot?.botId?.trim()?.takeIf { it.isNotEmpty() } ?: return
        val composer = mutableComposerState.value
        val snapshot = ComposerDraftSnapshot(text = composer.input, attachments = composer.attachments)
        if (snapshot.hasContent) {
            draftsByBotId[currentBotId] = snapshot
        } else {
            draftsByBotId.remove(currentBotId)
        }
    }

    private fun removeDeliveredDraft(botId: String, sentText: String, sentAttachmentIds: Set<String>) {
        val saved = draftsByBotId[botId] ?: return
        val remaining = ComposerDraftSnapshot(
            text = if (saved.text.trim() == sentText) "" else saved.text,
            attachments = saved.attachments.filterNot { it.id in sentAttachmentIds }.toImmutableList(),
        )
        if (remaining.hasContent) {
            draftsByBotId[botId] = remaining
        } else {
            draftsByBotId.remove(botId)
        }
    }

    fun stageHandoffDraft(botId: String, prompt: String?) {
        val normalizedBotId = botId.trim()
        if (normalizedBotId.isEmpty()) return
        val normalizedPrompt = prompt?.trim()?.takeIf { it.isNotEmpty() }
        if (normalizedPrompt == null) {
            stagedHandoffDrafts.remove(normalizedBotId)
        } else {
            stagedHandoffDrafts[normalizedBotId] = normalizedPrompt
        }
    }

    fun consumeStagedHandoffDraft(botId: String): String? =
        stagedHandoffDrafts.remove(botId.trim())

    fun attach(bot: BotSummary) {
        val thread = genUi.threadFor(bot.botId)
        if (genUiThread != null && genUiThread?.host != thread.host) resetConnection()
        genUiThread = thread
        isThreadVisible = true
        val current = mutableState.value
        val sameBot = current.bot?.botId == bot.botId
        val sameRun = attachedRunId == bot.activeRunId
        val streamStatus = current.streamState.connectionStatus
        val streamDisconnected = streamJob?.isActive != true ||
            realtimeJob == null ||
            streamStatus == AgUiConnectionStatus.FAILED ||
            (current.isLiveAttached && streamStatus == AgUiConnectionStatus.IDLE)
        val stagedPrompt = consumeStagedHandoffDraft(bot.botId)

        if (sameBot && sameRun && !streamDisconnected) {
            mutableState.value = BotLiveReducer.reduce(current, BotLiveUiIntent.BotLoaded(bot)).state
            projectConversationStop()
            if (stagedPrompt != null && mutableComposerState.value.input.isBlank()) {
                mutableComposerState.value = mutableComposerState.value.copy(input = stagedPrompt)
            }
            if (hydratedGenUiBotId != bot.botId) {
                hydrateGenUiBlocks(bot.botId, bot.displayName)
            }
            syncPendingReplyPolling(bot.botId)
            return
        }

        attachedRunId = bot.activeRunId
        if (!sameBot) {
            saveCurrentBotDraft()
            botGeneration++
            schedulePreviewCoordinator.clear()
            activeFormBotId = bot.botId
            mutableForms.value = formsByBot[bot.botId]?.toImmutableMap() ?: persistentMapOf()
            loadHistoryGeneration++
            genUiHydrateGeneration++
            genUiHydrateJob?.cancel()
            genUiHydrateJob = null
            hydratedGenUiBotId = null
            hydratedGenUiBlocks = emptyList()
            if (genUiAccessDeniedBotId != bot.botId) {
                genUiAccessDeniedBotId = null
            }
            refreshedReplies.clear()
            replyRefreshJob?.cancel()
            replyRefreshJob = null
            pendingReplies.clear()
            historySyncJob?.cancel()
            historySyncJob = null
            pendingReplyPollJob?.cancel()
            pendingReplyPollJob = null
            hasSeenRealtimeDisconnect = false
            freshEpoch += 1
            mutableState.value = BotLiveUiState(
                bot = bot,
                genUiHold = genUi.currentHold(thread),
                isLoadingHistory = true,
            )
            projectConversationStop()
            val initialDeepDrill = bot.slug.trim().lowercase().let { slug ->
                slug == "deep-drill" || slug.startsWith("deep-drill-")
            }
            val restoredDraft = draftsByBotId[bot.botId] ?: ComposerDraftSnapshot()
            val restoredInput = when {
                restoredDraft.text.isNotEmpty() -> restoredDraft.text
                !stagedPrompt.isNullOrBlank() -> stagedPrompt
                else -> ""
            }
            mutableComposerState.value = BotChatComposerState(
                input = restoredInput,
                attachments = restoredDraft.attachments,
                deepDrill = initialDeepDrill,
                isSending = bot.botId in sendingBotIds,
            )
            historyJob?.cancel()
            val generation = botGeneration
            historyJob = viewModelScope.launch {
                supervisorScope {
                    launch { loadHistory(bot.botId) }
                    launch {
                        botChat.loadMcpInstalls()
                            .onSuccess { installs ->
                                if (generation != botGeneration) return@onSuccess
                                mutableState.value = BotLiveReducer.reduce(
                                    mutableState.value,
                                    BotLiveUiIntent.McpInstallsLoaded(installs),
                                ).state
                            }
                            .onFailure { error ->
                                if (error is CancellationException) throw error
                                if (generation != botGeneration) return@onFailure
                                val detail = error.message?.takeIf { it.isNotBlank() }
                                val message = if (detail != null) {
                                    "MCP 연결 목록을 불러오지 못했습니다: $detail"
                                } else {
                                    "MCP 연결 목록을 불러오지 못했습니다"
                                }
                                mutableState.value = BotLiveReducer.reduce(
                                    mutableState.value,
                                    BotLiveUiIntent.McpLoadFailed(message),
                                ).state
                            }
                    }
                    launch {
                        botChat.loadMcpPreview(botId = bot.botId)
                            .onSuccess { servers ->
                                if (generation != botGeneration) return@onSuccess
                                mutableState.value = BotLiveReducer.reduce(
                                    mutableState.value,
                                    BotLiveUiIntent.McpPreviewLoaded(servers),
                                ).state
                            }
                    }
                    launch { loadDetailInternal(bot.botId) }
                }
            }
            hydrateGenUiBlocks(bot.botId, bot.displayName)
        } else {
            hasSeenRealtimeDisconnect = false
            val nextConnectionStatus = if (streamStatus == AgUiConnectionStatus.FAILED ||
                streamStatus == AgUiConnectionStatus.RECONNECTING ||
                (current.isLiveAttached && streamStatus == AgUiConnectionStatus.IDLE)
            ) {
                AgUiConnectionStatus.RECONNECTING
            } else {
                AgUiConnectionStatus.CONNECTING
            }
            mutableState.value = current.copy(
                bot = bot,
                streamState = AgUiStreamState(connectionStatus = nextConnectionStatus),
                isLiveAttached = false,
            )
            projectConversationStop()
            if (stagedPrompt != null && mutableComposerState.value.input.isBlank()) {
                mutableComposerState.value = mutableComposerState.value.copy(input = stagedPrompt)
            }
            refreshHistory(bot.botId)
            viewModelScope.launch { loadDetailInternal(bot.botId) }
        }
        streamJob?.cancel()
        streamJob = viewModelScope.launch {
            observeBotLiveRun(thread, bot.activeRunId).collect { signal ->
                val event = (signal as? AgUiStreamSignal.EventReceived)?.event
                if (shouldDropSseProgressEvent(event)) return@collect
                val before = mutableState.value.streamState.activities
                mutableState.value = BotLiveReducer.reduce(
                    mutableState.value,
                    BotLiveUiIntent.StreamUpdated(signal),
                ).state
                projectConversationStop()
                genUi.holdUnverifiedCards(thread, signal, before, mutableState.value.streamState.activities)
                val isLive = signal == AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE)
                if (isLive && genUi.currentHold(thread).needsRead) {
                    hydrateGenUiBlocks(bot.botId, bot.displayName)
                }
                val custom = event as? AgUiEvent.Custom
                custom?.terminalChatMessage()?.let { handleRealtimeEvent(bot.botId, it) }
                rebuildGenUiBlocks(bot.botId, bot.displayName)
            }
        }
        realtimeJob?.cancel()
        realtimeJob = viewModelScope.launch {
            deskRealtime.observePersonalEvents().collect { event ->
                handleRealtimeEvent(bot.botId, event)
            }
        }
        genUiHoldJob?.cancel()
        genUiHoldJob = viewModelScope.launch {
            launch { showHold(thread) }
            recoverHeldCards(thread, bot.displayName)
        }
    }

    private suspend fun showHold(thread: GenUiThread) {
        genUi.observeHold(thread).collect { hold ->
            mutableState.value = BotLiveReducer.reduce(
                mutableState.value,
                BotLiveUiIntent.GenUiHoldChanged(hold),
            ).state
        }
    }

    private suspend fun recoverHeldCards(thread: GenUiThread, botDisplayName: String) {
        genUi.observeHold(thread).map { it.needsRead }.distinctUntilChanged().collectLatest { needsRead ->
            var waitMs = GEN_UI_RECOVERY_INITIAL_DELAY_MS
            while (needsRead && genUiAccessDeniedBotId != thread.botId) {
                delay(waitMs)
                hydrateGenUiBlocks(thread.botId, botDisplayName)
                genUiHydrateJob?.join()
                waitMs = (waitMs * 2).coerceAtMost(GEN_UI_RECOVERY_MAX_DELAY_MS)
            }
        }
    }

    fun setVisible(botId: String, visible: Boolean) {
        if (mutableState.value.bot?.botId != botId) return
        if (!visible) {
            isThreadVisible = false
            freshEpoch += 1
            pendingReplyPollJob?.cancel()
            pendingReplyPollJob = null
            streamJob?.cancel()
            streamJob = null
            realtimeJob?.cancel()
            realtimeJob = null
            genUiHoldJob?.cancel()
            genUiHoldJob = null
            return
        }
        val wasHidden = !isThreadVisible
        isThreadVisible = true
        if (wasHidden || streamJob?.isActive != true || realtimeJob == null) {
            reconnectIfDisconnected()
        } else if (historyJob?.isActive != true) {
            refreshHistory(botId)
        }
        syncPendingReplyPolling(botId)
    }

    fun refreshHistory(botId: String) {
        if (mutableState.value.bot?.botId != botId) return
        val generation = botGeneration
        val currentConvId = mutableState.value.conversationId?.trim()?.takeIf { it.isNotEmpty() }
        val botDisplayName = mutableState.value.bot?.displayName.orEmpty()
        hydrateGenUiBlocks(botId, botDisplayName)
        historySyncJob?.cancel()
        historySyncJob = viewModelScope.launch {
            if (generation != botGeneration) return@launch
            loadHistory(botId, currentConvId)
        }
    }

    private fun hydrateGenUiBlocks(botId: String, botDisplayName: String) {
        val thread = genUiThread?.takeIf { it.botId == botId } ?: return
        val generation = botGeneration
        val hydrateGen = ++genUiHydrateGeneration
        genUiHydrateJob?.cancel()
        genUiHydrateJob = viewModelScope.launch {
            val previousHold = genUi.currentHold(thread)
            val result = genUi.loadBlocks(thread)
            if (generation != botGeneration ||
                hydrateGen != genUiHydrateGeneration ||
                mutableState.value.bot?.botId != botId
            ) {
                return@launch
            }
            result.onSuccess { rawBlocks ->
                val resolvedName = mutableState.value.bot?.displayName?.takeIf { it.isNotBlank() } ?: botDisplayName
                if (genUiAccessDeniedBotId == botId) {
                    genUiAccessDeniedBotId = null
                }
                hydratedGenUiBotId = botId
                hydratedGenUiBlocks = GenUiActivityMapper.evaluateStoredBlocks(resolvedName, rawBlocks)
                val hold = genUi.currentHold(thread)
                val recovered = hydratedGenUiBlocks.map(GenUiActivityMapper::cardKey)
                    .filterTo(mutableSetOf()) { !hold.covers(it) && (previousHold.covers(it) || it in hold.recoveredBlockIds) }
                val shownOrder = mutableState.value.genUiBlocks.map(GenUiActivityMapper::cardKey)
                if (recovered.isNotEmpty()) {
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.GenUiRecovered(recovered),
                    ).state
                }
                rebuildGenUiBlocks(botId, resolvedName, shownOrder)
            }.onFailure { error ->
                if (error is UnauthorizedSessionException || error is SecurityException) {
                    genUiAccessDeniedBotId = botId
                    if (hydratedGenUiBotId == botId) {
                        hydratedGenUiBotId = null
                        hydratedGenUiBlocks = emptyList()
                    }
                    invalidateCachedGenUiActivities(botId, mutableState.value.streamState.activities.values)
                    formsByBot.remove(botId)
                    if (activeFormBotId == botId) {
                        mutableForms.value = persistentMapOf()
                    }
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.GenUiEvaluated(emptyList()),
                    ).state
                }
            }
        }
    }

    private fun invalidateCachedGenUiActivities(botId: String, activities: Collection<com.agentflow.mobile.core.agui.AgUiActivity>) {
        val cutoffs = invalidatedGenUiActivitiesByBot.getOrPut(botId) { mutableMapOf() }
        activities.forEach { activity ->
            if (A2UiRawJson.isGenUiActivity(activity.activityType)) {
                val prev = cutoffs[activity.messageId]
                if (prev == null || activity.updatedAt > prev) {
                    cutoffs[activity.messageId] = activity.updatedAt
                }
            }
        }
    }

    private fun rebuildGenUiBlocks(botId: String, botDisplayName: String, shownOrder: List<String> = emptyList()) {
        val current = mutableState.value
        val currentBot = current.bot ?: return
        if (currentBot.botId != botId) return
        if (genUiAccessDeniedBotId == botId) {
            invalidateCachedGenUiActivities(botId, current.streamState.activities.values)
            if (current.genUiBlocks.isNotEmpty()) {
                mutableState.value = BotLiveReducer.reduce(
                    current,
                    BotLiveUiIntent.GenUiEvaluated(emptyList()),
                ).state
            }
            return
        }
        val resolvedName = currentBot.displayName.takeIf { it.isNotBlank() } ?: botDisplayName
        val cutoffs = invalidatedGenUiActivitiesByBot[botId]
        val activeStreamActivities = if (cutoffs.isNullOrEmpty()) {
            current.streamState.activities.values
        } else {
            current.streamState.activities.values.filter { activity ->
                val cutoff = cutoffs[activity.messageId]
                cutoff == null || activity.updatedAt > cutoff
            }
        }
        val streamEvaluated = GenUiActivityMapper.evaluate(resolvedName, activeStreamActivities)
        val hydrated = if (hydratedGenUiBotId == botId) hydratedGenUiBlocks else emptyList()
        val hold = genUiThread?.let(genUi::currentHold) ?: GenUiHold()
        val merged = GenUiActivityMapper.mergeMonotonic(
            existing = current.genUiBlocks,
            incoming = hold.withoutDamagedReplacements(current.genUiBlocks, hydrated + streamEvaluated),
            activeConversationId = current.conversationId,
        ).sortedBy { card -> shownOrder.indexOf(GenUiActivityMapper.cardKey(card)).takeIf { it >= 0 } ?: shownOrder.size }
        if (hydratedGenUiBotId == botId) {
            hydratedGenUiBlocks = GenUiActivityMapper.withoutClosedCards(hydratedGenUiBlocks, merged)
        }
        mutableState.value = BotLiveReducer.reduce(
            current,
            BotLiveUiIntent.GenUiEvaluated(merged),
        ).state
    }

    private fun shouldDropSseProgressEvent(event: AgUiEvent?): Boolean {
        val eventConvId = when {
            event is AgUiEvent.BotChatProgress -> event.conversationId.trim()
            event is AgUiEvent.Custom && event.name.equals(AgUiEventParser.EVENT_BOT_CHAT_PROGRESS, ignoreCase = true) -> {
                val obj = event.value as? JsonObject ?: return true
                AgUiEventParser.parseBotChatProgress(obj, event.timestamp).conversationId.trim()
            }
            else -> return false
        }
        if (eventConvId.isEmpty()) return true
        val activeConv = mutableState.value.conversationId?.trim()?.takeIf { it.isNotEmpty() }
        return activeConv != null && eventConvId != activeConv
    }

    private fun isAlreadyRefreshed(
        messageId: String,
        contentRevision: Long?,
        phase: BotMessagePhase,
    ): Boolean {
        val recorded = refreshedReplies[messageId] ?: return false
        if (phase.isFinal && !recorded.phase.isFinal) return false
        val incomingRev = contentRevision ?: 0L
        val recordedRev = recorded.contentRevision ?: 0L
        if (contentRevision == null && recorded.contentRevision == null) {
            return recorded.phase.isFinal || recorded.phase == phase
        }
        return incomingRev <= recordedRev
    }

    private fun recordRefreshed(
        messageId: String,
        contentRevision: Long?,
        phase: BotMessagePhase,
    ) {
        val current = refreshedReplies[messageId]
        val nextRevision = when {
            current?.contentRevision == null -> contentRevision
            contentRevision == null -> current.contentRevision
            else -> maxOf(current.contentRevision, contentRevision)
        }
        val nextPhase = when {
            current == null -> phase
            phase.isFinal -> phase
            current.phase.isFinal -> current.phase
            else -> phase
        }
        refreshedReplies[messageId] = RefreshedReplyKey(
            contentRevision = nextRevision,
            phase = nextPhase,
        )
    }

    private enum class HistoryLoadOutcome {
        APPLIED,
        SUPERSEDED,
        FAILED,
    }

    private suspend fun loadHistory(
        botId: String,
        conversationId: String? = null,
        pendingBatch: Map<String, PendingReplyRefresh> = emptyMap(),
        suppressFailureUi: Boolean = false,
    ): HistoryLoadOutcome {
        val generation = botGeneration
        val requestHistoryGeneration = ++loadHistoryGeneration
        val activeConvAtStart = mutableState.value.conversationId?.trim()?.takeIf { it.isNotEmpty() }
        val requestBinding = BotHistoryRequestBinding(
            botId = botId,
            conversationId = activeConvAtStart,
        )
        val result = botChat.loadMessages(botId, conversationId)
        if (generation != botGeneration ||
            requestHistoryGeneration != loadHistoryGeneration ||
            mutableState.value.bot?.botId != botId
        ) return HistoryLoadOutcome.SUPERSEDED
        var outcome = HistoryLoadOutcome.FAILED
        result.onSuccess { thread ->
            val targetConvId = resolveBotHistoryTarget(
                activeBotId = mutableState.value.bot?.botId,
                activeConversationId = mutableState.value.conversationId,
                requestedBotId = requestBinding.botId,
                requestedConversationId = requestBinding.conversationId,
                responseConversationId = thread.conversationId,
            )
            val scopedMessages = filterMessagesForConversation(
                messages = thread.messages,
                activeConversationId = targetConvId,
            )
            val isFullHistory = pendingBatch.isEmpty()
            val replaceConversation = isFullHistory && targetConvId != null && scopedMessages.isEmpty()
            if (replaceConversation) {
                refreshedReplies.clear()
            }
            if (targetConvId != null) {
                for (message in scopedMessages) {
                    val requested = pendingBatch[message.messageId] ?: continue
                    val targetRev = requested.contentRevision
                    val messageRev = message.contentRevision
                    val reachedRevision = targetRev == null || (messageRev != null && messageRev >= targetRev)
                    val reachedPhase = !requested.phase.isFinal || !message.phase.isActiveProgress
                    if (reachedRevision && reachedPhase) {
                        val recordedPhase = if (message.phase == BotMessagePhase.UNKNOWN) {
                            requested.phase
                        } else {
                            message.phase
                        }
                        recordRefreshed(message.messageId, messageRev ?: targetRev, recordedPhase)
                    }
                }
            }
            val shownConversation = mutableState.value.conversationId
            val loaded = BotLiveReducer.reduce(
                mutableState.value,
                BotLiveUiIntent.HistoryLoaded(
                    conversationId = thread.conversationId,
                    messages = thread.messages,
                    replaceConversation = replaceConversation,
                    request = requestBinding,
                ),
            ).state
            if (shownConversation != null && shownConversation != loaded.conversationId) freshEpoch += 1
            if (targetConvId != null) {
                reconcileConversationStops(botId, targetConvId, scopedMessages)
            }
            mutableState.value = loaded.copy(historyEpoch = freshEpoch)
            projectConversationStop()
            rebuildGenUiBlocks(botId, mutableState.value.bot?.displayName.orEmpty())
            outcome = HistoryLoadOutcome.APPLIED
            syncPendingReplyPolling(botId)
        }.onFailure { error ->
            val isForbidden = error is AccessForbiddenException || error is SecurityException
            if (isForbidden || !suppressFailureUi || mutableState.value.chatMessages.isEmpty()) {
                mutableState.value = BotLiveReducer.reduce(
                    mutableState.value,
                    BotLiveUiIntent.HistoryFailed(
                        message = error.message ?: "대화 기록을 불러오지 못했습니다",
                        isForbidden = isForbidden,
                    ),
                ).state
            }
        }
        return outcome
    }

    private fun syncPendingReplyPolling(botId: String, forceStart: Boolean = false) {
        if (!isThreadVisible || mutableState.value.bot?.botId != botId) {
            pendingReplyPollJob?.cancel()
            pendingReplyPollJob = null
            return
        }
        if (!forceStart && !mutableState.value.hasPendingReply) {
            pendingReplyPollJob?.cancel()
            pendingReplyPollJob = null
            return
        }
        if (pendingReplyPollJob?.isActive == true) return
        val generation = botGeneration
        lateinit var launchedJob: Job
        launchedJob = viewModelScope.launch {
            var expectPendingPollsRemaining = if (forceStart && !mutableState.value.hasPendingReply) {
                FALLBACK_EXPECT_PENDING_POLLS
            } else {
                0
            }
            var consecutiveFailures = 0
            var polls = 0
            try {
                while (isActive &&
                    isThreadVisible &&
                    generation == botGeneration &&
                    mutableState.value.bot?.botId == botId &&
                    polls < MAX_ACTIVE_REPLY_POLLS
                ) {
                    val keepPolling = expectPendingPollsRemaining > 0 || mutableState.value.hasPendingReply
                    if (!keepPolling) break
                    val delayMs = (ACTIVE_REPLY_POLL_INTERVAL_MS shl consecutiveFailures.coerceAtMost(3))
                        .coerceAtMost(MAX_ACTIVE_REPLY_POLL_INTERVAL_MS)
                    delay(delayMs)
                    if (!isActive ||
                        !isThreadVisible ||
                        generation != botGeneration ||
                        mutableState.value.bot?.botId != botId
                    ) break
                    if (expectPendingPollsRemaining <= 0 && !mutableState.value.hasPendingReply) break
                    polls += 1
                    val currentConvId = mutableState.value.conversationId?.trim()?.takeIf { it.isNotEmpty() }
                    when (loadHistory(botId, currentConvId, suppressFailureUi = true)) {
                        HistoryLoadOutcome.APPLIED -> {
                            consecutiveFailures = 0
                            if (mutableState.value.hasPendingReply) {
                                expectPendingPollsRemaining = 0
                            } else if (expectPendingPollsRemaining > 0) {
                                expectPendingPollsRemaining -= 1
                            }
                            if (expectPendingPollsRemaining <= 0 && !mutableState.value.hasPendingReply) {
                                break
                            }
                        }
                        HistoryLoadOutcome.SUPERSEDED -> {
                            consecutiveFailures = 0
                        }
                        HistoryLoadOutcome.FAILED -> {
                            consecutiveFailures += 1
                        }
                    }
                }
            } finally {
                if (pendingReplyPollJob === launchedJob) {
                    pendingReplyPollJob = null
                }
            }
        }
        pendingReplyPollJob = launchedJob
    }

    private fun refreshReply(botId: String, event: DeskRealtimeEvent.BotChatMessageTerminal) {
        val messageId = event.messageId
        val eventConversationId = event.conversationId.trim()
        if (eventConversationId.isEmpty()) return
        if (isAlreadyRefreshed(messageId, event.contentRevision, event.phase)) return
        val existingPending = pendingReplies[messageId]
        if (existingPending != null) {
            val existingRev = existingPending.contentRevision
            val incomingRev = event.contentRevision
            val advancesFinality = event.phase.isFinal && !existingPending.phase.isFinal
            val advancesRevision = incomingRev != null && (existingRev == null || incomingRev > existingRev)
            if (!advancesFinality && !advancesRevision) return
        }
        pendingReplies[messageId] = PendingReplyRefresh(
            conversationId = eventConversationId,
            contentRevision = event.contentRevision,
            phase = event.phase,
        )
        if (replyRefreshJob?.isActive == true) return
        val generation = botGeneration
        replyRefreshJob = viewModelScope.launch {
            while (generation == botGeneration && pendingReplies.isNotEmpty()) {
                val conversationId = pendingReplies.values.first().conversationId
                val batch = pendingReplies
                    .filterValues { it.conversationId == conversationId }
                    .toMap()
                val outcome = loadHistory(botId, conversationId, batch)
                if (generation != botGeneration) break
                when (outcome) {
                    HistoryLoadOutcome.APPLIED -> {
                        for ((id, requested) in batch) {
                            val latestPending = pendingReplies[id]
                            if (latestPending != null &&
                                latestPending.contentRevision == requested.contentRevision &&
                                latestPending.phase == requested.phase
                            ) {
                                pendingReplies.remove(id)
                            }
                        }
                    }
                    HistoryLoadOutcome.SUPERSEDED -> {
                        for ((id, requested) in batch) {
                            if (isAlreadyRefreshed(id, requested.contentRevision, requested.phase)) {
                                val latestPending = pendingReplies[id]
                                if (latestPending != null &&
                                    latestPending.contentRevision == requested.contentRevision &&
                                    latestPending.phase == requested.phase
                                ) {
                                    pendingReplies.remove(id)
                                }
                            }
                        }
                        break
                    }
                    HistoryLoadOutcome.FAILED -> {
                        syncPendingReplyPolling(botId, forceStart = true)
                        break
                    }
                }
            }
        }
    }

    private fun handleRealtimeEvent(botId: String, event: DeskRealtimeEvent) {
        val intent = when (event) {
            is DeskRealtimeEvent.Disconnected, is DeskRealtimeEvent.PersonalAccessRevoked -> {
                if (!hasSeenRealtimeDisconnect) freshEpoch += 1
                hasSeenRealtimeDisconnect = true
                return
            }
            is DeskRealtimeEvent.Reconnected -> {
                val isRealReconnect = !event.sameConnection && (event.reason != "ws_connected" || hasSeenRealtimeDisconnect)
                if (isRealReconnect) {
                    hasSeenRealtimeDisconnect = false
                    freshEpoch += 1
                }
                if (isRealReconnect || event.sameConnection) {
                    refreshHistory(botId)
                }
                return
            }
            is DeskRealtimeEvent.BotChatProgress -> {
                if (event.botId.isNotEmpty() && event.botId != botId) return
                val eventConvId = event.conversationId.trim()
                if (eventConvId.isEmpty()) return
                val activeConversation = mutableState.value.conversationId?.trim()?.takeIf { it.isNotEmpty() }
                if (activeConversation != null && eventConvId != activeConversation) return
                if (event.botId == botId &&
                    event.messageId.isNotBlank() &&
                    event.messageId !in mutableState.value.streamState.terminalMessageIds
                ) {
                    liveProgressMessageIds[botId to eventConvId] = event.messageId
                }
                BotLiveUiIntent.ProgressEventReceived(
                    AgUiEvent.BotChatProgress(
                        botId = event.botId,
                        conversationId = eventConvId,
                        messageId = event.messageId,
                        phase = event.phase,
                        label = event.label,
                        heartbeat = event.heartbeat,
                        hasOutput = event.hasOutput,
                        timestamp = event.timestampEpochMs,
                    ),
                )
            }
            is DeskRealtimeEvent.BotChatMessageTerminal -> {
                val eventConvId = event.conversationId.trim()
                if (event.botId != botId || event.messageId.isBlank() || eventConvId.isEmpty()) return
                val activeConversation = mutableState.value.conversationId?.trim()?.takeIf { it.isNotEmpty() }
                if (activeConversation != null && eventConvId != activeConversation) return
                val isTerminalSignal = event.phase.isFinal || event.isFinal == true
                if (isTerminalSignal) {
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.TerminalMessageRecorded(event.messageId, eventConvId),
                    ).state
                    recordConversationTerminal(botId, eventConvId, event.messageId)
                    projectConversationStop()
                }
                if (event.phase == BotMessagePhase.UNKNOWN || event.phase == BotMessagePhase.PENDING) return
                refreshReply(botId, event)
                return
            }
            is DeskRealtimeEvent.AgentTurnProgress -> {
                if (!mutableState.value.streamState.isRunning) return
                BotLiveUiIntent.ProgressEventReceived(
                    AgUiEvent.TurnProgress(
                        sessionId = event.sessionId,
                        turnId = event.turnId,
                        label = event.label,
                        phase = event.phase,
                        heartbeat = event.heartbeat,
                        hasOutput = event.hasOutput,
                        timestamp = event.timestampEpochMs,
                    ),
                )
            }
            is DeskRealtimeEvent.AgentTurnTerminal -> BotLiveUiIntent.TerminalTurnRecorded(event.turnId)
            is DeskRealtimeEvent.WorkflowChanged -> {
                if (event.botId == null || event.botId == botId) refreshDetail(botId)
                return
            }
            is DeskRealtimeEvent.BotRoutineChanged -> {
                if (event.botId == null || event.botId == botId) refreshDetail(botId)
                return
            }
            is DeskRealtimeEvent.AutomationChanged -> {
                if (event.botId == null || event.botId == botId) refreshDetail(botId)
                return
            }
            else -> return
        }
        mutableState.value = BotLiveReducer.reduce(mutableState.value, intent).state
        projectConversationStop()
    }

    fun reconnectIfDisconnected() {
        val current = mutableState.value
        val currentBot = current.bot ?: return
        val status = current.streamState.connectionStatus
        val disconnected = streamJob?.isActive != true ||
            realtimeJob == null ||
            status == AgUiConnectionStatus.FAILED ||
            (current.isLiveAttached && status == AgUiConnectionStatus.IDLE)
        if (disconnected) {
            attach(currentBot)
        } else {
            refreshHistory(currentBot.botId)
        }
    }

    fun toggleBotMcpInstall(installId: String, botId: String, enabled: Boolean) {
        if (installId in mutableState.value.mcpBusyInstallIds) return
        mutableState.value = BotLiveReducer.reduce(
            mutableState.value,
            BotLiveUiIntent.McpToggleStarted(installId),
        ).state
        viewModelScope.launch {
            botChat.toggleBotMcpInstall(installId, botId, enabled)
                .onSuccess { updated ->
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.McpToggled(updated),
                    ).state
                }
                .onFailure { error ->
                    val message = error.message ?: "MCP 연결 변경에 실패했습니다"
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.McpToggleFailed(message, installId),
                    ).state
                    effectChannel.trySend(message)
                }
        }
    }

    suspend fun loadChatModels(botId: String) = botChat.loadModels(botId)

    fun selectChatModel(selection: ChatModelOption?) {
        mutableComposerState.value = mutableComposerState.value.copy(selectedModel = selection)
    }

    fun toggleDeepDrill() {
        val current = mutableComposerState.value
        mutableComposerState.value = current.copy(deepDrill = !current.deepDrill)
    }

    fun editChatInput(text: String) {
        mutableComposerState.value = BotChatComposerReducer.edit(mutableComposerState.value, text)
        saveCurrentBotDraft()
    }

    fun addChatAttachment(attachment: ChatAttachmentDraft) {
        mutableComposerState.value = BotChatComposerReducer.addAttachment(mutableComposerState.value, attachment)
        saveCurrentBotDraft()
    }

    fun removeChatAttachment(attachmentId: String) {
        mutableComposerState.value = BotChatComposerReducer.removeAttachment(mutableComposerState.value, attachmentId)
        saveCurrentBotDraft()
    }

    fun reportChatAttachmentError(message: String) {
        mutableComposerState.value = mutableComposerState.value.copy(errorMessage = message)
    }

    private val mutableAnsweredCards = MutableStateFlow<ImmutableSet<String>>(persistentSetOf())
    val answeredCards: StateFlow<ImmutableSet<String>> = mutableAnsweredCards.asStateFlow()

    fun sendCardReply(botId: String, cardId: String, reply: String) {
        val key = "$botId:$cardId"
        val composer = mutableComposerState.value
        if (key in mutableAnsweredCards.value || reply.isBlank() || composer.isSending) return
        if (mutableState.value.bot?.botId != botId) return
        mutableAnsweredCards.value = (mutableAnsweredCards.value + key).toImmutableSet()
        deliverChatMessage(botId, composer.copy(input = reply, attachments = persistentListOf(), deepDrill = false)) {
            mutableAnsweredCards.value = (mutableAnsweredCards.value - key).toImmutableSet()
        }
    }

    fun sendChatMessage(botId: String) = deliverChatMessage(botId, mutableComposerState.value) {}

    private fun deliverChatMessage(botId: String, composer: BotChatComposerState, onRefused: () -> Unit) {
        val trimmed = composer.input.trim()
        if ((trimmed.isEmpty() && composer.attachments.isEmpty()) || composer.isSending) return
        if (mutableState.value.bot?.botId != botId) return
        val generation = botGeneration
        val connection = connectionGeneration
        val conversationId = mutableState.value.conversationId
        val sentAttachmentIds = composer.attachments.mapTo(mutableSetOf()) { it.id }
        sendingBotIds += botId
        mutableComposerState.value = BotChatComposerReducer.sending(mutableComposerState.value)
        viewModelScope.launch {
            botChat.sendMessage(
                botId = botId,
                prompt = trimmed,
                conversationId = conversationId,
                selection = composer.selectedModel,
                attachments = composer.attachments,
                deepDrill = composer.deepDrill,
            )
                .onSuccess { result ->
                    if (connection != connectionGeneration) return@onSuccess
                    sendingBotIds -= botId
                    if (generation != botGeneration) {
                        removeDeliveredDraft(botId, trimmed, sentAttachmentIds)
                        if (mutableState.value.bot?.botId == botId) {
                            mutableComposerState.value = BotChatComposerReducer.sent(
                                state = mutableComposerState.value,
                                sentInput = trimmed,
                                sentAttachmentIds = sentAttachmentIds,
                            )
                            refreshHistory(botId)
                            syncPendingReplyPolling(botId, forceStart = true)
                        }
                        return@onSuccess
                    }
                    val incomingConvId = result.conversationId?.trim()?.takeIf { it.isNotEmpty() }
                    val currentConvId = mutableState.value.conversationId?.trim()?.takeIf { it.isNotEmpty() }
                    if (incomingConvId != null && incomingConvId != currentConvId) {
                        loadHistoryGeneration++
                        refreshedReplies.clear()
                    }
                    val appended = listOfNotNull(result.userMessage, result.assistantMessage)
                        .filterNot { isAlreadyRefreshed(it.messageId, it.contentRevision, it.phase) }
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.ChatMessagesAppended(
                            conversationId = result.conversationId,
                            appended = appended,
                        ),
                    ).state
                    val resolvedConvId = incomingConvId ?: currentConvId
                    if (resolvedConvId != null) {
                        reconcileConversationStops(botId, resolvedConvId, appended)
                    }
                    projectConversationStop()
                    mutableComposerState.value = BotChatComposerReducer.sent(
                        state = mutableComposerState.value,
                        sentInput = trimmed,
                        sentAttachmentIds = sentAttachmentIds,
                    )
                    saveCurrentBotDraft()
                    val assistantMessage = result.assistantMessage
                    val expectsPendingReply = assistantMessage == null || !assistantMessage.phase.isFinal
                    syncPendingReplyPolling(botId, forceStart = expectsPendingReply)
                    if (result.hasPendingApproval || !result.linkedRunId.isNullOrBlank()) {
                        submittedChannel.trySend(result.linkedRunId ?: "chat-update")
                    }
                }
                .onFailure { error ->
                    onRefused()
                    if (connection != connectionGeneration) return@onFailure
                    sendingBotIds -= botId
                    if (mutableState.value.bot?.botId != botId) return@onFailure
                    val message = error.message ?: "메시지를 보내지 못했습니다"
                    mutableComposerState.value = BotChatComposerReducer.failed(mutableComposerState.value, message)
                    effectChannel.trySend(message)
                }
        }
    }

    fun refreshDetail(botId: String) {
        viewModelScope.launch { loadDetailInternal(botId) }
    }

    private suspend fun loadDetailInternal(botId: String) {
        if (mutableState.value.bot?.botId != botId) return
        val generation = botGeneration
        botOperations.loadBotDetail(botId)
            .onSuccess { detail ->
                if (generation != botGeneration) return@onSuccess
                mutableState.value = BotLiveReducer.reduce(
                    mutableState.value,
                    BotLiveUiIntent.DetailLoaded(
                        bot = detail.bot,
                        browserCapability = detail.browserCapability,
                        routines = detail.routines,
                        workflows = detail.workflows,
                        integrations = detail.integrations,
                        automations = detail.automations,
                    ),
                ).state
            }
            .onFailure { error ->
                if (generation != botGeneration) return@onFailure
                mutableState.value = BotLiveReducer.reduce(
                    mutableState.value,
                    BotLiveUiIntent.DetailFailed(error.message ?: "봇 상세 정보를 불러오지 못했습니다"),
                ).state
            }
    }

    fun loadBrowserScreenshot(botId: String, artifactId: String) {
        val key = "$botId:$artifactId"
        if (mutableBrowserScreenshots.value[key] != null) return
        setBrowserScreenshot(key, EvidenceViewModel.ImageState.Loading)
        viewModelScope.launch {
            val next = screenshotLoadSemaphore.withPermit {
                botBrowser.loadScreenshot(botId, artifactId)
            }.fold(
                onSuccess = { bytes ->
                    val bitmap = withContext(Dispatchers.Default) { decodeBoundedBitmap(bytes) }
                    if (bitmap == null) {
                        EvidenceViewModel.ImageState.Failed("브라우저 화면을 해석하지 못했습니다")
                    } else {
                        EvidenceViewModel.ImageState.Loaded(bitmap.asImageBitmap(), artifactId)
                    }
                },
                onFailure = { error ->
                    EvidenceViewModel.ImageState.Failed(error.message ?: "브라우저 화면을 불러오지 못했습니다")
                },
            )
            setBrowserScreenshot(key, next)
        }
    }

    fun resolveBrowserWall(botId: String, action: String, runId: String?, wallKey: String) {
        if (mutableState.value.isResolvingBrowserWall) return
        mutableState.value = BotLiveReducer.reduce(
            mutableState.value,
            BotLiveUiIntent.BrowserWallResolveStarted,
        ).state
        viewModelScope.launch {
            botBrowser.resolveWall(botId, action, runId)
                .onSuccess {
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.BrowserWallResolved(wallKey),
                    ).state
                    submittedChannel.trySend("wall-$action")
                    effectChannel.trySend(if (action == "finish") "브라우저 작업을 마무리했습니다" else "브라우저 작업을 그만뒀어요")
                }
                .onFailure { error ->
                    val msg = error.message ?: "보안 확인 처리를 완료하지 못했습니다"
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.BrowserWallResolveFailed(msg),
                    ).state
                    effectChannel.trySend(msg)
                }
        }
    }

    fun toggleBotPaused(botId: String, paused: Boolean) {
        if (mutableState.value.isTogglingBotState) return
        mutableState.value = BotLiveReducer.reduce(
            mutableState.value,
            BotLiveUiIntent.BotStateToggleStarted,
        ).state
        viewModelScope.launch {
            botOperations.toggleBotPaused(botId, paused)
                .onSuccess { updated ->
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.BotStateToggled(updated),
                    ).state
                    submittedChannel.trySend("bot-state-$botId")
                    effectChannel.trySend(if (paused) "이 봇을 멈췄습니다" else "이 봇을 다시 켰습니다")
                }
                .onFailure { error ->
                    val msg = error.message ?: "봇 상태를 변경하지 못했습니다"
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.BotStateToggleFailed(msg),
                    ).state
                    effectChannel.trySend(msg)
                }
        }
    }

    fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) {
        if (routineId in mutableState.value.busyRoutineIds) return
        val generation = botGeneration
        mutableState.value = BotLiveReducer.reduce(
            mutableState.value,
            BotLiveUiIntent.RoutineToggleStarted(routineId),
        ).state
        viewModelScope.launch {
            botOperations.toggleRoutinePaused(botId, routineId, paused)
                .onSuccess { updated ->
                    if (generation != botGeneration) return@onSuccess
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.RoutineToggled(updated),
                    ).state
                    effectChannel.trySend(if (paused) "스케줄을 일시 멈춤했습니다" else "스케줄을 다시 켰습니다")
                    loadDetailInternal(botId)
                }
                .onFailure { error ->
                    if (generation != botGeneration) return@onFailure
                    val msg = error.message ?: "스케줄 상태를 변경하지 못했습니다"
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.RoutineToggleFailed(routineId, msg),
                    ).state
                    effectChannel.trySend(msg)
                }
        }
    }

    fun createRoutine(botId: String, spec: com.agentflow.mobile.core.model.RoutineWriteSpec, onDone: () -> Unit = {}) {
        if (mutableState.value.isSavingRoutine) return
        val generation = botGeneration
        val pausedSpec = spec.copy(
            paused = true,
            timezoneRule = "local",
            includeTimezoneRule = true,
        )
        mutableState.value = BotLiveReducer.reduce(
            mutableState.value,
            BotLiveUiIntent.RoutineSaveStarted,
        ).state
        viewModelScope.launch {
            botOperations.createRoutine(botId, pausedSpec)
                .onSuccess {
                    if (generation != botGeneration) return@onSuccess
                    schedulePreviewCoordinator.clear()
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.RoutineSaveFinished,
                    ).state
                    effectChannel.trySend("새 일정을 일시정지 상태로 추가했습니다")
                    onDone()
                    loadDetailInternal(botId)
                }
                .onFailure { error ->
                    if (generation != botGeneration) return@onFailure
                    val msg = error.message ?: "스케줄을 만들지 못했습니다"
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.RoutineSaveFailed(msg),
                    ).state
                    effectChannel.trySend(msg)
                }
        }
    }

    fun updateRoutine(
        botId: String,
        routineId: String,
        spec: com.agentflow.mobile.core.model.RoutineWriteSpec,
        onDone: () -> Unit = {},
    ) {
        if (mutableState.value.isSavingRoutine) return
        val generation = botGeneration
        mutableState.value = BotLiveReducer.reduce(
            mutableState.value,
            BotLiveUiIntent.RoutineSaveStarted,
        ).state
        viewModelScope.launch {
            botOperations.updateRoutine(botId, routineId, spec)
                .onSuccess {
                    if (generation != botGeneration) return@onSuccess
                    schedulePreviewCoordinator.clear()
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.RoutineSaveFinished,
                    ).state
                    effectChannel.trySend("스케줄을 수정했습니다")
                    onDone()
                    loadDetailInternal(botId)
                }
                .onFailure { error ->
                    if (generation != botGeneration) return@onFailure
                    val msg = error.message ?: "스케줄을 수정하지 못했습니다"
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.RoutineSaveFailed(msg),
                    ).state
                    effectChannel.trySend(msg)
                    if (!spec.includeMetadata) {
                        mutableState.value = BotLiveReducer.reduce(
                            mutableState.value,
                            BotLiveUiIntent.RoutineToggleFailed(routineId, msg),
                        ).state
                    }
                }
        }
    }

    fun deleteRoutine(botId: String, routineId: String, onDone: () -> Unit = {}) {
        if (routineId in mutableState.value.busyRoutineIds) return
        val generation = botGeneration
        mutableState.value = BotLiveReducer.reduce(
            mutableState.value,
            BotLiveUiIntent.RoutineToggleStarted(routineId),
        ).state
        viewModelScope.launch {
            botOperations.deleteRoutine(botId, routineId)
                .onSuccess {
                    if (generation != botGeneration) return@onSuccess
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.RoutineActionFinished(routineId),
                    ).state
                    effectChannel.trySend("스케줄을 삭제했습니다")
                    onDone()
                    loadDetailInternal(botId)
                }
                .onFailure { error ->
                    if (generation != botGeneration) return@onFailure
                    val msg = error.message ?: "스케줄을 삭제하지 못했습니다"
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.RoutineToggleFailed(routineId, msg),
                    ).state
                    effectChannel.trySend(msg)
                }
        }
    }

    fun runRoutineNow(botId: String, routineId: String) {
        if (routineId in mutableState.value.busyRoutineIds) return
        val generation = botGeneration
        mutableState.value = BotLiveReducer.reduce(
            mutableState.value,
            BotLiveUiIntent.RoutineToggleStarted(routineId),
        ).state
        viewModelScope.launch {
            botOperations.runRoutineNow(botId, routineId)
                .onSuccess {
                    if (generation != botGeneration) return@onSuccess
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.RoutineActionFinished(routineId),
                    ).state
                    effectChannel.trySend("스케줄을 지금 실행했습니다")
                    loadDetailInternal(botId)
                }
                .onFailure { error ->
                    if (generation != botGeneration) return@onFailure
                    val msg = error.message ?: "스케줄을 지금 실행하지 못했습니다"
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.RoutineToggleFailed(routineId, msg),
                    ).state
                    effectChannel.trySend(msg)
                }
        }
    }

    fun resolveWorkflowHandoff(runId: String, handoffId: String, approved: Boolean) {
        if (runId in mutableState.value.busyWorkflowRunIds) return
        mutableState.value = BotLiveReducer.reduce(
            mutableState.value,
            BotLiveUiIntent.WorkflowActionStarted(runId),
        ).state
        viewModelScope.launch {
            botOperations.completeWorkflowHandoff(runId, handoffId, approved)
                .onSuccess { updated ->
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.WorkflowUpdated(updated),
                    ).state
                    submittedChannel.trySend("workflow-$runId")
                    effectChannel.trySend(if (approved) "워크플로우 단계를 승인했습니다" else "워크플로우 단계를 거절했습니다")
                }
                .onFailure { error ->
                    val msg = error.message ?: "워크플로우 확인을 처리하지 못했습니다"
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.WorkflowActionFailed(runId, msg),
                    ).state
                    effectChannel.trySend(msg)
                }
        }
    }

    suspend fun loadWorkflowRunSteps(runId: String): Result<com.agentflow.mobile.core.model.WorkflowRunStepsDetail> {
        val result = botOperations.loadWorkflowRunSteps(runId)
        result.onSuccess { detail ->
            val updated = detail.workflowRun ?: mutableState.value.workflows
                .firstOrNull { it.workflowRunId == runId }
                ?.copy(
                    snapshot = detail.snapshot,
                    steps = detail.steps,
                    pendingHandoff = detail.handoffs.firstOrNull { it.isPending },
                )
            if (updated != null) {
                mutableState.value = BotLiveReducer.reduce(
                    mutableState.value,
                    BotLiveUiIntent.WorkflowStepsLoaded(updated),
                ).state
            }
        }
        return result
    }

    fun deleteBot(botId: String) {
        if (mutableState.value.isDeletingBot) return
        val connGeneration = connectionGeneration
        mutableState.value = BotLiveReducer.reduce(
            mutableState.value,
            BotLiveUiIntent.BotDeleteStarted,
        ).state
        deleteBotJob?.cancel()
        deleteBotJob = viewModelScope.launch {
            botOperations.deleteBot(botId)
                .onSuccess {
                    if (connGeneration != connectionGeneration) return@onSuccess
                    botGeneration++
                    genUiHydrateGeneration++
                    genUiHydrateJob?.cancel()
                    genUiHydrateJob = null
                    if (hydratedGenUiBotId == botId) {
                        hydratedGenUiBotId = null
                        hydratedGenUiBlocks = emptyList()
                    }
                    if (genUiAccessDeniedBotId == botId) {
                        genUiAccessDeniedBotId = null
                    }
                    invalidatedGenUiActivitiesByBot.remove(botId)
                    botSubmitEpoch[botId] = (botSubmitEpoch[botId] ?: 0L) + 1L
                    formSubmitJobsByBot.remove(botId)?.toList()?.forEach { it.cancel() }
                    formsByBot.remove(botId)
                    if (activeFormBotId == botId) {
                        activeFormBotId = null
                        mutableForms.value = persistentMapOf()
                    }
                    replyRefreshJob?.cancel()
                    historyJob?.cancel()
                    historySyncJob?.cancel()
                    pendingReplyPollJob?.cancel()
                    streamJob?.cancel()
                    realtimeJob?.cancel()
                    genUiHoldJob?.cancel()
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.BotDeleted,
                    ).state
                    deletedChannel.trySend(botId)
                    effectChannel.trySend("봇을 삭제했습니다")
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (connGeneration != connectionGeneration) return@onFailure
                    val msg = error.message ?: "봇을 삭제하지 못했습니다"
                    mutableState.value = BotLiveReducer.reduce(
                        mutableState.value,
                        BotLiveUiIntent.BotDeleteFailed(msg),
                    ).state
                    effectChannel.trySend(msg)
                }
        }
    }

    private fun setBrowserScreenshot(key: String, value: EvidenceViewModel.ImageState) {
        mutableBrowserScreenshots.value = (mutableBrowserScreenshots.value + (key to value)).toImmutableMap()
    }

    private fun decodeBoundedBitmap(bytes: ByteArray): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (bounds.outWidth / sample > 1200 || bounds.outHeight / sample > 1200) sample *= 2
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
    }

    override fun onCleared() {
        formSubmitJobsByBot.values.flatten().forEach { it.cancel() }
        formSubmitJobsByBot.clear()
        deleteBotJob?.cancel()
        deleteBotJob = null
        replyRefreshJob?.cancel()
        historyJob?.cancel()
        historySyncJob?.cancel()
        genUiHydrateJob?.cancel()
        genUiHydrateJob = null
        pendingReplyPollJob?.cancel()
        streamJob?.cancel()
        realtimeJob?.cancel()
        super.onCleared()
    }

    private companion object {
        const val ACTIVE_REPLY_POLL_INTERVAL_MS = 2_500L
        const val MAX_ACTIVE_REPLY_POLL_INTERVAL_MS = 15_000L
        const val MAX_ACTIVE_REPLY_POLLS = 240
        const val FALLBACK_EXPECT_PENDING_POLLS = 6
        const val GEN_UI_RECOVERY_INITIAL_DELAY_MS = 250L
        const val GEN_UI_RECOVERY_MAX_DELAY_MS = 30_000L
    }
}

@HiltViewModel
class ConnectionViewModel @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val connectRemoteHost: ConnectRemoteHostUseCase,
    private val pendingPairingDraftStore: PendingPairingDraftStore,
) : ViewModel() {

    internal constructor(
        hostRepository: HostConnectionRepository,
        connectRemoteHost: ConnectRemoteHostUseCase,
    ) : this(hostRepository, connectRemoteHost, NoOpPendingPairingDraftStore)

    private val mutableState = MutableStateFlow(ConnectionUiState())
    val state: StateFlow<ConnectionUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<ConnectionUiEffect>(Channel.BUFFERED)
    val effects: Flow<ConnectionUiEffect> = effectChannel.receiveAsFlow()

    private var lastAutoProbedHostUrl: String? = null
    private var previewJob: Job? = null
    private var probeJob: Job? = null
    private var probeGeneration: Long = 0L

    init {
        pendingPairingDraftStore.readValid()?.let { savedPayload ->
            dispatch(ConnectionUiIntent.IncomingPairingDeepLink(savedPayload))
        }
        viewModelScope.launch {
            val snapshotFlow = hostRepository.profilesSnapshot
                ?: combine(
                    hostRepository.profiles,
                    hostRepository.activeProfile,
                    hostRepository.profilesLoaded,
                ) { profiles, active, loaded ->
                    com.agentflow.mobile.domain.repository.HostProfilesSnapshot(
                        profiles = profiles,
                        activeProfile = active,
                        isLoaded = loaded,
                    )
                }
            combine(snapshotFlow, hostRepository.vpnState) { snapshot, vpn ->
                snapshot to vpn
            }.collect { (snapshot, vpn) ->
                val active = snapshot.activeProfile
                dispatch(
                    ConnectionUiIntent.ProfilesUpdated(
                        profiles = snapshot.profiles,
                        active = active,
                        vpn = vpn,
                        loaded = snapshot.isLoaded,
                    ),
                )
                val activeUrl = active?.baseUrl
                if (active != null && activeUrl != lastAutoProbedHostUrl) {
                    lastAutoProbedHostUrl = activeUrl
                    probeProfile(active, markBusy = false)
                } else if (active == null) {
                    lastAutoProbedHostUrl = null
                    probeJob?.cancel()
                    probeJob = null
                    probeGeneration += 1L
                }
            }
        }
    }

    fun dispatch(intent: ConnectionUiIntent) {
        val previousUrl = mutableState.value.pendingPairingConfirmation?.payload?.primaryBaseUrl
        val reduction = ConnectionReducer.reduce(mutableState.value, intent)
        mutableState.value = reduction.state
        syncPendingPairingDraftStore()
        reduction.effects.forEach { effectChannel.trySend(it) }
        val url = reduction.state.pendingPairingConfirmation?.payload?.primaryBaseUrl
        if (url == null) {
            previewJob?.cancel()
            previewJob = null
            return
        }
        val shouldLoadPreview = intent !is ConnectionUiIntent.HostPreviewLoaded &&
            (url != previousUrl || intent is ConnectionUiIntent.IncomingPairingDeepLink)
        if (shouldLoadPreview) {
            previewJob?.cancel()
            previewJob = viewModelScope.launch {
                val preview = hostRepository.previewHost(url)
                if (mutableState.value.pendingPairingConfirmation?.payload?.primaryBaseUrl == url) {
                    dispatch(ConnectionUiIntent.HostPreviewLoaded(preview))
                }
            }
        }
    }

    fun confirmQrSummary() = dispatch(ConnectionUiIntent.ConfirmQrSummary)

    fun connectManual(deviceLabel: String = Build.MODEL ?: "Android") {
        val current = mutableState.value
        if (ConnectRemoteHostUseCase.isPairingCode(current.manualTokenInput)) {
            connectRemoteHost.manualPairingPayload(current.manualHostInput, current.manualTokenInput)
                .onSuccess { payload -> applyPairingReduction(ConnectionUiIntent.StartPairing(payload), deviceLabel) }
                .onFailure { error -> dispatch(ConnectionUiIntent.OperationFailed(error.message ?: "연결 정보를 확인해 주세요")) }
            return
        }
        dispatch(ConnectionUiIntent.BeginWork)
        viewModelScope.launch {
            connectRemoteHost.connectManual(
                displayName = current.manualNameInput,
                rawEndpoint = current.manualHostInput,
                bearerToken = current.manualTokenInput,
            ).onSuccess { profile ->
                dispatch(ConnectionUiIntent.OperationSucceeded("${profile.displayName} (${profile.transportKind.labelKo}) 연결 저장됨"))
                probeProfile(profile, markBusy = false)
            }.onFailure { error ->
                dispatch(ConnectionUiIntent.OperationFailed(error.message ?: "호스트 저장 실패"))
            }
        }
    }

    fun handleIncomingDeepLink(rawPayload: String) {
        dispatch(ConnectionUiIntent.IncomingPairingDeepLink(rawPayload))
    }

    fun stagePairingPayload(rawPayload: String) {
        dispatch(ConnectionUiIntent.IncomingPairingDeepLink(rawPayload))
    }

    fun dismissPendingPairing() {
        dispatch(ConnectionUiIntent.DismissPendingPairing)
    }

    fun codesMatch() = dispatch(ConnectionUiIntent.CodesMatch)

    fun codesDiffer() = dispatch(ConnectionUiIntent.CodesDiffer)

    fun finishPairing() = dispatch(ConnectionUiIntent.FinishPairing)

    fun restartPairing() = dispatch(ConnectionUiIntent.RestartPairing)

    fun confirmPendingPairing(deviceLabel: String = Build.MODEL ?: "Android") {
        applyPairingReduction(ConnectionUiIntent.ConfirmPendingPairing, deviceLabel)
    }

    fun retryPairing(deviceLabel: String = Build.MODEL ?: "Android") {
        applyPairingReduction(ConnectionUiIntent.RetryPairing(System.currentTimeMillis()), deviceLabel)
    }

    private fun applyPairingReduction(intent: ConnectionUiIntent, deviceLabel: String) {
        val reduction = ConnectionReducer.reduce(mutableState.value, intent)
        mutableState.value = reduction.state
        syncPendingPairingDraftStore()
        reduction.effects.forEach { effect ->
            when (effect) {
                is ConnectionUiEffect.ExecutePairing -> executePairing(effect.payload, deviceLabel)
                is ConnectionUiEffect.Notify -> effectChannel.trySend(effect)
            }
        }
    }

    private fun syncPendingPairingDraftStore() {
        val pending = mutableState.value.pendingPairingConfirmation
        val rawPayload = pending?.rawPayload?.takeIf { it.isNotBlank() }
        if (rawPayload != null) {
            pendingPairingDraftStore.save(
                rawPayload = rawPayload,
                payloadExpiresAtEpochMs = pending.payload.expiresAtEpochMs,
            )
        } else {
            pendingPairingDraftStore.clear()
        }
    }

    private fun executePairing(payload: PairingPayload, deviceLabel: String) {
        viewModelScope.launch {
            connectRemoteHost.connectParsedPairingPayload(payload, deviceLabel)
                .onSuccess { profile ->
                    dispatch(ConnectionUiIntent.PairingSucceeded)
                    probeProfile(profile, markBusy = false)
                }
                .onFailure { error ->
                    dispatch(ConnectionUiIntent.PairingFailed(PairingFailure.from(error, payload)))
                }
        }
    }

    fun switchHost(profileId: String) {
        if (mutableState.value.isBusy) return
        dispatch(ConnectionUiIntent.BeginWork)
        viewModelScope.launch {
            val switched = hostRepository.switchActiveHost(profileId)
            if (switched != null) {
                dispatch(ConnectionUiIntent.OperationSucceeded("${switched.displayName} 전환 완료"))
                probeProfile(switched, markBusy = false)
            } else {
                dispatch(ConnectionUiIntent.OperationFailed("선택한 호스트를 찾을 수 없습니다"))
            }
        }
    }

    fun removeHost(profileId: String) {
        if (mutableState.value.isBusy) return
        dispatch(ConnectionUiIntent.BeginWork)
        viewModelScope.launch {
            hostRepository.removeProfile(profileId)
            dispatch(ConnectionUiIntent.OperationSucceeded("호스트 프로필 삭제됨"))
        }
    }

    fun probeActiveHost() {
        val active = hostRepository.activeProfile.value ?: mutableState.value.activeProfile ?: return
        probeProfile(active, markBusy = false)
    }

    fun clearFailedProbeForOnlineHost(hostUrl: String) {
        val current = mutableState.value
        val activeUrl = hostRepository.activeProfile.value?.baseUrl ?: current.activeProfile?.baseUrl
        if (activeUrl == null || activeUrl == hostUrl) {
            probeJob?.cancel()
            probeJob = null
            probeGeneration += 1L
        }
        if (current.lastProbeHostUrl == hostUrl && current.lastProbe?.reachable == false) {
            dispatch(ConnectionUiIntent.ClearFailedProbe(hostUrl))
        }
    }

    private fun probeProfile(profile: HostProfile, markBusy: Boolean) {
        if (markBusy) dispatch(ConnectionUiIntent.BeginWork)
        lastAutoProbedHostUrl = profile.baseUrl
        probeJob?.cancel()
        val generation = ++probeGeneration
        probeJob = viewModelScope.launch {
            val token = hostRepository.activeBearerToken()
            val result = hostRepository.probeHost(profile.baseUrl, token)
            if (generation != probeGeneration) return@launch
            val currentActiveUrl = hostRepository.activeProfile.value?.baseUrl
                ?: mutableState.value.activeProfile?.baseUrl
            if (currentActiveUrl != null && currentActiveUrl != profile.baseUrl) return@launch
            dispatch(ConnectionUiIntent.ProbeCompleted(result, hostUrl = profile.baseUrl))
        }
    }
}

@HiltViewModel
class GlobalHaltViewModel @Inject constructor(
    private val toggleGlobalHalt: ToggleGlobalHaltUseCase,
) : ViewModel() {

    private val mutableState = MutableStateFlow(GlobalHaltUiState())
    val state: StateFlow<GlobalHaltUiState> = mutableState.asStateFlow()

    fun syncFromSnapshot(estop: EstopState) {
        mutableState.value = GlobalHaltReducer.reduce(
            mutableState.value,
            GlobalHaltUiIntent.SyncState(estop),
        ).state
    }

    private fun applyHaltAnswer(answer: EstopState) {
        syncFromSnapshot(answer.copy(containmentGrade = answer.containmentGrade ?: mutableState.value.estop.containmentGrade))
    }

    fun dispatchReset() {
        mutableState.value = GlobalHaltReducer.reduce(mutableState.value, GlobalHaltUiIntent.ResetReleaseFlow).state
    }

    fun confirmReleaseStepOne() {
        mutableState.value = GlobalHaltReducer.reduce(
            mutableState.value,
            GlobalHaltUiIntent.ConfirmReleaseStepOne,
        ).state
    }

    fun engageGlobalHalt() {
        mutableState.value = GlobalHaltReducer.reduce(mutableState.value, GlobalHaltUiIntent.SubmitStarted).state
        viewModelScope.launch {
            toggleGlobalHalt.engage("mobile_global_estop")
                .onSuccess(::applyHaltAnswer)
                .onFailure { error ->
                    mutableState.value = GlobalHaltReducer.reduce(
                        mutableState.value,
                        GlobalHaltUiIntent.SubmitFailed(error.message ?: "전체 정지 요청 실패"),
                    ).state
                }
        }
    }

    /** Release: the host's challenge, one biometric prompt that signs it, then the release request. */
    fun release() {
        val current = mutableState.value
        if (current.isSubmitting) return
        mutableState.value = GlobalHaltReducer.reduce(current, GlobalHaltUiIntent.SubmitStarted).state
        viewModelScope.launch {
            toggleGlobalHalt.release(current.releaseStepOneConfirmed, "전체 정지 해제 (2단계)", "mobile_estop_release")
                .onSuccess(::applyHaltAnswer)
                .onFailure { error ->
                    mutableState.value = GlobalHaltReducer.reduce(
                        mutableState.value,
                        GlobalHaltUiIntent.SubmitFailed(error.message ?: "전체 정지 해제 거부"),
                    ).state
                }
        }
    }
}

@HiltViewModel
class NotificationsViewModel @Inject constructor(
    private val readStore: NotificationReadStore,
    private val snapshotRepository: com.agentflow.mobile.domain.repository.DeskSnapshotRepository,
) : ViewModel() {
    private val mutableState = MutableStateFlow(NotificationsUiState())
    val state: StateFlow<NotificationsUiState> = mutableState.asStateFlow()
    val lastReadEpochMs: StateFlow<Long> = readStore.lastReadEpochMs

    fun selectFilter(filter: NotificationFilter) {
        mutableState.value = mutableState.value.copy(filter = filter)
    }

    fun markAllRead() = readStore.markAllRead(System.currentTimeMillis())

    fun onSnapshotRefreshed() {
        val current = mutableState.value
        if (current.dismissedIds.isNotEmpty()) {
            mutableState.value = current.copy(dismissedIds = emptySet())
        }
    }

    fun dismissNotification(id: String, onSuccess: () -> Unit = {}) {
        val repo = snapshotRepository
        val current = mutableState.value
        if (id in current.dismissingIds || id in current.dismissedIds) return
        mutableState.value = current.copy(
            dismissingIds = current.dismissingIds + id,
            dismissNotice = null,
        )
        viewModelScope.launch {
            repo.dismissInboxItems(listOf(id))
                .onSuccess { result ->
                    val latest = mutableState.value
                    when {
                        result.updated > 0 && id !in result.skippedAfIds -> {
                            mutableState.value = latest.copy(
                                dismissingIds = latest.dismissingIds - id,
                                dismissedIds = latest.dismissedIds + id,
                                dismissNotice = "알림을 정리했어요.",
                            )
                            onSuccess()
                        }
                        id in result.skippedAfIds -> {
                            mutableState.value = latest.copy(
                                dismissingIds = latest.dismissingIds - id,
                                dismissNotice = "치울 수 없는 항목이에요.",
                            )
                        }
                        else -> {
                            mutableState.value = latest.copy(
                                dismissingIds = latest.dismissingIds - id,
                                dismissNotice = "이미 처리됐거나 치울 수 없는 항목이에요.",
                            )
                        }
                    }
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    val latest = mutableState.value
                    mutableState.value = latest.copy(
                        dismissingIds = latest.dismissingIds - id,
                        dismissNotice = error.message ?: "알림을 정리하지 못했어요.",
                    )
                }
        }
    }

    fun resolveItem(id: String, status: String, onSuccess: () -> Unit = {}) {
        val cleanId = id.trim()
        if (cleanId.isEmpty() || cleanId in mutableState.value.busyIds) return
        mutableState.update { it.copy(busyIds = it.busyIds + cleanId, actionError = null) }
        viewModelScope.launch {
            try {
                snapshotRepository.resolveInboxItem(cleanId, status)
                    .onSuccess { onSuccess() }
                    .onFailure { err ->
                        if (err is CancellationException) throw err
                        mutableState.update {
                            it.copy(actionError = err.message ?: "알림을 처리하지 못했어요.")
                        }
                    }
            } finally {
                mutableState.update { it.copy(busyIds = it.busyIds - cleanId) }
            }
        }
    }
}

@HiltViewModel
class EvidenceViewModel @Inject constructor(
    private val evidenceRepository: EvidenceRepository,
    private val afActionRepository: AfActionRepository,
    private val imageRepository: EvidenceImageRepository,
) : ViewModel() {

    @Stable
    sealed interface ImageState {
        @Immutable
        data object Loading : ImageState
        @Immutable
        data class Loaded(val bitmap: ImageBitmap, val sha256: String) : ImageState
        @Immutable
        data class Failed(val message: String) : ImageState
    }

    data class State(
        val runId: String? = null,
        val detail: Loadable<EvidenceDetail> = Loadable.Idle,
        val mode: DiffMode = DiffMode.UNIFIED,
        val attempts: Map<String, WorkActionAttempt> = emptyMap(),
        /** Diff and evidence open only after a biometric check on this device. */
        val unlockedRunId: String? = null,
        val images: Map<String, ImageState> = emptyMap(),
    )

    private val mutableState = MutableStateFlow(State())
    val state: StateFlow<State> = mutableState.asStateFlow()

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()
    private val imageLoadSemaphore = Semaphore(BoundedPaging.MAX_CONCURRENT_MEDIA_LOADS)

    private val rereadChannel = Channel<Unit>(Channel.CONFLATED)
    val rereads: Flow<Unit> = rereadChannel.receiveAsFlow()
    private val snapshotsSeen = MutableStateFlow(0L)
    private val actionJobs = mutableMapOf<String, Job>()
    private var readGeneration = 0L

    fun unlock(runId: String) {
        val current = mutableState.value
        if (current.runId == runId) {
            mutableState.value = current.copy(unlockedRunId = runId)
        } else {
            readGeneration++
            mutableState.value = current.copy(unlockedRunId = runId, detail = Loadable.Idle)
        }
    }

    fun load(target: EvidenceTarget) {
        val current = mutableState.value
        mutableState.value = current.copy(
            runId = target.runId,
            detail = Loadable.Loading,
            attempts = WorkActionReducer.leave(current.attempts, current.runId),
        )
        read(target, keepShownOnFailure = false)
    }

    private fun read(target: EvidenceTarget, keepShownOnFailure: Boolean) {
        val generation = ++readGeneration
        viewModelScope.launch {
            val result = evidenceRepository.loadEvidence(target)
            if (generation != readGeneration) return@launch
            result
                .onSuccess { mutableState.value = mutableState.value.copy(detail = Loadable.Loaded(it)) }
                .onFailure {
                    if (keepShownOnFailure) return@onFailure
                    mutableState.value = mutableState.value.copy(detail = Loadable.Failed(it.message ?: "증거를 불러오지 못했습니다"))
                }
        }
    }

    /** Loads one visual-evidence image through the authenticated API; skipped when it is already loading or loaded. */
    fun loadImage(visual: VisualEvidence) {
        val key = visual.artifactId
        if (mutableState.value.images[key] != null) return
        setImage(key, ImageState.Loading)
        viewModelScope.launch {
            val result = imageLoadSemaphore.withPermit { imageRepository.load(visual) }
            val next = result.fold(
                onSuccess = { image ->
                    if (!image.matchesRecorded) {
                        ImageState.Failed("받은 파일의 sha256이 기록된 값과 달라 표시하지 않습니다")
                    } else {
                        val bitmap = withContext(Dispatchers.Default) { decodeBounded(image.bytes) }
                        if (bitmap == null) ImageState.Failed("이미지를 해석하지 못했습니다") else ImageState.Loaded(bitmap.asImageBitmap(), image.sha256)
                    }
                },
                onFailure = { ImageState.Failed(it.message ?: "이미지를 불러오지 못했습니다") },
            )
            setImage(key, next)
        }
    }

    private fun setImage(key: String, value: ImageState) {
        mutableState.value = mutableState.value.copy(images = mutableState.value.images + (key to value))
    }

    private fun decodeBounded(bytes: ByteArray): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (bounds.outWidth / sample > MAX_IMAGE_EDGE || bounds.outHeight / sample > MAX_IMAGE_EDGE) sample *= 2
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
    }

    private companion object {
        const val MAX_IMAGE_EDGE = 1600
        const val CONFIRM_READS = 7
        const val CONFIRM_INTERVAL_MS = 2_000L
        const val CONFIRM_READ_TIMEOUT_MS = 4_000L
    }

    fun setMode(mode: DiffMode) {
        mutableState.value = mutableState.value.copy(mode = mode)
    }

    fun onSnapshot(evidence: List<EvidenceTarget>) {
        val current = mutableState.value
        mutableState.value = current.copy(attempts = WorkActionReducer.onSnapshot(current.attempts, evidence))
        snapshotsSeen.value++
        val shown = (current.detail as? Loadable.Loaded)?.value?.target ?: return
        val latest = evidence.firstOrNull { it.runId == shown.runId } ?: return
        if (latest.headSha == shown.headSha && latest.cardState != shown.cardState) read(latest, keepShownOnFailure = true)
    }

    fun reread(runId: String) {
        mutableState.value = mutableState.value.let { it.copy(attempts = WorkActionReducer.asked(it.attempts, runId)) }
        rereadChannel.trySend(Unit)
    }

    fun act(target: EvidenceTarget, action: AfActionRef, answer: AfActionAnswer) {
        val runId = target.runId
        val submitted = WorkActionReducer.submit(mutableState.value.attempts, target, action) ?: return
        mutableState.value = mutableState.value.copy(attempts = submitted)
        actionJobs.remove(runId)?.cancel()
        actionJobs[runId] = viewModelScope.launch {
            afActionRepository.act(target, action, answer)
                .onSuccess { outcome ->
                    mutableState.value = mutableState.value.let {
                        it.copy(attempts = WorkActionReducer.answered(it.attempts, runId, outcome))
                    }
                    effectChannel.trySend(if (outcome.accepted) "접수했습니다" else outcome.detail)
                }
                .onFailure { error ->
                    mutableState.value = mutableState.value.let {
                        it.copy(attempts = WorkActionReducer.failed(it.attempts, runId, error.message ?: "전송 오류"))
                    }
                }
            confirm(runId)
        }
    }

    private suspend fun confirm(runId: String) {
        repeat(CONFIRM_READS) { count ->
            if (count > 0) delay(CONFIRM_INTERVAL_MS)
            val seen = snapshotsSeen.value
            rereadChannel.trySend(Unit)
            if (!isConfirming(runId)) return
            withTimeoutOrNull(CONFIRM_READ_TIMEOUT_MS) { snapshotsSeen.first { it != seen } }
            if (!isConfirming(runId)) return
        }
        mutableState.value = mutableState.value.let { it.copy(attempts = WorkActionReducer.gaveUp(it.attempts, runId)) }
    }

    private fun isConfirming(runId: String) = mutableState.value.attempts[runId]?.wait == WorkActionWait.CONFIRMING
}

@HiltViewModel
class DevicesViewModel @Inject constructor(
    private val deviceRepository: DeviceRepository,
    private val biometricKeys: BiometricKeyRepository,
) : ViewModel() {
    private val mutableState = MutableStateFlow<Loadable<DeviceOverview>>(Loadable.Idle)
    val state: StateFlow<Loadable<DeviceOverview>> = mutableState.asStateFlow()

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()

    fun load() {
        mutableState.value = Loadable.Loading
        viewModelScope.launch {
            deviceRepository.load()
                .onSuccess { mutableState.value = Loadable.Loaded(it) }
                .onFailure { mutableState.value = Loadable.Failed(it.message ?: "기기 목록을 불러오지 못했습니다") }
        }
    }

    /** Creates the hardware key, proves it with one prompt and registers it; the list is re-read so 등록됨 comes from the host. */
    fun registerBiometricKey() {
        viewModelScope.launch {
            biometricKeys.register()
                .onSuccess { effectChannel.trySend("지문 인증 키를 등록했습니다"); load() }
                .onFailure { effectChannel.trySend(it.message ?: "지문 인증 키를 등록하지 못했습니다"); load() }
        }
    }

    /** Revokes only this phone's own session; other devices are revoked on the desktop. */
    fun revokeCurrent() {
        viewModelScope.launch {
            deviceRepository.revokeCurrent()
                .onSuccess {
                    mutableState.value = Loadable.Idle
                    effectChannel.trySend("이 기기의 연결을 해제했습니다")
                }
                .onFailure { effectChannel.trySend(it.message ?: "연결을 해제하지 못했습니다") }
        }
    }
}

@HiltViewModel
class BriefingViewModel internal constructor(
    private val quickInstruction: QuickInstructionRepository,
    private val realtimeRepository: DeskRealtimeRepository = NoOpBriefingRealtimeRepository,
    private val activePollIntervalMs: Long = ACTIVE_POLL_INTERVAL_MS,
    private val idlePollIntervalMs: Long = IDLE_POLL_INTERVAL_MS,
    private val maxActivePolls: Int = MAX_ACTIVE_POLLS,
    private val compactRepository: SessionParityRepository? = null,
) : ViewModel() {

    @Inject
    constructor(
        quickInstruction: QuickInstructionRepository,
        realtimeRepository: DeskRealtimeRepository,
        compactRepository: SessionParityRepository,
    ) : this(
        quickInstruction = quickInstruction,
        realtimeRepository = realtimeRepository,
        activePollIntervalMs = ACTIVE_POLL_INTERVAL_MS,
        idlePollIntervalMs = IDLE_POLL_INTERVAL_MS,
        maxActivePolls = MAX_ACTIVE_POLLS,
        compactRepository = compactRepository,
    )

    private var compactInFlight = false
    private var compactEpoch = 0L
    private val mutableState = MutableStateFlow(BriefingUiState())
    val state: StateFlow<BriefingUiState> = mutableState.asStateFlow()

    private var isVisible = true
    private var isConnected = false
    private var loadJob: Job? = null
    private var pollJob: Job? = null
    private var pollJobIsActiveMode: Boolean = false
    private var nextSendId: Long = 0L
    private var activeSendId: Long? = null
    private var preSendMessageCount: Int = 0
    private var lastSessionIsActiveTurn: Boolean = false
    private var loadGeneration: Long = 0L
    private data class MaterialCacheKey(
        val hostId: String,
        val baseUrl: String,
        val pairedAt: Long,
        val scope: String,
        val projectId: String,
    )
    private val materialCache = mutableMapOf<MaterialCacheKey, RecentProjectMaterial>()
    private var materialCacheEpoch: Long = 0L

    init {
        viewModelScope.launch {
            realtimeRepository.observeEvents().collect { event ->
                val sessionId = mutableState.value.sessionId ?: return@collect
                if (!isVisible || !isConnected) return@collect
                when (event) {
                    is DeskRealtimeEvent.AgentTurnProgress -> {
                        if (event.sessionId == sessionId) {
                            lastSessionIsActiveTurn = true
                            if (!mutableState.value.isAwaitingReply) {
                                mutableState.value = mutableState.value.copy(isAwaitingReply = true)
                            }
                            ensurePolling(sessionId, forceActive = true)
                        }
                    }
                    is DeskRealtimeEvent.AgentTurnTerminal -> {
                        if (event.sessionId == sessionId) {
                            loadSessionInternal(sessionId, forcePoll = false)
                        }
                    }
                    is DeskRealtimeEvent.SessionUpdated -> {
                        if (event.sessionId == sessionId) {
                            loadSessionInternal(sessionId, forcePoll = event.isActiveTurn)
                        }
                    }
                    is DeskRealtimeEvent.Reconnected -> {
                        loadSessionInternal(
                            sessionId,
                            forcePoll = mutableState.value.isAwaitingReply || lastSessionIsActiveTurn,
                        )
                    }
                    else -> Unit
                }
            }
        }
    }

    fun setVisible(visible: Boolean) {
        if (!visible) {
            isVisible = false
            loadJob?.cancel()
            loadJob = null
            pollJob?.cancel()
            pollJob = null
            return
        }
        val wasVisible = isVisible
        isVisible = true
        if (!isConnected) return
        val sessionId = mutableState.value.sessionId
        if (sessionId != null) {
            if (!wasVisible || mutableState.value.messages.isEmpty()) {
                loadSessionInternal(sessionId, forcePoll = mutableState.value.isAwaitingReply || lastSessionIsActiveTurn)
            } else {
                ensurePolling(sessionId, forceActive = mutableState.value.isAwaitingReply || lastSessionIsActiveTurn)
            }
        } else {
            resolveAndLoadSession()
        }
    }

    fun resetConnection() {
        isConnected = false
        loadJob?.cancel()
        loadJob = null
        pollJob?.cancel()
        pollJob = null
        pollJobIsActiveMode = false
        activeSendId = null
        preSendMessageCount = 0
        lastSessionIsActiveTurn = false
        loadGeneration += 1L
        materialCacheEpoch += 1L
        materialCache.clear()
        compactEpoch += 1L
        mutableState.value = BriefingUiState()
    }

    fun syncSession(connected: Boolean, snapshotSessionId: String?) {
        isConnected = connected
        if (!connected) {
            loadJob?.cancel()
            loadJob = null
            pollJob?.cancel()
            pollJob = null
            activeSendId = null
            preSendMessageCount = 0
            lastSessionIsActiveTurn = false
            materialCacheEpoch += 1L
            materialCache.clear()
            mutableState.value = BriefingUiState()
            return
        }
        val current = mutableState.value
        if (snapshotSessionId != null) {
            val sessionChanged = current.sessionId != snapshotSessionId
            if (sessionChanged) {
                lastSessionIsActiveTurn = false
                mutableState.value = current.copy(
                    sessionId = snapshotSessionId,
                    currentModel = null,
                    currentProvider = null,
                    currentAccountId = null,
                    currentHostLoginInUse = false,
                    selectedModel = if (current.sessionId != null) null else current.selectedModel,
                )
            }
            if (isVisible && (sessionChanged || current.messages.isEmpty())) {
                loadSessionInternal(snapshotSessionId, forcePoll = current.isAwaitingReply || lastSessionIsActiveTurn)
            }
        } else if (current.sessionId == null) {
            if (isVisible) {
                resolveAndLoadSession()
            }
        } else if (isVisible && current.messages.isEmpty()) {
            loadSessionInternal(current.sessionId!!, forcePoll = current.isAwaitingReply || lastSessionIsActiveTurn)
        }
    }

    fun refresh() {
        if (!isConnected && mutableState.value.sessionId == null) return
        val sessionId = mutableState.value.sessionId
        if (sessionId != null) {
            loadSessionInternal(sessionId, forcePoll = mutableState.value.isAwaitingReply || lastSessionIsActiveTurn)
        } else {
            resolveAndLoadSession()
        }
    }

    fun cachedProjectMaterial(host: HostProfile, projectId: String): RecentProjectMaterial? {
        if (!isConnected) return null
        return materialCache[
            MaterialCacheKey(host.id, host.baseUrl, host.pairedAtEpochMs, host.scope, projectId),
        ]
    }

    suspend fun recentProjectMaterialResult(host: HostProfile, projectId: String): Result<RecentProjectMaterial?> {
        val epoch = materialCacheEpoch
        val key = MaterialCacheKey(host.id, host.baseUrl, host.pairedAtEpochMs, host.scope, projectId)
        val result = quickInstruction.recentProjectMaterial(host, projectId)
        if (result.isSuccess && isConnected && epoch == materialCacheEpoch) {
            val value = result.getOrNull()
            if (value != null) {
                materialCache[key] = value
            } else {
                materialCache.remove(key)
            }
        }
        return result
    }

    suspend fun recentProjectMaterial(host: HostProfile, projectId: String): RecentProjectMaterial? =
        recentProjectMaterialResult(host, projectId).getOrNull()

    suspend fun recentSessionLogin(host: HostProfile, session: ProjectSessionSummary): RecentSessionLogin? =
        quickInstruction.recentSessionLogin(host, session).getOrNull()

    suspend fun loadModels(sessionId: String): Result<List<ChatModelOption>> =
        quickInstruction.loadModels(sessionId)

    fun selectModel(selection: ChatModelOption?) {
        mutableState.value = BriefingReducer.selectModel(mutableState.value, selection)
    }

    fun selectProjectTarget(projectId: String?) {
        mutableState.value = BriefingReducer.selectProjectTarget(mutableState.value, projectId)
    }

    fun syncAvailableProjects(projects: List<RegisteredProject>) {
        val selected = mutableState.value.selectedProjectId ?: return
        val current = mutableState.value
        if (projects.none { it.projectId == selected } && !current.isSending) {
            mutableState.value = if (current.input.isBlank() && current.attachments.isEmpty()) {
                BriefingReducer.selectProjectTarget(current, null)
            } else {
                current.copy(
                    resultIsError = true,
                    resultMessage = "선택한 프로젝트가 목록에 없습니다. 받는 곳을 다시 선택하세요.",
                )
            }
        }
    }

    fun dismissProjectRequestCard() {
        mutableState.value = mutableState.value.copy(projectRequestState = HomeProjectRequestUiState.Idle)
    }

    fun edit(text: String) {
        mutableState.value = BriefingReducer.edit(mutableState.value, text)
    }

    fun addAttachment(attachment: ChatAttachmentDraft) {
        mutableState.value = BriefingReducer.addAttachment(mutableState.value, attachment)
    }

    fun removeAttachment(attachmentId: String) {
        mutableState.value = BriefingReducer.removeAttachment(mutableState.value, attachmentId)
    }

    fun reportAttachmentError(message: String) {
        mutableState.value = mutableState.value.copy(
            resultMessage = message,
            resultIsError = true,
        )
    }

    fun applyStarter(prompt: String, mode: StarterDraftApplyMode) {
        if (mutableState.value.isSending) return
        mutableState.value = BriefingReducer.applyStarter(mutableState.value, prompt, mode)
    }

    fun undoStarter() {
        if (mutableState.value.isSending) return
        mutableState.value = BriefingReducer.undoStarter(mutableState.value)
    }

    fun dismissUndo() {
        mutableState.value = BriefingReducer.dismissUndo(mutableState.value)
    }

    fun submitChoice(sessionId: String?, choiceText: String) {
        val current = mutableState.value
        val targetSessionId = current.sessionId ?: sessionId ?: return
        val trimmedChoice = choiceText.trim()
        val lastMessageId = current.messages.lastOrNull()?.id ?: return
        if (trimmedChoice.isEmpty() || !current.canSubmitChoice) return
        val sendId = ++nextSendId
        activeSendId = sendId
        isConnected = true
        preSendMessageCount = current.messages.size
        mutableState.value = current.copy(
            isSending = true,
            pendingPrompt = trimmedChoice,
            resultMessage = null,
            resultIsError = false,
        )
        viewModelScope.launch {
            quickInstruction.send(targetSessionId, trimmedChoice, current.selectedModel)
                .onSuccess { receipt ->
                    val latest = mutableState.value
                    if (activeSendId != sendId) return@onSuccess
                    activeSendId = null
                    val resolvedSessionId = receipt.sessionId?.takeIf { it.isNotBlank() } ?: targetSessionId
                    mutableState.value = latest.copy(
                        sessionId = resolvedSessionId,
                        isSending = false,
                        isAwaitingReply = true,
                        pendingPrompt = trimmedChoice,
                        submittedChoiceMessageId = lastMessageId,
                        resultMessage = null,
                        resultIsError = false,
                        connectionLost = false,
                    )
                    lastSessionIsActiveTurn = true
                    if (isVisible) {
                        loadSessionInternal(resolvedSessionId, forcePoll = true)
                    }
                }
                .onFailure { error ->
                    val latest = mutableState.value
                    if (activeSendId != sendId) return@onFailure
                    activeSendId = null
                    val message = error.message ?: "선택을 전달하지 못했습니다"
                    val isOfflineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                    mutableState.value = BriefingReducer.failed(latest, message, connectionLost = isOfflineError)
                }
        }
    }

    private fun requestCompact(
        current: BriefingUiState,
        sentText: String,
        focus: String,
        sessionId: String?,
        projectTargeted: Boolean,
        host: HostProfile?,
        providers: ProviderDirectory,
        lockNotice: String?,
    ) {
        val refusal = lockNotice ?: CompactCommand.refusal(
            focus = focus,
            writable = host != null && MobileScope.isMobileOwner(host.scope),
            hasAttachments = current.attachments.isNotEmpty(),
            hasLinkedTarget = projectTargeted,
            provider = current.currentProvider,
            providers = providers,
        )
        val repository = compactRepository
        if (refusal != null || host == null || sessionId == null || repository == null) {
            mutableState.value = current.copy(
                resultMessage = refusal ?: CompactCommand.FAILED_NOTICE,
                resultIsError = true,
            )
            return
        }
        if (compactInFlight) return
        compactInFlight = true
        val epoch = compactEpoch
        val targetKey = current.activeDraftTargetKey
        mutableState.value = current.copy(resultMessage = CompactCommand.PENDING_NOTICE, resultIsError = false)
        viewModelScope.launch {
            val result = try {
                repository.compactSession(host, sessionId, focus.takeIf { it.isNotEmpty() })
            } finally {
                compactInFlight = false
            }
            result.exceptionOrNull()?.let { if (it is CancellationException) throw it }
            val latest = mutableState.value
            if (epoch != compactEpoch || latest.sessionId != current.sessionId) return@launch
            val sameTarget = latest.activeDraftTargetKey == targetKey
            val clearInput = result.isSuccess && sameTarget && latest.input.trim() == sentText
            val saved = latest.draftsByTarget[targetKey]
            val clearDraft = clearInput || (result.isSuccess && !sameTarget && saved?.text?.trim() == sentText)
            val remaining = saved?.copy(text = "")?.takeIf { it.hasContent }
            mutableState.value = latest.copy(
                input = if (clearInput) "" else latest.input,
                draftsByTarget = when {
                    !clearDraft -> latest.draftsByTarget
                    remaining == null -> (latest.draftsByTarget - targetKey).toPersistentMap()
                    else -> (latest.draftsByTarget + (targetKey to remaining)).toPersistentMap()
                },
                undoByTarget = if (clearDraft) (latest.undoByTarget - targetKey).toPersistentMap() else latest.undoByTarget,
                undoExpectedTextByTarget = if (clearDraft) {
                    (latest.undoExpectedTextByTarget - targetKey).toPersistentMap()
                } else {
                    latest.undoExpectedTextByTarget
                },
                resultMessage = if (result.isSuccess) {
                    CompactCommand.REQUESTED_NOTICE
                } else {
                    result.exceptionOrNull()?.message ?: CompactCommand.FAILED_NOTICE
                },
                resultIsError = result.isFailure,
            )
        }
    }

    fun send(
        sessionId: String?,
        projects: List<RegisteredProject> = emptyList(),
        host: HostProfile? = null,
        providers: ProviderDirectory = ProviderDirectory(),
        compactLockNotice: String? = null,
    ) {
        val current = mutableState.value
        val targetSessionId = current.sessionId ?: sessionId
        if (!BriefingReducer.canSend(current, targetSessionId)) return
        val trimmedInput = current.input.trim()
        val explicitProjectId = current.selectedProjectId?.trim()?.takeIf { it.isNotEmpty() }
        val directive = if (explicitProjectId == null) parseHomeProjectDirective(trimmedInput) else null
        val compactFocus = CompactCommand.focusOf(trimmedInput)
        if (compactFocus != null) {
            requestCompact(
                current = current,
                sentText = trimmedInput,
                focus = compactFocus,
                sessionId = targetSessionId,
                projectTargeted = explicitProjectId != null || directive != null,
                host = host,
                providers = providers,
                lockNotice = compactLockNotice,
            )
            return
        }
        if (explicitProjectId != null || directive != null) {
            if (current.attachments.isNotEmpty()) {
                mutableState.value = current.copy(
                    resultMessage = "프로젝트 담당자에게는 첨부 파일을 함께 보낼 수 없어요. 첨부를 빼거나 대화에서 먼저 보내 주세요.",
                    resultIsError = true,
                )
                return
            }
            val content = if (explicitProjectId != null) trimmedInput else directive!!.content
            val matchedProject = explicitProjectId?.let { id -> projects.firstOrNull { it.projectId == id } }
            if (explicitProjectId != null && matchedProject == null) {
                syncAvailableProjects(projects)
                return
            }
            val targetLabel = if (explicitProjectId != null) {
                matchedProject?.name ?: explicitProjectId
            } else {
                directive!!.projectName
            }
            val sentTargetKey = HomeDraftTargetKey.forProject(explicitProjectId)
            val projectIdLookup = projects.associate { it.projectId to it.name }
            val request = if (explicitProjectId != null) {
                HomeProjectRequestInput(
                    content = content,
                    targetProjectId = explicitProjectId,
                    requestId = java.util.UUID.randomUUID().toString(),
                )
            } else {
                HomeProjectRequestInput(
                    content = content,
                    projectName = directive!!.projectName,
                    requestId = java.util.UUID.randomUUID().toString(),
                )
            }
            val sendId = ++nextSendId
            activeSendId = sendId
            isConnected = true
            mutableState.value = current.copy(
                isSending = true,
                resultMessage = null,
                resultIsError = false,
                projectRequestState = HomeProjectRequestUiState.Sending(
                    targetLabel = targetLabel,
                    content = content,
                ),
            )
            viewModelScope.launch {
                quickInstruction.sendHomeProjectRequest(request)
                    .onSuccess { result ->
                        val latest = mutableState.value
                        if (activeSendId != sendId) return@onSuccess
                        activeSendId = null
                        val sameTarget = latest.activeDraftTargetKey == sentTargetKey
                        val shouldClearInput = sameTarget && latest.input.trim() == trimmedInput
                        val nextDrafts = if (shouldClearInput) {
                            (latest.draftsByTarget - sentTargetKey).toPersistentMap()
                        } else {
                            latest.draftsByTarget
                        }
                        val nextUndo = if (shouldClearInput) {
                            (latest.undoByTarget - sentTargetKey).toPersistentMap()
                        } else {
                            latest.undoByTarget
                        }
                        val nextUndoExpected = if (shouldClearInput) {
                            (latest.undoExpectedTextByTarget - sentTargetKey).toPersistentMap()
                        } else {
                            latest.undoExpectedTextByTarget
                        }
                        val nextCard = when (result) {
                            is HomeProjectRequestResult.Delivered -> HomeProjectRequestUiState.Delivered(
                                bindingId = result.bindingId,
                                projectId = result.projectId,
                                projectName = directive?.projectName
                                    ?: projectIdLookup[result.projectId]
                                    ?: targetLabel,
                                sessionId = result.sessionId,
                                content = content,
                            )
                            is HomeProjectRequestResult.Ambiguous -> HomeProjectRequestUiState.Ambiguous(
                                bindingId = result.bindingId,
                                reason = result.reason,
                                content = content,
                                candidates = result.candidates,
                            )
                        }
                        mutableState.value = latest.copy(
                            input = if (shouldClearInput) "" else latest.input,
                            draftsByTarget = nextDrafts,
                            undoByTarget = nextUndo,
                            undoExpectedTextByTarget = nextUndoExpected,
                            isSending = false,
                            resultMessage = null,
                            resultIsError = false,
                            projectRequestState = nextCard,
                        )
                    }
                    .onFailure { error ->
                        val latest = mutableState.value
                        if (activeSendId != sendId) return@onFailure
                        activeSendId = null
                        mutableState.value = latest.copy(
                            isSending = false,
                            projectRequestState = HomeProjectRequestUiState.Error(
                                targetLabel = targetLabel,
                                content = content,
                                message = error.message ?: "프로젝트 요청 전송 실패",
                            ),
                        )
                    }
            }
            return
        }
        val sentText = trimmedInput
        val sentAttachments = current.attachments
        val sentAttachmentIds = sentAttachments.mapTo(mutableSetOf()) { it.id }
        val sentTargetKey = current.activeDraftTargetKey
        val sendId = ++nextSendId
        activeSendId = sendId
        isConnected = true
        preSendMessageCount = current.messages.size
        mutableState.value = BriefingReducer.sending(current)
        viewModelScope.launch {
            val sendResult = if (sentAttachments.isEmpty()) {
                quickInstruction.send(targetSessionId, sentText, current.selectedModel)
            } else {
                quickInstruction.send(targetSessionId, sentText, current.selectedModel, sentAttachments)
            }
            sendResult
                .onSuccess { receipt ->
                    val latest = mutableState.value
                    if (activeSendId != sendId) return@onSuccess
                    activeSendId = null
                    val resolvedSessionId = receipt.sessionId?.takeIf { it.isNotBlank() } ?: targetSessionId
                    val nextState = if (latest.activeDraftTargetKey == sentTargetKey) {
                        BriefingReducer.sent(latest, receipt.status, resolvedSessionId).let { sentState ->
                            val preservedInput = if (latest.input.trim() != sentText) latest.input else ""
                            val remainingAttachments = latest.attachments.filterNot { it.id in sentAttachmentIds }
                            if (preservedInput.isNotEmpty() || remainingAttachments.isNotEmpty()) {
                                val remainingDraft = ComposerDraftSnapshot(
                                    text = preservedInput,
                                    attachments = persistentListOf(*remainingAttachments.toTypedArray()),
                                )
                                sentState.copy(
                                    input = preservedInput,
                                    attachments = remainingDraft.attachments,
                                    draftsByTarget = (sentState.draftsByTarget + (sentTargetKey to remainingDraft)).toPersistentMap(),
                                )
                            } else {
                                sentState
                            }
                        }
                    } else {
                        val saved = latest.draftsByTarget[sentTargetKey]
                        val nextDrafts = if (saved != null) {
                            val remainingText = if (saved.text.trim() == sentText) "" else saved.text
                            val remainingAttachments = saved.attachments
                                .filterNot { it.id in sentAttachmentIds }
                                .toImmutableList()
                            val reconciled = ComposerDraftSnapshot(
                                text = remainingText,
                                attachments = remainingAttachments,
                            )
                            if (reconciled.hasContent) {
                                (latest.draftsByTarget + (sentTargetKey to reconciled)).toPersistentMap()
                            } else {
                                (latest.draftsByTarget - sentTargetKey).toPersistentMap()
                            }
                        } else {
                            latest.draftsByTarget
                        }
                        latest.copy(
                            sessionId = resolvedSessionId ?: latest.sessionId,
                            draftsByTarget = nextDrafts,
                            undoByTarget = (latest.undoByTarget - sentTargetKey).toPersistentMap(),
                            undoExpectedTextByTarget = (latest.undoExpectedTextByTarget - sentTargetKey).toPersistentMap(),
                            isSending = false,
                            isAwaitingReply = true,
                            pendingPrompt = sentText.takeIf { it.isNotEmpty() },
                            resultMessage = null,
                            resultIsError = false,
                            connectionLost = false,
                        )
                    }
                    mutableState.value = nextState
                    lastSessionIsActiveTurn = true
                    if (resolvedSessionId != null && isVisible) {
                        loadSessionInternal(resolvedSessionId, forcePoll = true)
                    }
                }
                .onFailure { error ->
                    val latest = mutableState.value
                    if (activeSendId != sendId) return@onFailure
                    activeSendId = null
                    val message = error.message ?: "지시 전송 실패"
                    val isOfflineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                    mutableState.value = BriefingReducer.failed(latest, message, connectionLost = isOfflineError)
                }
        }
    }

    fun confirmProjectCandidate(candidate: HomeProjectCandidate) {
        val current = mutableState.value.projectRequestState as? HomeProjectRequestUiState.Ambiguous ?: return
        if (current.confirmingProjectId != null) return
        val bindingId = current.bindingId
        val content = current.content
        mutableState.value = mutableState.value.copy(
            projectRequestState = current.copy(
                confirmingProjectId = candidate.projectId,
                error = null,
            ),
        )
        viewModelScope.launch {
            quickInstruction.confirmHomeProjectRequest(
                bindingId = bindingId,
                input = ConfirmHomeProjectRequestInput(
                    content = content,
                    targetProjectId = candidate.projectId,
                    targetEpoch = candidate.targetEpoch,
                ),
            )
                .onSuccess { result ->
                    val latestCard = mutableState.value.projectRequestState
                    if (latestCard !is HomeProjectRequestUiState.Ambiguous || latestCard.bindingId != bindingId) {
                        return@onSuccess
                    }
                    val nextCard = when (result) {
                        is HomeProjectRequestResult.Delivered -> HomeProjectRequestUiState.Delivered(
                            bindingId = result.bindingId,
                            projectId = result.projectId,
                            projectName = candidate.projectName,
                            sessionId = result.sessionId,
                            content = content,
                        )
                        is HomeProjectRequestResult.Ambiguous -> latestCard.copy(
                            bindingId = result.bindingId,
                            confirmingProjectId = null,
                            candidates = result.candidates,
                            reason = result.reason,
                            error = null,
                        )
                    }
                    mutableState.value = mutableState.value.copy(projectRequestState = nextCard)
                }
                .onFailure { error ->
                    val latestCard = mutableState.value.projectRequestState
                    if (latestCard !is HomeProjectRequestUiState.Ambiguous || latestCard.bindingId != bindingId) {
                        return@onFailure
                    }
                    mutableState.value = mutableState.value.copy(
                        projectRequestState = latestCard.copy(
                            confirmingProjectId = null,
                            error = error.message ?: "프로젝트 확정에 실패했습니다",
                        ),
                    )
                }
        }
    }

    private fun resolveAndLoadSession() {
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            if (mutableState.value.messages.isEmpty()) {
                mutableState.value = mutableState.value.copy(isLoading = true)
            }
            quickInstruction.resolveSession()
                .onSuccess { session ->
                    if (!isVisible || !isConnected) return@onSuccess
                    mutableState.value = BriefingReducer.sessionResolved(mutableState.value, session)
                    lastSessionIsActiveTurn = session.isActiveTurn
                    loadSessionInternal(session.sessionId, forcePoll = session.isActiveTurn)
                }
                .onFailure { error ->
                    if (error is kotlinx.coroutines.CancellationException) throw error
                    if (!isVisible || !isConnected) return@onFailure
                    val isOfflineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                    mutableState.value = BriefingReducer.failed(
                        mutableState.value,
                        error.message ?: "대화를 불러오지 못했습니다",
                        connectionLost = isOfflineError,
                    )
                }
        }
    }

    private fun loadSessionInternal(sessionId: String, forcePoll: Boolean = false) {
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            if (mutableState.value.messages.isEmpty()) {
                mutableState.value = mutableState.value.copy(isLoading = true)
            }
            val requestGeneration = ++loadGeneration
            quickInstruction.loadSession(sessionId)
                .onSuccess { detail ->
                    if (requestGeneration != loadGeneration || !isVisible || !isConnected) return@onSuccess
                    val nextState = BriefingReducer.messagesLoaded(
                        mutableState.value,
                        detail,
                        preSendMessageCount = preSendMessageCount,
                    )
                    mutableState.value = nextState
                    lastSessionIsActiveTurn = detail.session.isActiveTurn
                    ensurePolling(sessionId, forceActive = forcePoll && nextState.isAwaitingReply)
                }
                .onFailure { error ->
                    if (error is kotlinx.coroutines.CancellationException) throw error
                    if (requestGeneration != loadGeneration || !isVisible || !isConnected) return@onFailure
                    val isOfflineError = error is IOException || HomeBriefingHelpers.isConnectivityError(error.message)
                    mutableState.value = mutableState.value.copy(
                        isLoading = false,
                        resultMessage = error.message ?: "대화를 불러오지 못했습니다",
                        resultIsError = true,
                        connectionLost = isOfflineError,
                    )
                    ensurePolling(sessionId, forceActive = forcePoll)
                }
        }
    }

    private fun ensurePolling(sessionId: String, forceActive: Boolean = false) {
        if (!isVisible || !isConnected || mutableState.value.sessionId != sessionId) return
        val desiredActiveMode = forceActive || lastSessionIsActiveTurn || mutableState.value.isAwaitingReply
        if (pollJob?.isActive == true) {
            if (pollJobIsActiveMode == desiredActiveMode) return
            pollJob?.cancel()
        }
        pollJobIsActiveMode = desiredActiveMode
        lateinit var launchedJob: Job
        launchedJob = viewModelScope.launch {
            var activePolls = 0
            var expectActive = forceActive
            try {
                while (isActive && isVisible && isConnected && mutableState.value.sessionId == sessionId) {
                    val isTurnActive = expectActive || lastSessionIsActiveTurn || mutableState.value.isAwaitingReply
                    val useActiveInterval = isTurnActive && activePolls < maxActivePolls
                    pollJobIsActiveMode = useActiveInterval
                    val nextDelayMs = if (useActiveInterval) {
                        activePolls += 1
                        activePollIntervalMs
                    } else {
                        if (!isTurnActive) {
                            activePolls = 0
                        }
                        idlePollIntervalMs
                    }
                    delay(nextDelayMs)
                    if (!isActive || !isVisible || !isConnected || mutableState.value.sessionId != sessionId) break
                    val requestGeneration = ++loadGeneration
                    val result = quickInstruction.loadSession(sessionId)
                    if (requestGeneration != loadGeneration || !isVisible || !isConnected || mutableState.value.sessionId != sessionId) continue
                    result.onSuccess { detail ->
                        expectActive = false
                        val nextState = BriefingReducer.messagesLoaded(
                            mutableState.value,
                            detail,
                            preSendMessageCount = preSendMessageCount,
                        )
                        mutableState.value = nextState
                        lastSessionIsActiveTurn = detail.session.isActiveTurn
                        if (!nextState.isAwaitingReply) {
                            activePolls = 0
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
        isVisible = false
        loadJob?.cancel()
        pollJob?.cancel()
        super.onCleared()
    }

    private object NoOpBriefingRealtimeRepository : DeskRealtimeRepository {
        override fun observeEvents(): Flow<DeskRealtimeEvent> = kotlinx.coroutines.flow.emptyFlow()
    }

    private companion object {
        const val ACTIVE_POLL_INTERVAL_MS = 2_000L
        const val IDLE_POLL_INTERVAL_MS = 5_000L
        const val MAX_ACTIVE_POLLS = 310
    }
}

@HiltViewModel
class UsageViewModel @Inject constructor(
    private val usageRepository: UsageRepository,
) : ViewModel() {
    suspend fun sessionUsage(host: HostProfile, id: String) = usageRepository.sessionUsage(host, id)

    suspend fun completionCheckUsage(host: HostProfile, id: String) = usageRepository.completionCheckUsage(host, id)

    suspend fun composerDirectoryItems(
        host: HostProfile,
        target: ComposerDirectoryTarget,
        skills: Boolean,
        provider: String? = null,
        providerDirectory: ProviderDirectory = ProviderDirectory(),
    ): Result<List<ComposerDirectoryItem>> = usageRepository.composerDirectoryItems(host, target, skills, provider, providerDirectory)

    fun cachedComposerDirectoryItems(
        host: HostProfile,
        target: ComposerDirectoryTarget,
        skills: Boolean,
        provider: String? = null,
        providerDirectory: ProviderDirectory = ProviderDirectory(),
    ): List<ComposerDirectoryItem>? = usageRepository.cachedComposerDirectoryItems(host, target, skills, provider, providerDirectory)

    fun subscriptionLimits(host: HostProfile) = usageRepository.subscriptionLimits(host)

    private val mutableState = MutableStateFlow<Loadable<UsageSnapshot>>(Loadable.Idle)
    val state: StateFlow<Loadable<UsageSnapshot>> = mutableState.asStateFlow()

    private val mutableRefreshing = MutableStateFlow(false)
    val isRefreshing: StateFlow<Boolean> = mutableRefreshing.asStateFlow()

    private val mutableRefreshError = MutableStateFlow<String?>(null)
    val refreshError: StateFlow<String?> = mutableRefreshError.asStateFlow()

    private var lastLoadedSnapshot: UsageSnapshot? = null
    private var loadJob: Job? = null
    private var loadGeneration: Long = 0L

    fun load() {
        val generation = ++loadGeneration
        loadJob?.cancel()
        val previous = lastLoadedSnapshot
        if (previous != null) {
            mutableRefreshing.value = true
        } else {
            mutableState.value = Loadable.Loading
        }
        mutableRefreshError.value = null
        loadJob = viewModelScope.launch {
            usageRepository.load()
                .onSuccess { snapshot ->
                    if (generation != loadGeneration) return@launch
                    val merged = if (snapshot.limitsFailed && previous != null) {
                        snapshot.copy(
                            windows = previous.windows,
                            providerEntries = previous.providerEntries,
                            warnRemainingPercent = previous.warnRemainingPercent,
                            limitsFailed = true,
                        )
                    } else {
                        snapshot
                    }
                    lastLoadedSnapshot = merged
                    mutableRefreshing.value = false
                    mutableRefreshError.value = null
                    mutableState.value = Loadable.Loaded(merged)
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (generation != loadGeneration) return@launch
                    val message = err.message ?: "사용량을 불러오지 못했습니다"
                    mutableRefreshing.value = false
                    val currentPrevious = lastLoadedSnapshot
                    if (currentPrevious != null) {
                        mutableRefreshError.value = message
                        mutableState.value = Loadable.Loaded(currentPrevious)
                    } else {
                        mutableState.value = Loadable.Failed(message)
                    }
                }
        }
    }

    fun resetForHostChange() {
        ++loadGeneration
        loadJob?.cancel()
        loadJob = null
        lastLoadedSnapshot = null
        mutableRefreshing.value = false
        mutableRefreshError.value = null
        mutableState.value = Loadable.Idle
    }
}

@HiltViewModel
class IncidentsViewModel @Inject constructor(
    private val incidentRepository: IncidentRepository,
) : ViewModel() {
    private val mutableState = MutableStateFlow<Loadable<IncidentOverview>>(Loadable.Idle)
    val state: StateFlow<Loadable<IncidentOverview>> = mutableState.asStateFlow()
    private var loadJob: Job? = null
    private var loadGeneration: Long = 0L

    fun load() {
        val generation = ++loadGeneration
        loadJob?.cancel()
        mutableState.value = Loadable.Loading
        loadJob = viewModelScope.launch {
            incidentRepository.load()
                .onSuccess { overview ->
                    if (generation == loadGeneration) {
                        mutableState.value = Loadable.Loaded(overview)
                    }
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (generation == loadGeneration) {
                        mutableState.value = Loadable.Failed(incidentFailureMessage(error))
                    }
                }
        }
    }

    private fun incidentFailureMessage(error: Throwable): String = when (error) {
        is UnauthorizedSessionException -> "연결이 만료됐습니다. 기기를 다시 연결하세요."
        is SecurityException -> "이 기기에는 장애 초안 조회 권한이 없습니다."
        is HostNotConnectedException, is IOException -> "호스트 연결을 확인한 뒤 다시 시도하세요."
        is IllegalArgumentException, is SerializationException -> "서버에서 받은 초안 형식을 확인할 수 없습니다."
        else -> "호스트가 조회를 완료하지 못했습니다. 잠시 후 다시 시도하세요."
    }
}

@HiltViewModel
class SettingsViewModel @Inject constructor(
    private val devicePrefs: DevicePrefs,
    private val hostRepository: HostConnectionRepository,
    private val notifier: OngoingStatusNotifier,
    private val approvalNotifier: ApprovalNotifier,
    private val accountFailoverRepository: AccountFailoverRepository,
    private val deskRealtime: DeskRealtimeRepository,
    private val pushRegistrar: PushRegistrar,
) : ViewModel() {
    val prefs: StateFlow<DevicePrefsState> = devicePrefs.state

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()

    private val mutableAccountFailover = MutableStateFlow(AccountFailoverUiState())
    val accountFailover: StateFlow<AccountFailoverUiState> = mutableAccountFailover.asStateFlow()

    private val mutableFailoverToast = MutableStateFlow<DeskRealtimeEvent.ProviderFailover?>(null)
    val activeFailoverToast: StateFlow<DeskRealtimeEvent.ProviderFailover?> = mutableFailoverToast.asStateFlow()

    private val mutableLimitNotice = MutableStateFlow<DeskRealtimeEvent.ProviderLimitReached?>(null)
    val activeLimitNotice: StateFlow<DeskRealtimeEvent.ProviderLimitReached?> = mutableLimitNotice.asStateFlow()

    private val estopChannel = Channel<Boolean>(Channel.BUFFERED)
    val estopChanges: Flow<Boolean> = estopChannel.receiveAsFlow()
    private val reconnectResyncChannel = Channel<Unit>(Channel.CONFLATED)
    val reconnectResyncs: Flow<Unit> = reconnectResyncChannel.receiveAsFlow()

    private val mutableRealtimeEvents = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 32)
    val realtimeEvents: SharedFlow<DeskRealtimeEvent> = mutableRealtimeEvents.asSharedFlow()

    private val roomChangesChannel = Channel<Unit>(Channel.CONFLATED)
    val roomChanges: Flow<Unit> = roomChangesChannel.receiveAsFlow()

    private val approvalsChangedChannel = Channel<Unit>(Channel.CONFLATED)
    val approvalsChanges: Flow<Unit> = approvalsChangedChannel.receiveAsFlow()

    private val workTasksRefreshChannel = Channel<DeskRealtimeEvent.WorkTasksUpdated>(Channel.BUFFERED)
    val workTasksRefreshSignals: Flow<DeskRealtimeEvent.WorkTasksUpdated> = workTasksRefreshChannel.receiveAsFlow()

    private val swarmBatchRefreshLock = Any()
    private val pendingSwarmBatchProjectIds = LinkedHashSet<String>()
    private val swarmBatchRefreshWakeup = Channel<Unit>(Channel.CONFLATED)

    private fun enqueueSwarmBatchRefresh(projectId: String) {
        synchronized(swarmBatchRefreshLock) {
            pendingSwarmBatchProjectIds.add(projectId)
        }
        swarmBatchRefreshWakeup.trySend(Unit)
    }

    private fun pollNextSwarmBatchRefresh(): String? = synchronized(swarmBatchRefreshLock) {
        val iterator = pendingSwarmBatchProjectIds.iterator()
        if (!iterator.hasNext()) {
            null
        } else {
            val next = iterator.next()
            iterator.remove()
            next
        }
    }

    private fun requeueSwarmBatchRefreshAtFront(projectId: String) {
        synchronized(swarmBatchRefreshLock) {
            val remaining = pendingSwarmBatchProjectIds.toList()
            pendingSwarmBatchProjectIds.clear()
            pendingSwarmBatchProjectIds.add(projectId)
            pendingSwarmBatchProjectIds.addAll(remaining)
        }
        swarmBatchRefreshWakeup.trySend(Unit)
    }

    val swarmBatchRefreshSignals: Flow<String> = flow {
        while (true) {
            currentCoroutineContext().ensureActive()
            var next = pollNextSwarmBatchRefresh()
            if (next == null) {
                swarmBatchRefreshWakeup.receive()
                currentCoroutineContext().ensureActive()
                next = pollNextSwarmBatchRefresh()
            }
            while (next != null) {
                try {
                    emit(next)
                } catch (e: CancellationException) {
                    if (!currentCoroutineContext().isActive) {
                        requeueSwarmBatchRefreshAtFront(next)
                    }
                    throw e
                }
                currentCoroutineContext().ensureActive()
                next = pollNextSwarmBatchRefresh()
            }
        }
    }

    private var failoverSnapshot = AccountFailoverSnapshot()
    private var providerErrors = emptyMap<ProviderId, String?>()
    private var realtimeJob: Job? = null
    private var loadJob: Job? = null
    private var loadGeneration = 0L
    private var connectionEpoch = 0L

    fun setNotifications(value: Boolean) {
        devicePrefs.setNotifications(value)
        if (!value) {
            notifier.clear()
            approvalNotifier.clearAll(devicePrefs.notifiedApprovalIds())
            devicePrefs.setNotifiedApprovalIds(emptySet())
            if (pushRegistrar.enabled) {
                viewModelScope.launch { pushRegistrar.unregister() }
            }
        } else if (pushRegistrar.enabled) {
            viewModelScope.launch { pushRegistrar.sync() }
        }
    }
    fun setReadAloud(value: Boolean) = devicePrefs.setReadAloud(value)
    fun setReadAloudScope(scope: ReadAloudScope) = devicePrefs.setReadAloudScope(scope)
    fun setQuietHours(value: Boolean) {
        devicePrefs.setQuietHours(value)
        syncQuietHours()
    }

    fun setQuietRange(start: LocalTime, end: LocalTime) {
        devicePrefs.setQuietRange(start, end)
        syncQuietHours()
    }

    fun setDisplayMode(value: com.agentflow.mobile.prefs.DisplayMode) = devicePrefs.setDisplayMode(value)
    fun setFollowUps(value: Boolean) = devicePrefs.setFollowUps(value)

    private fun syncQuietHours() {
        viewModelScope.launch {
            pushRegistrar.sync()?.onFailure { error ->
                if (error is CancellationException) throw error
                val reason = when (error) {
                    is HostNotConnectedException -> "호스트에 연결돼 있지 않아요"
                    is IOException -> "연결을 확인해 주세요"
                    else -> error.message?.takeIf { it.isNotBlank() } ?: "연결을 확인해 주세요"
                }
                effectChannel.trySend("조용한 시간은 기기에 저장됐지만 서버에 보내지 못했어요. 다음에 다시 보낼게요. ($reason)")
            }
        }
    }

    fun signOut() {
        viewModelScope.launch {
            hostRepository.signOutActiveDevice()
                .onSuccess {
                    notifier.clear()
                    approvalNotifier.clearAll(devicePrefs.notifiedApprovalIds())
                    devicePrefs.setNotifiedApprovalIds(emptySet())
                    pushRegistrar.clearSyncedState()
                    effectChannel.trySend("이 기기의 연결을 끊었습니다")
                }
                .onFailure { effectChannel.trySend(it.message ?: "연결을 끊지 못했습니다") }
        }
    }

    fun syncRealtime(connected: Boolean) {
        realtimeJob?.cancel()
        if (!connected) { mutableFailoverToast.value = null; mutableLimitNotice.value = null; return }
        realtimeJob = viewModelScope.launch {
            deskRealtime.observeEvents().collect { event ->
                mutableRealtimeEvents.tryEmit(event)
                when (event) {
                    is DeskRealtimeEvent.ProviderFailover -> if (event.scope != "session") mutableFailoverToast.value = event
                    is DeskRealtimeEvent.ProviderLimitReached -> mutableLimitNotice.value = event
                    is DeskRealtimeEvent.EstopChanged -> estopChannel.trySend(event.active)
                    is DeskRealtimeEvent.RoomUpdated,
                    is DeskRealtimeEvent.RoomMessageReceived,
                    is DeskRealtimeEvent.RoomCompleted,
                    is DeskRealtimeEvent.RoomHalted,
                    -> roomChangesChannel.trySend(Unit)
                    is DeskRealtimeEvent.ProvidersUpdated,
                    is DeskRealtimeEvent.SettingsUpdated,
                    -> loadAccountFailover()
                    is DeskRealtimeEvent.Reconnected -> {
                        loadAccountFailover()
                        reconnectResyncChannel.trySend(Unit)
                        enqueueSwarmBatchRefresh("")
                    }
                    is DeskRealtimeEvent.BotApprovalsChanged -> approvalsChangedChannel.trySend(Unit)
                    is DeskRealtimeEvent.SwarmBatchUpdated -> enqueueSwarmBatchRefresh(event.projectId.orEmpty())
                    is DeskRealtimeEvent.WorkTasksUpdated -> workTasksRefreshChannel.trySend(event)
                    else -> Unit
                }
            }
        }
    }

    fun resetAccountFailoverForConnectionChange() {
        loadJob?.cancel(); loadGeneration += 1; connectionEpoch += 1
        failoverSnapshot = AccountFailoverSnapshot(); providerErrors = emptyMap()
        mutableFailoverToast.value = null; mutableLimitNotice.value = null; mutableAccountFailover.value = AccountFailoverUiState()
    }

    fun dismissFailoverToast() { mutableFailoverToast.value = null }
    fun dismissLimitNotice() { mutableLimitNotice.value = null }

    fun loadAccountFailover() {
        loadJob?.cancel(); val gen = ++loadGeneration; val conn = connectionEpoch
        mutableAccountFailover.update { it.copy(isLoading = true, errorMessage = null) }
        loadJob = viewModelScope.launch {
            val result = try {
                accountFailoverRepository.load()
            } catch (cancelled: CancellationException) {
                if (gen == loadGeneration && conn == connectionEpoch) publishFailoverState(false, null)
                throw cancelled
            }
            result
                .onSuccess { loaded ->
                    if (gen != loadGeneration || conn != connectionEpoch) return@onSuccess
                    failoverSnapshot = loaded
                    providerErrors = emptyMap()
                    publishFailoverState(false, null)
                }
                .onFailure {
                    if (gen != loadGeneration || conn != connectionEpoch) return@onFailure
                    failoverSnapshot = failoverSnapshot.copy(allowAccountManagement = false)
                    publishFailoverState(false, it.message ?: "프로바이더 계정 설정을 불러오지 못했습니다")
                }
        }
    }

    fun revokeAccountManagement() {
        failoverSnapshot = failoverSnapshot.copy(allowAccountManagement = false)
        publishFailoverState(false, null)
        loadAccountFailover()
    }

    fun selectConversationAccount(account: ProviderAccountItem) {
        if (!failoverSnapshot.allowConversationAccountSwitch || !account.isSelectableForConversation) return
        val exists = failoverSnapshot.accounts.any { it.provider == account.provider && it.id == account.id && it.isSelectableForConversation }
        if (!exists) return
        mutableAccountFailover.update { state ->
            state.copy(
                selectedNewChatAccounts = (state.selectedNewChatAccounts + (account.provider to account.id)).toImmutableMap(),
            )
        }
    }

    private fun publishFailoverState(isLoading: Boolean, errorMessage: String?) {
        val slices = AccountFailoverProjection.buildSlices(failoverSnapshot, emptySet(), providerErrors)
        mutableAccountFailover.update { current ->
            val filteredSelections = if (!failoverSnapshot.allowConversationAccountSwitch) {
                persistentMapOf()
            } else {
                current.selectedNewChatAccounts.filter { (provider, accountId) ->
                    failoverSnapshot.accounts.any { it.provider == provider && it.id == accountId && it.isSelectableForConversation }
                }.toImmutableMap()
            }
            current.copy(
                isLoading = isLoading,
                errorMessage = errorMessage,
                slices = slices,
                allowConversationAccountSwitch = failoverSnapshot.allowConversationAccountSwitch,
                allowAccountManagement = failoverSnapshot.allowAccountManagement,
                selectedNewChatAccounts = filteredSelections,
            )
        }
    }
}

@Immutable
data class BotCatalogUiState(
    val selectedCategoryId: String = "all",
    val categories: ImmutableList<BotTemplateCategory> = persistentListOf(),
    val templates: ImmutableList<BotTemplateSummary> = persistentListOf(),
    val isLoading: Boolean = false,
    val errorMessage: String? = null,
    val busyBotIds: ImmutableSet<String> = persistentSetOf(),
) {
    val filteredTemplates: ImmutableList<BotTemplateSummary>
        get() = if (selectedCategoryId == "all") {
            templates
        } else {
            templates.filter { it.galleryCategory == selectedCategoryId }.toImmutableList()
        }
}

@HiltViewModel
class BotCatalogViewModel @Inject constructor(
    private val botOperations: BotOperationsRepository,
) : ViewModel() {
    private val mutableState = MutableStateFlow(BotCatalogUiState())
    val state: StateFlow<BotCatalogUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()

    private val refreshSignal = Channel<String>(Channel.BUFFERED)
    val botMutated: Flow<String> = refreshSignal.receiveAsFlow()

    private val deletedSignal = Channel<String>(Channel.BUFFERED)
    val botDeleted: Flow<String> = deletedSignal.receiveAsFlow()

    fun load() {
        mutableState.value = mutableState.value.copy(isLoading = true, errorMessage = null)
        viewModelScope.launch {
            botOperations.loadTemplates()
                .onSuccess { (categories, templates) ->
                    mutableState.value = mutableState.value.copy(
                        categories = categories.toImmutableList(),
                        templates = templates.toImmutableList(),
                        isLoading = false,
                        errorMessage = null,
                    )
                }
                .onFailure { error ->
                    mutableState.value = mutableState.value.copy(
                        isLoading = false,
                        errorMessage = error.message ?: "봇 템플릿을 불러오지 못했습니다",
                    )
                }
        }
    }

    fun selectCategory(categoryId: String) {
        mutableState.value = mutableState.value.copy(selectedCategoryId = categoryId)
    }

    fun toggleBotPaused(botId: String, paused: Boolean) {
        if (botId in mutableState.value.busyBotIds) return
        mutableState.value = mutableState.value.copy(
            busyBotIds = (mutableState.value.busyBotIds + botId).toImmutableSet(),
        )
        viewModelScope.launch {
            botOperations.toggleBotPaused(botId, paused)
                .onSuccess {
                    mutableState.value = mutableState.value.copy(
                        busyBotIds = (mutableState.value.busyBotIds - botId).toImmutableSet(),
                    )
                    refreshSignal.trySend(botId)
                    effectChannel.trySend(if (paused) "이 봇을 멈췄습니다" else "이 봇을 다시 켰습니다")
                }
                .onFailure { error ->
                    mutableState.value = mutableState.value.copy(
                        busyBotIds = (mutableState.value.busyBotIds - botId).toImmutableSet(),
                    )
                    effectChannel.trySend(error.message ?: "봇 상태를 변경하지 못했습니다")
                }
        }
    }

    fun deleteBot(botId: String) {
        if (botId in mutableState.value.busyBotIds) return
        mutableState.value = mutableState.value.copy(
            busyBotIds = (mutableState.value.busyBotIds + botId).toImmutableSet(),
        )
        viewModelScope.launch {
            botOperations.deleteBot(botId)
                .onSuccess {
                    mutableState.value = mutableState.value.copy(
                        busyBotIds = (mutableState.value.busyBotIds - botId).toImmutableSet(),
                    )
                    deletedSignal.trySend(botId)
                    effectChannel.trySend("봇을 삭제했습니다")
                }
                .onFailure { error ->
                    mutableState.value = mutableState.value.copy(
                        busyBotIds = (mutableState.value.busyBotIds - botId).toImmutableSet(),
                    )
                    effectChannel.trySend(error.message ?: "봇을 삭제하지 못했습니다")
                }
        }
    }
}

@Immutable
data class SessionRecoveryUiState(
    val sessions: ImmutableList<ResumableSession> = persistentListOf(),
    val resumingIds: ImmutableSet<String> = persistentSetOf(),
    val isLoading: Boolean = false,
    val errorMessage: String? = null,
)

@HiltViewModel
class SessionRecoveryViewModel @Inject constructor(
    private val recoveryRepository: SessionRecoveryRepository,
) : ViewModel() {
    private val mutableState = MutableStateFlow(SessionRecoveryUiState())
    val state: StateFlow<SessionRecoveryUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()

    fun load() {
        mutableState.value = mutableState.value.copy(isLoading = true, errorMessage = null)
        viewModelScope.launch {
            recoveryRepository.loadResumableSessions()
                .onSuccess { list ->
                    mutableState.value = mutableState.value.copy(
                        sessions = list.toImmutableList(),
                        isLoading = false,
                        errorMessage = null,
                    )
                }
                .onFailure { error ->
                    mutableState.value = mutableState.value.copy(
                        isLoading = false,
                        errorMessage = error.message,
                    )
                }
        }
    }

    fun resume(sessionId: String) {
        if (sessionId in mutableState.value.resumingIds) return
        mutableState.value = mutableState.value.copy(
            resumingIds = (mutableState.value.resumingIds + sessionId).toImmutableSet(),
        )
        viewModelScope.launch {
            recoveryRepository.resumeSession(sessionId)
                .onSuccess { result ->
                    val remaining = mutableState.value.sessions.filterNot { it.id == sessionId }
                    mutableState.value = mutableState.value.copy(
                        sessions = remaining.toImmutableList(),
                        resumingIds = (mutableState.value.resumingIds - sessionId).toImmutableSet(),
                        errorMessage = null,
                    )
                    effectChannel.trySend(
                        if (result.alreadyQueued) "이미 대기열에 등록되어 있습니다" else "중단된 대화를 다시 시작했습니다",
                    )
                }
                .onFailure { error ->
                    val msg = error.message ?: "대화를 다시 시작하지 못했습니다"
                    mutableState.value = mutableState.value.copy(
                        resumingIds = (mutableState.value.resumingIds - sessionId).toImmutableSet(),
                    )
                    effectChannel.trySend(msg)
                }
        }
    }

    fun clear() {
        mutableState.value = SessionRecoveryUiState()
    }
}
