package com.agentflow.mobile.ui

import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.ui.NavDisplay
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.dismissTransientSuccessSnackbar
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraMotionPaused
import com.agentflow.mobile.core.designsystem.components.nara.LocalTurnJumpBookmarkStore
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFooterKind
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFooterState
import com.agentflow.mobile.core.designsystem.components.nara.rememberTurnJumpBookmarkStore
import com.agentflow.mobile.core.designsystem.components.nara.resolveNaraUsageFooterState
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpHostOwnerKey
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.core.designsystem.components.showAgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.NotificationProjection
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaResumeAnchor
import com.agentflow.mobile.domain.mvi.ConnectionUiEffect
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.FirstRunPairingPolicy
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiEffect
import com.agentflow.mobile.domain.mvi.PairingStep
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.navigation.SavedConversationRef
import com.agentflow.mobile.navigation.SettingsStart
import com.agentflow.mobile.navigation.ShellAction
import com.agentflow.mobile.navigation.StartupRestoreDecision
import com.agentflow.mobile.navigation.TopLevelTab
import com.agentflow.mobile.navigation.decideStartupRestore
import com.agentflow.mobile.navigation.dispatchShell
import com.agentflow.mobile.navigation.ensureShellRoot
import com.agentflow.mobile.navigation.followActiveHost
import com.agentflow.mobile.navigation.isSameHostPairing
import com.agentflow.mobile.navigation.rememberSettingsCloseFor
import com.agentflow.mobile.navigation.shellUiState
import com.agentflow.mobile.ui.components.HostResourcesSheet
import com.agentflow.mobile.ui.components.HostResourcesSheetBody
import com.agentflow.mobile.ui.components.NaraResponsiveNavPane
import com.agentflow.mobile.ui.components.OverviewHostSwitcherSheet
import com.agentflow.mobile.ui.components.SessionAgentsSheet
import com.agentflow.mobile.ui.components.SessionArtifactsSheet
import com.agentflow.mobile.ui.components.SessionFlowSheet
import com.agentflow.mobile.ui.components.SessionGithubSheet
import com.agentflow.mobile.ui.components.SessionSchedulesSheet
import com.agentflow.mobile.ui.components.SessionOverviewBindings
import com.agentflow.mobile.ui.components.executionHostLabel
import com.agentflow.mobile.ui.components.normalizeServiceTierId
import com.agentflow.mobile.ui.screens.AccountManagementBinding
import com.agentflow.mobile.ui.screens.AppReleaseUpdateScreen
import com.agentflow.mobile.ui.screens.ApprovalScreen
import com.agentflow.mobile.ui.screens.BoardScreen
import com.agentflow.mobile.ui.screens.BotCatalogScreen
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.CreateRoomSheet
import com.agentflow.mobile.ui.screens.EvidenceDetailScreen
import com.agentflow.mobile.ui.screens.EvidenceListScreen
import com.agentflow.mobile.ui.screens.ExpiredBotThreadScreen
import com.agentflow.mobile.ui.screens.FailoverToastBanner
import com.agentflow.mobile.ui.screens.GlobalHaltScreen
import com.agentflow.mobile.ui.screens.HealthStudioScreen
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import com.agentflow.mobile.ui.screens.HostModeDetailScreen
import com.agentflow.mobile.ui.screens.IncidentsScreen
import com.agentflow.mobile.ui.screens.LimitNoticeDialog
import com.agentflow.mobile.ui.screens.NotificationsScreen
import com.agentflow.mobile.ui.screens.PairingActions
import com.agentflow.mobile.ui.screens.PairingScreen
import com.agentflow.mobile.ui.screens.PersonalAssistantScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.QaDetailScreen
import com.agentflow.mobile.ui.screens.QaListScreen
import com.agentflow.mobile.ui.screens.ReferenceScreen
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.ui.screens.SchedulesScreen
import com.agentflow.mobile.ui.screens.ScopeScreen
import com.agentflow.mobile.ui.screens.SettingsScreen
import com.agentflow.mobile.ui.screens.ThreadsScreen
import com.agentflow.mobile.ui.screens.TranscriptSearchScreen
import com.agentflow.mobile.ui.screens.UsageScreen
import com.agentflow.mobile.ui.screens.MobileQuickMenuSheet
import com.agentflow.mobile.ui.screens.ProjectDrawer
import com.agentflow.mobile.ui.screens.ProjectTab
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.ui.screens.approvalCard
import com.agentflow.mobile.ui.screens.botApprovalCards
import com.agentflow.mobile.ui.screens.confirmedApprovalIds
import com.agentflow.mobile.ui.screens.hasAuthoritativeApprovals
import com.agentflow.mobile.ui.screens.outboundSendReadState
import com.agentflow.mobile.ui.screens.resolveApprovalDetailReadState
import com.agentflow.mobile.ui.screens.visibleApprovals
import com.agentflow.mobile.ui.screens.visibleBoardCards
import com.agentflow.mobile.ui.screens.visiblePendingConfirmCount
import com.agentflow.mobile.update.AppReleaseUpdateViewModel
import com.agentflow.mobile.viewmodel.AccountManagementViewModel
import com.agentflow.mobile.viewmodel.BotCatalogViewModel
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.BriefingViewModel
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.DevicesViewModel
import com.agentflow.mobile.viewmodel.HostResourcesViewModel
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import com.agentflow.mobile.viewmodel.GlobalHaltViewModel
import com.agentflow.mobile.viewmodel.HealthStudioViewModel
import com.agentflow.mobile.viewmodel.HomeViewModel
import com.agentflow.mobile.viewmodel.InboxViewModel
import com.agentflow.mobile.viewmodel.IncidentsViewModel
import com.agentflow.mobile.viewmodel.NotificationsViewModel
import com.agentflow.mobile.viewmodel.AfParityViewModel
import com.agentflow.mobile.viewmodel.BotParityViewModel
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import com.agentflow.mobile.ui.components.CompactionPolicyUiAction
import com.agentflow.mobile.ui.components.LocalCompactionPolicyAction
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.ui.screens.FollowSecretRequests
import com.agentflow.mobile.ui.screens.FollowSessionToolApprovals
import com.agentflow.mobile.ui.screens.GlobalToolApprovalsSection
import com.agentflow.mobile.ui.screens.SessionCompactAction
import com.agentflow.mobile.ui.screens.SessionCompactNotices
import com.agentflow.mobile.ui.screens.SessionToolApprovalsSection
import com.agentflow.mobile.ui.screens.SwarmPlanSection
import com.agentflow.mobile.ui.screens.lastQuestionId
import com.agentflow.mobile.ui.screens.workActionsBlockedReason
import com.agentflow.mobile.ui.screens.SessionTodoSheet
import com.agentflow.mobile.ui.screens.isInaccessibleSessionError
import com.agentflow.mobile.ui.screens.resolveProjectSessionComposerLockReason
import com.agentflow.mobile.ui.screens.projectSessionLockNoticeText
import com.agentflow.mobile.viewmodel.PersonalAssistantViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.PmWorkTasksViewModel
import com.agentflow.mobile.viewmodel.WorkTaskSessionLock
import com.agentflow.mobile.viewmodel.canMutateWorkTask
import com.agentflow.mobile.viewmodel.resolveWorkTaskActionDisabledReason
import com.agentflow.mobile.viewmodel.resolveWorkTaskSessionLock
import com.agentflow.mobile.ui.screens.PmTeamSummaryStrip
import com.agentflow.mobile.ui.screens.PmWorkTaskDetailHeaderCard
import com.agentflow.mobile.ui.screens.PmWorkTasksBackBar
import com.agentflow.mobile.ui.screens.PmWorkTasksMobileTriggerLine
import com.agentflow.mobile.ui.screens.PmWorkTasksRightRail
import com.agentflow.mobile.ui.screens.PmWorkTasksSheet
import com.agentflow.mobile.viewmodel.QaAndHostViewModel
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import com.agentflow.mobile.viewmodel.SchedulesViewModel
import com.agentflow.mobile.viewmodel.SecretRequestViewModel
import com.agentflow.mobile.viewmodel.SecretRequestsUiState
import com.agentflow.mobile.viewmodel.SessionOverviewViewModel
import com.agentflow.mobile.viewmodel.SessionRecoveryViewModel
import com.agentflow.mobile.viewmodel.SettingsViewModel
import com.agentflow.mobile.viewmodel.SwarmPlanActions
import com.agentflow.mobile.viewmodel.SwarmPlanViewModel
import com.agentflow.mobile.viewmodel.UsageViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import com.agentflow.mobile.viewmodel.isPinEligible
import com.agentflow.mobile.viewmodel.pinHostKey
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

internal fun HomeUiState.actionScope(reported: String): String = when {
    activeHost == null || authExpired || connectionLost || errorMessage != null -> MobileScope.MOBILE_READONLY.wire
    MobileScope.isMobileOwner(reported) && !MobileScope.isMobileOwner(activeHost?.scope) -> MobileScope.MOBILE_READONLY.wire
    else -> reported
}

internal fun HomeUiState.hostPermissionScope(reported: String): String = when {
    activeHost == null || authExpired -> MobileScope.MOBILE_READONLY.wire
    MobileScope.isMobileOwner(reported) && !MobileScope.isMobileOwner(activeHost?.scope) -> MobileScope.MOBILE_READONLY.wire
    else -> reported
}

internal fun shouldSyncPmActiveSession(
    boundParentSessionId: String?,
    expectedParentSessionId: String?,
    previewTaskId: String?,
    pendingAgentPreviewTask: com.agentflow.mobile.core.model.SessionAgentTarget.Task?,
): Boolean =
    boundParentSessionId != null &&
        expectedParentSessionId == boundParentSessionId &&
        previewTaskId == null &&
        pendingAgentPreviewTask == null

internal fun resolveHostOnline(
    connected: Boolean,
    authExpired: Boolean,
    connectionLost: Boolean,
    isHostOffline: Boolean,
): Boolean = connected && !authExpired && !connectionLost && !isHostOffline

internal fun resolveSettingsReachable(
    hostOnline: Boolean,
    snapshotLoaded: Boolean,
    homeErrorMessage: String?,
    lastProbeHostUrl: String?,
    activeHostUrl: String?,
    lastProbeReachable: Boolean?,
): Boolean {
    if (!hostOnline) return false
    val activeProbeReachable = lastProbeReachable.takeIf {
        activeHostUrl != null && lastProbeHostUrl == activeHostUrl
    }
    return activeProbeReachable ?: (snapshotLoaded && homeErrorMessage == null)
}

internal fun navigateToQaDetail(
    backStack: MutableList<NavKey>,
    target: AppDestination.QaDetail,
    clearToHomeList: Boolean,
    onRefreshSameTop: (AppDestination.QaDetail) -> Unit,
) {
    val sameTop = backStack.lastOrNull() == target
    if (clearToHomeList) {
        backStack.clear()
        backStack.add(AppDestination.Home)
        backStack.add(AppDestination.QaList)
        backStack.add(target)
    }
    if (sameTop) {
        onRefreshSameTop(target)
    }
}

@Composable
fun AgentFlowAppShell(
    incomingPairingUri: String?,
    onPairingUriConsumed: () -> Unit,
    incomingQaAnchor: QaResumeAnchor? = null,
    onQaAnchorConsumed: () -> Unit = {},
    incomingNotificationRoute: com.agentflow.mobile.core.model.NotificationDeepLinkGateState.ReadyToRoute? = null,
    hasPendingNotificationDeepLink: Boolean = false,
    onNotificationTargetConsumed: () -> Unit = {},
    onRequestBiometric: (title: String, subtitle: String, onResult: (Boolean) -> Unit) -> Unit,
    devicePrefs: DevicePrefs? = null,
) {
    val backStack = rememberNavBackStack(AppDestination.Home)
    val snackbarHostState = remember { SnackbarHostState() }

    val homeViewModel: HomeViewModel = hiltViewModel()
    val inboxViewModel: InboxViewModel = hiltViewModel()
    val botLiveViewModel: BotLiveViewModel = hiltViewModel()
    val connectionViewModel: ConnectionViewModel = hiltViewModel()
    val haltViewModel: GlobalHaltViewModel = hiltViewModel()
    val notificationsViewModel: NotificationsViewModel = hiltViewModel()
    val evidenceViewModel: EvidenceViewModel = hiltViewModel()
    val briefingViewModel: BriefingViewModel = hiltViewModel()
    val usageViewModel: UsageViewModel = hiltViewModel()
    val incidentsViewModel: IncidentsViewModel = hiltViewModel()
    val settingsViewModel: SettingsViewModel = hiltViewModel()
    val workspace: WorkspaceViewModel = hiltViewModel()
    val devicesViewModel: DevicesViewModel = hiltViewModel()
    val hostResourcesViewModel: HostResourcesViewModel = hiltViewModel()
    val qaViewModel: QaAndHostViewModel = hiltViewModel()
    val botCatalogViewModel: BotCatalogViewModel = hiltViewModel()
    val sessionRecoveryViewModel: SessionRecoveryViewModel = hiltViewModel()
    val roomThreadViewModel: RoomThreadViewModel = hiltViewModel()
    val projectSessionViewModel: ProjectSessionViewModel = hiltViewModel()
    val healthStudioViewModel: HealthStudioViewModel = hiltViewModel()
    val schedulesViewModel: SchedulesViewModel = hiltViewModel()
    val appReleaseUpdateViewModel: AppReleaseUpdateViewModel = hiltViewModel()
    val updatesViewModel: com.agentflow.mobile.viewmodel.UpdatesViewModel = hiltViewModel()
    val personalAssistantViewModel: PersonalAssistantViewModel = hiltViewModel()
    val botParityViewModel: BotParityViewModel = hiltViewModel()
    val sessionParityViewModel: SessionParityViewModel = hiltViewModel()
    val secretRequestViewModel: SecretRequestViewModel = hiltViewModel()
    val afParityViewModel: AfParityViewModel = hiltViewModel()
    val swarmPlanViewModel: SwarmPlanViewModel = hiltViewModel()
    val pmWorkTasksViewModel: PmWorkTasksViewModel = hiltViewModel()
    val accountManagementViewModel: AccountManagementViewModel = hiltViewModel()
    val liveSurfaceViewModel: com.agentflow.mobile.viewmodel.LiveSurfaceViewModel = hiltViewModel()
    val sessionOverviewViewModel: SessionOverviewViewModel = hiltViewModel()

    var showCreateRoomSheet by remember { mutableStateOf(false) }
    var questionDockExpanded by remember { mutableStateOf(false) }

    val homeState by homeViewModel.state.collectAsStateWithLifecycle()
    val inboxState by inboxViewModel.state.collectAsStateWithLifecycle()
    val botLiveState by botLiveViewModel.state.collectAsStateWithLifecycle()
    val formStates by botLiveViewModel.formStates.collectAsStateWithLifecycle()
    val connectionState by connectionViewModel.state.collectAsStateWithLifecycle()
    val haltState by haltViewModel.state.collectAsStateWithLifecycle()
    val notificationsState by notificationsViewModel.state.collectAsStateWithLifecycle()
    val lastRead by notificationsViewModel.lastReadEpochMs.collectAsStateWithLifecycle()
    val evidenceState by evidenceViewModel.state.collectAsStateWithLifecycle()
    val briefingState by briefingViewModel.state.collectAsStateWithLifecycle()
    val usageState by usageViewModel.state.collectAsStateWithLifecycle()
    val usageRefreshing by usageViewModel.isRefreshing.collectAsStateWithLifecycle()
    val usageRefreshError by usageViewModel.refreshError.collectAsStateWithLifecycle()
    val incidentsState by incidentsViewModel.state.collectAsStateWithLifecycle()
    val prefs by settingsViewModel.prefs.collectAsStateWithLifecycle()
    val accountFailoverState by settingsViewModel.accountFailover.collectAsStateWithLifecycle()
    val activeFailoverToast by settingsViewModel.activeFailoverToast.collectAsStateWithLifecycle()
    val activeLimitNotice by settingsViewModel.activeLimitNotice.collectAsStateWithLifecycle()
    val devicesState by devicesViewModel.state.collectAsStateWithLifecycle()
    val hostResourcesState by hostResourcesViewModel.state.collectAsStateWithLifecycle()
    val liveSurfaceSummary by remember(liveSurfaceViewModel) {
        liveSurfaceViewModel.state
            .map { state ->
                LiveSurfaceOverviewSummary(
                    sessionId = state.sessionId,
                    available = state.available,
                    activeDeviceName = state.activeSurface?.displayName
                        ?.takeIf { it.isNotBlank() }
                        ?.takeIf { state.available && state.surfaces.isNotEmpty() }
                        ?.let { com.agentflow.mobile.core.model.formatLiveSurfaceDisplayName(it) },
                )
            }
            .distinctUntilChanged()
    }.collectAsStateWithLifecycle(initialValue = LiveSurfaceOverviewSummary())
    val sessionOverviewState by sessionOverviewViewModel.state.collectAsStateWithLifecycle()
    val overviewScope = rememberCoroutineScope()
    val overviewUriHandler = LocalUriHandler.current
    val qaState by qaViewModel.state.collectAsStateWithLifecycle()
    val personalAssistantState by personalAssistantViewModel.state.collectAsStateWithLifecycle()
    val botParityState by botParityViewModel.state.collectAsStateWithLifecycle()
    val sessionParityState by sessionParityViewModel.state.collectAsStateWithLifecycle()
    val secretRequestsState by secretRequestViewModel.state.collectAsStateWithLifecycle()
    val swarmPlanState by swarmPlanViewModel.state.collectAsStateWithLifecycle()
    val personalLifecycleOwner = LocalLifecycleOwner.current
    val currentActivity = LocalActivity.current
    DisposableEffect(personalLifecycleOwner, currentActivity) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_STOP -> if (currentActivity?.isChangingConfigurations != true) {
                    personalAssistantViewModel.onAppBackgrounded()
                }
                Lifecycle.Event.ON_START -> personalAssistantViewModel.onAppForegrounded()
                else -> Unit
            }
        }
        personalLifecycleOwner.lifecycle.addObserver(observer)
        onDispose { personalLifecycleOwner.lifecycle.removeObserver(observer) }
    }
    val botCatalogState by botCatalogViewModel.state.collectAsStateWithLifecycle()
    val recoveryState by sessionRecoveryViewModel.state.collectAsStateWithLifecycle()
    val roomThreadState by roomThreadViewModel.state.collectAsStateWithLifecycle()
    val projectSessionState by projectSessionViewModel.state.collectAsStateWithLifecycle()
    val healthStudioState by healthStudioViewModel.state.collectAsStateWithLifecycle()
    val schedulesState by schedulesViewModel.state.collectAsStateWithLifecycle()
    val appReleaseUpdateState by appReleaseUpdateViewModel.state.collectAsStateWithLifecycle()
    val hostUpdatesState by updatesViewModel.state.collectAsStateWithLifecycle()

    val nowMs by produceState(System.currentTimeMillis()) {
        while (true) {
            value = System.currentTimeMillis()
            delay(30_000)
        }
    }
    val speaker = rememberSpeaker()

    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle, homeViewModel, qaViewModel, hostResourcesViewModel, updatesViewModel) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_START -> {
                    homeViewModel.setForeground(true)
                    qaViewModel.reloadOnForegroundResume()
                    hostResourcesViewModel.refresh()
                    updatesViewModel.load(refresh = false)
                }
                Lifecycle.Event.ON_STOP -> homeViewModel.setForeground(false)
                else -> Unit
            }
        }
        homeViewModel.setForeground(lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED))
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            homeViewModel.setForeground(false)
        }
    }

    val snapshot = homeState.snapshot
    LaunchedEffect(snapshot) {
        if (snapshot != null) {
            inboxViewModel.setApprovals(snapshot.approvals)
            haltViewModel.syncFromSnapshot(snapshot.estop)
            evidenceViewModel.onSnapshot(snapshot.evidence)
            notificationsViewModel.onSnapshotRefreshed()
        }
    }
    LaunchedEffect(snapshot, homeState.activeHost?.id, homeState.errorMessage, homeState.authExpired, homeState.connectionLost) {
        val host = homeState.activeHost
        if (snapshot != null && host != null && homeState.errorMessage == null && !homeState.authExpired && !homeState.connectionLost) {
            val validSessionIds = snapshot.knownSessionIds
                ?: snapshot.projects.flatMap { it.sessions }.mapTo(mutableSetOf()) { it.sessionId }
            workspace.prunePins(host, validSessionIds)
        }
    }

    LaunchedEffect(haltState.estop.active) { personalAssistantViewModel.onEstopChanged(haltState.estop.active) }
    LaunchedEffect(settingsViewModel) {
        settingsViewModel.estopChanges.collect { active ->
            personalAssistantViewModel.onEstopChanged(active)
            homeViewModel.refresh()
        }
    }
    val currentActiveHostKey by rememberUpdatedState(homeState.activeHost?.let(::pinHostKey))
    val currentSnapshot by rememberUpdatedState(homeState.snapshot)
    DisposableEffect(projectSessionViewModel, homeViewModel, workspace) {
        projectSessionViewModel.suppressRealtimePin = { sid ->
            val hostKey = currentActiveHostKey
            hostKey != null && workspace.pinCoordinator.isInFlight(hostKey, sid)
        }
        homeViewModel.activePinOverridesForHost = { host ->
            workspace.pinCoordinator.activePinOverrides(pinHostKey(host))
        }
        onDispose {
            projectSessionViewModel.suppressRealtimePin = { false }
            homeViewModel.activePinOverridesForHost = { emptyMap() }
        }
    }
    LaunchedEffect(settingsViewModel, schedulesViewModel, botParityViewModel, sessionOverviewViewModel) {
        settingsViewModel.realtimeEvents.collect { event ->
            schedulesViewModel.onRealtimeEvent(event)
            botParityViewModel.onRealtimeEvent(event)
            sessionOverviewViewModel.onRealtimeEvent(event)
            when (event) {
                is com.agentflow.mobile.core.model.DeskRealtimeEvent.InboxChanged,
                is com.agentflow.mobile.core.model.DeskRealtimeEvent.SessionDeleted,
                is com.agentflow.mobile.core.model.DeskRealtimeEvent.ProjectUpdated,
                is com.agentflow.mobile.core.model.DeskRealtimeEvent.SettingsUpdated,
                -> homeViewModel.refresh()
                is com.agentflow.mobile.core.model.DeskRealtimeEvent.ProvidersUpdated -> {
                    workspace.clearProviderDiscovery()
                    homeViewModel.refresh()
                }
                is com.agentflow.mobile.core.model.DeskRealtimeEvent.SessionUpdated -> {
                    val existing = currentSnapshot?.let { snap ->
                        snap.projects.asSequence().flatMap { it.sessions.asSequence() }
                            .firstOrNull { it.sessionId == event.sessionId }
                            ?: snap.projectlessSessions.firstOrNull { it.sessionId == event.sessionId }
                    }
                    val hostKey = currentActiveHostKey
                    if (event.hasPinnedField && hostKey != null) {
                        if (workspace.pinCoordinator.shouldApplyRealtimePin(
                                hostKey = hostKey,
                                sessionId = event.sessionId,
                                currentPinnedAt = existing?.pinnedAt,
                                incomingPinnedAt = event.pinnedAt,
                            )
                        ) {
                            homeViewModel.dispatch(
                                com.agentflow.mobile.domain.mvi.HomeUiIntent.SessionPinChanged(
                                    sessionId = event.sessionId,
                                    pinnedAt = event.pinnedAt,
                                ),
                            )
                            projectSessionViewModel.applySessionPinnedAt(event.sessionId, event.pinnedAt)
                        }
                    }
                    if (workspace.pinCoordinator.shouldRefreshForArchiveTransition(
                            currentArchived = existing?.isArchived,
                            incomingArchivedAt = event.archivedAt,
                            hasArchivedField = event.hasArchivedField,
                        )
                    ) {
                        homeViewModel.refresh()
                    }
                }
                else -> Unit
            }
        }
    }
    LaunchedEffect(settingsViewModel) {
        settingsViewModel.reconnectResyncs.collect {
            homeViewModel.refresh()
            pmWorkTasksViewModel.forceRefreshAfterReconnect()
            swarmPlanViewModel.refresh()
        }
    }
    LaunchedEffect(settingsViewModel) {
        settingsViewModel.roomChanges.collect {
            homeViewModel.refresh()
        }
    }
    LaunchedEffect(settingsViewModel) {
        settingsViewModel.approvalsChanges.collect {
            homeViewModel.refresh()
        }
    }
    LaunchedEffect(inboxState.lastOutcome) {
        val outcome = inboxState.lastOutcome ?: return@LaunchedEffect
        if (outcome.awaitingSnapshot || outcome.approvalId in inboxState.terminalApprovalIds) {
            homeViewModel.refresh()
        }
    }

    LaunchedEffect(backStack) { backStack.ensureShellRoot() }
    val dispatch = remember(backStack, snackbarHostState) {
        { action: ShellAction ->
            if (action is ShellAction.SelectTab) snackbarHostState.dismissTransientSuccessSnackbar()
            backStack.dispatchShell(action)
        }
    }

    fun push(destination: AppDestination) = dispatch(ShellAction.Open(destination))
    fun pop() = dispatch(ShellAction.Back)
    fun selectTab(tab: TopLevelTab) = dispatch(ShellAction.SelectTab(tab))

    var firstRunPairingEvaluated by rememberSaveable { mutableStateOf(false) }
    var firstRunPairingActive by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(incomingPairingUri) {
        if (!incomingPairingUri.isNullOrBlank()) {
            firstRunPairingEvaluated = true
            backStack.clear()
            backStack.add(AppDestination.Home)
            backStack.add(AppDestination.Pairing)
            connectionViewModel.handleIncomingDeepLink(incomingPairingUri)
            onPairingUriConsumed()
        }
    }

    LaunchedEffect(incomingQaAnchor) {
        val anchor = incomingQaAnchor ?: return@LaunchedEffect
        firstRunPairingEvaluated = true
        firstRunPairingActive = false
        val target = AppDestination.QaDetail(
            afRun = anchor.afRun,
            requestId = anchor.requestId,
            attempt = anchor.attempt,
            platform = anchor.platform?.wire,
        )
        navigateToQaDetail(backStack, target, clearToHomeList = true) { detail ->
            qaViewModel.openDetail(
                afRun = detail.afRun,
                requestId = detail.requestId,
                attempt = detail.attempt,
                platform = QaPlatform.fromWire(detail.platform),
            )
        }
        onQaAnchorConsumed()
    }

    LaunchedEffect(incomingNotificationRoute) {
        val route = incomingNotificationRoute ?: return@LaunchedEffect
        firstRunPairingEvaluated = true
        firstRunPairingActive = false
        val target = route.request.target
        val qaTarget = (target as? com.agentflow.mobile.core.model.NotificationDeepLinkTarget.QaDetail)?.anchor?.let { anchor ->
            AppDestination.QaDetail(
                afRun = anchor.afRun,
                requestId = anchor.requestId,
                attempt = anchor.attempt,
                platform = anchor.platform?.wire,
            )
        }
        val sameQaTop = qaTarget != null && backStack.lastOrNull() == qaTarget
        dispatch(ShellAction.Notification(target))
        if (sameQaTop) {
            qaViewModel.openDetail(
                afRun = qaTarget.afRun,
                requestId = qaTarget.requestId,
                attempt = qaTarget.attempt,
                platform = QaPlatform.fromWire(qaTarget.platform),
            )
        }
        onNotificationTargetConsumed()
        if (route.requiresOnlineVerification) {
            snackbarHostState.showAgentFlowSnackbar(
                message = "오프라인 상태입니다 · 연결 복구 뒤 최신 상태를 확인하세요",
                tone = SnackbarTone.ERROR,
            )
        } else if (route.readOnlyMode) {
            snackbarHostState.showAgentFlowSnackbar(
                message = "보기만 권한으로 열었습니다 · 승인·실행은 잠겨 있습니다",
                tone = SnackbarTone.INFO,
            )
        }
    }

    LaunchedEffect(inboxViewModel) {
        collectInboxEffects(
            effects = inboxViewModel.effects,
            snackbarHostState = snackbarHostState,
            onRefreshApprovals = homeViewModel::refresh,
            onOpenApproval = { approvalId ->
                homeViewModel.refresh()
                push(AppDestination.Approval(approvalId))
            },
        )
    }
    LaunchedEffect(connectionViewModel) {
        connectionViewModel.effects.collect { effect ->
            if (effect is ConnectionUiEffect.Notify) {
                val liveState = connectionViewModel.state.value
                val onPairing = backStack.lastOrNull() == AppDestination.Pairing
                val shownInlineOnPairing = effect.isError &&
                    onPairing &&
                    liveState.pairingStep == PairingStep.ENTRY &&
                    liveState.errorMessage == effect.message
                if (!shownInlineOnPairing) {
                    snackbarHostState.currentSnackbarData?.dismiss()
                    snackbarHostState.showAgentFlowSnackbar(
                        message = effect.message,
                        tone = if (effect.isError) SnackbarTone.ERROR else SnackbarTone.SUCCESS,
                    )
                }
            }
        }
    }
    LaunchedEffect(evidenceViewModel) {
        evidenceViewModel.rereads.collect { homeViewModel.refresh() }
    }
    LaunchedEffect(evidenceViewModel) {
        evidenceViewModel.messages.collect { snackbarHostState.showAgentFlowSnackbar(it) }
    }
    LaunchedEffect(botLiveViewModel) {
        botLiveViewModel.messages.collect { snackbarHostState.showAgentFlowSnackbar(it) }
    }
    LaunchedEffect(sessionRecoveryViewModel) {
        sessionRecoveryViewModel.messages.collect {
            snackbarHostState.showAgentFlowSnackbar(it)
            homeViewModel.refresh()
        }
    }
    LaunchedEffect(botLiveViewModel) {
        botLiveViewModel.submittedApprovals.collect { homeViewModel.refresh() }
    }
    LaunchedEffect(devicesViewModel) {
        devicesViewModel.messages.collect {
            snackbarHostState.showAgentFlowSnackbar(it)
            homeViewModel.refresh()
        }
    }
    LaunchedEffect(settingsViewModel) {
        settingsViewModel.messages.collect { snackbarHostState.showAgentFlowSnackbar(it) }
    }
    LaunchedEffect(qaViewModel) {
        qaViewModel.messages.collect { snackbarHostState.showAgentFlowSnackbar(it) }
    }
    LaunchedEffect(workspace) {
        workspace.messages.collect {
            snackbarHostState.showAgentFlowSnackbar(it, tone = SnackbarTone.ERROR)
        }
    }
    LaunchedEffect(botCatalogViewModel) {
        botCatalogViewModel.messages.collect { snackbarHostState.showAgentFlowSnackbar(it) }
    }
    LaunchedEffect(schedulesViewModel) {
        schedulesViewModel.effects.collect { snackbarHostState.showAgentFlowSnackbar(it) }
    }
    LaunchedEffect(botCatalogViewModel) {
        botCatalogViewModel.botMutated.collect { homeViewModel.refresh() }
    }
    LaunchedEffect(botCatalogViewModel) {
        botCatalogViewModel.botDeleted.collect { deletedBotId ->
            homeViewModel.removeBotLocally(deletedBotId)
            val top = backStack.lastOrNull()
            if (top is AppDestination.BotThread && top.botId == deletedBotId) {
                pop()
            }
        }
    }
    LaunchedEffect(botLiveViewModel) {
        botLiveViewModel.deletedBots.collect { deletedBotId ->
            homeViewModel.removeBotLocally(deletedBotId)
            val top = backStack.lastOrNull()
            if (top is AppDestination.BotThread && top.botId == deletedBotId) {
                pop()
            }
        }
    }
    LaunchedEffect(roomThreadViewModel) {
        roomThreadViewModel.messages.collect { snackbarHostState.showAgentFlowSnackbar(it) }
    }
    LaunchedEffect(projectSessionViewModel) {
        projectSessionViewModel.messages.collect { snackbarHostState.showAgentFlowSnackbar(it) }
    }
    LaunchedEffect(healthStudioViewModel) {
        healthStudioViewModel.messages.collect { snackbarHostState.showAgentFlowSnackbar(it) }
    }
    LaunchedEffect(roomThreadViewModel) {
        roomThreadViewModel.roomMutated.collect { homeViewModel.refresh() }
    }
    LaunchedEffect(roomThreadViewModel) {
        roomThreadViewModel.roomCreated.collect { newRoomId ->
            showCreateRoomSheet = false
            push(AppDestination.RoomThread(newRoomId))
        }
    }
    LaunchedEffect(roomThreadViewModel) {
        roomThreadViewModel.botHandoffs.collect { handoff ->
            botLiveViewModel.stageHandoffDraft(handoff.botId, handoff.prompt)
            push(AppDestination.BotThread(botId = handoff.botId))
        }
    }

    val currentKey = backStack.lastOrNull() ?: AppDestination.Home
    val unread = NotificationProjection.project(snapshot?.notifications.orEmpty(), NotificationFilter.ALL, lastRead).unreadCount
    val approvalsAuthoritative = homeState.hasAuthoritativeApprovals()
    val confirmedIds = remember(snapshot?.approvalFeedState, approvalsAuthoritative) {
        snapshot?.confirmedApprovalIds(approvalsAuthoritative)
    }
    val visibleBoardCards = remember(snapshot?.boardCards, confirmedIds) {
        visibleBoardCards(snapshot?.boardCards.orEmpty(), confirmedIds)
    }
    val visibleApprovals = remember(snapshot?.approvals, confirmedIds) {
        visibleApprovals(snapshot?.approvals.orEmpty(), confirmedIds)
    }
    val pendingConfirmCount = remember(snapshot?.boardCards, confirmedIds) {
        visiblePendingConfirmCount(snapshot?.boardCards.orEmpty(), confirmedIds)
    }
    val activeHost = homeState.activeHost
    val connected = activeHost != null
    val realtimeConnected = connected && !homeState.authExpired
    val hostOnline = resolveHostOnline(
        connected = connected,
        authExpired = homeState.authExpired,
        connectionLost = homeState.connectionLost,
        isHostOffline = homeState.isHostOffline,
    )
    val hostResourcesOffline = !hostOnline
    LaunchedEffect(activeHost?.baseUrl, hostOnline, snapshot?.generatedAt) {
        val url = activeHost?.baseUrl
        if (url != null && hostOnline && snapshot != null && homeState.errorMessage == null) {
            connectionViewModel.clearFailedProbeForOnlineHost(url)
        }
    }
    LaunchedEffect(hostResourcesOffline) {
        hostResourcesViewModel.setOffline(hostResourcesOffline)
        if (!hostResourcesOffline) hostResourcesViewModel.refresh()
    }
    val currentHostProjectId = remember(currentKey, snapshot?.projects, snapshot?.projectlessSessions, briefingState.selectedProjectId) {
        when (val key = currentKey) {
            is AppDestination.ProjectSession -> {
                val isProjectless = snapshot?.projectlessSessions.orEmpty().any { it.sessionId == key.sessionId }
                snapshot?.projects.orEmpty().firstOrNull { project ->
                    project.sessions.any { it.sessionId == key.sessionId }
                }?.projectId ?: if (isProjectless) {
                    null
                } else {
                    snapshot?.projects.orEmpty().firstOrNull { it.name == key.projectName }?.projectId
                }
            }
            else -> briefingState.selectedProjectId
        }
    }
    val actionScope = homeState.actionScope(qaState.activeScope)
    val allowEdit = MobileScope.isMobileOwner(actionScope)
    val prefsContext = androidx.compose.ui.platform.LocalContext.current
    val resolvedDevicePrefs = devicePrefs ?: remember(prefsContext) { DevicePrefs(prefsContext.applicationContext) }
    val recordLastConversation: (String, String) -> Unit = { sessionId, projectName ->
        val hostId = activeHost?.id
        val isProjectless = snapshot?.projectlessSessions.orEmpty().any { it.sessionId == sessionId }
        val matchedProject = snapshot?.projects.orEmpty().firstOrNull { project ->
            project.sessions.any { it.sessionId == sessionId }
        }
        val matchedSession = matchedProject?.sessions?.firstOrNull { it.sessionId == sessionId }
        val projectId = matchedProject?.projectId ?: if (isProjectless) {
            null
        } else {
            snapshot?.projects.orEmpty().firstOrNull { it.name == projectName }?.projectId
        }
        if (!hostId.isNullOrBlank() && !projectId.isNullOrBlank() && matchedSession?.isSideChat != true) {
            resolvedDevicePrefs.setLastConversation(hostId, projectId, sessionId)
        }
    }
    val openSession: (String, String) -> Unit = { id, title ->
        recordLastConversation(id, title)
        push(AppDestination.ProjectSession(id, title))
    }
    val openSessionWithMode: (String, String, ProjectMode?) -> Unit = { id, title, projectMode ->
        recordLastConversation(id, title)
        if (projectMode != null) {
            projectSessionViewModel.openSession(
                sessionId = id,
                projectName = title,
                projectMode = projectMode,
            )
        }
        push(AppDestination.ProjectSession(id, title))
    }
    LaunchedEffect(activeHost?.id, currentKey, snapshot?.projects, snapshot?.projectlessSessions) {
        val sessionKey = currentKey as? AppDestination.ProjectSession ?: return@LaunchedEffect
        recordLastConversation(sessionKey.sessionId, sessionKey.projectName)
    }
    var restoredHostId by rememberSaveable { mutableStateOf<String?>(null) }
    var homeEngagedHostId by rememberSaveable { mutableStateOf<String?>(null) }
    val closePairing: () -> Unit = {
        if (firstRunPairingActive && connectionState.activeProfile == null && connectionState.profiles.isEmpty() && activeHost == null) {
            resolvedDevicePrefs.setSkippedFirstRunPairing(true)
        }
        firstRunPairingActive = false
        connectionViewModel.restartPairing()
        homeViewModel.refresh()
        pop()
    }
    LaunchedEffect(
        connectionState.hasLoadedProfiles,
        connectionState.profiles,
        connectionState.activeProfile,
        activeHost,
        incomingPairingUri,
        incomingQaAnchor,
        incomingNotificationRoute,
        hasPendingNotificationDeepLink,
        currentKey,
    ) {
        if (!connectionState.hasLoadedProfiles) return@LaunchedEffect
        if (connectionState.profiles.isNotEmpty() || connectionState.activeProfile != null || activeHost != null) {
            resolvedDevicePrefs.setEverRegisteredHost(true)
            firstRunPairingEvaluated = true
            firstRunPairingActive = false
            return@LaunchedEffect
        }
        val hasPendingDeepLink = incomingPairingUri != null ||
            incomingQaAnchor != null ||
            incomingNotificationRoute != null ||
            hasPendingNotificationDeepLink ||
            connectionState.pendingPairingConfirmation != null
        if (hasPendingDeepLink) {
            firstRunPairingEvaluated = true
            return@LaunchedEffect
        }
        if (FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles = connectionState.hasLoadedProfiles,
                profilesIsEmpty = connectionState.profiles.isEmpty(),
                hasActiveProfile = connectionState.activeProfile != null || activeHost != null,
                hasEverRegistered = resolvedDevicePrefs.hasEverRegisteredHost(),
                hasSkippedFirstRun = resolvedDevicePrefs.hasSkippedFirstRunPairing(),
                hasEvaluatedThisLaunch = firstRunPairingEvaluated,
                hasPendingDeepLink = hasPendingDeepLink,
                isPairingOpen = currentKey == AppDestination.Pairing,
            )
        ) {
            firstRunPairingEvaluated = true
            firstRunPairingActive = true
            backStack.add(AppDestination.Pairing)
        }
    }
    val engageHome = {
        activeHost?.id?.let { hostId ->
            homeEngagedHostId = hostId
            restoredHostId = hostId
        }
    }
    LaunchedEffect(
        activeHost?.id,
        snapshot,
        realtimeConnected,
        incomingPairingUri,
        incomingQaAnchor,
        incomingNotificationRoute,
        briefingState.input,
        briefingState.attachments.size,
        briefingState.isSending,
        currentKey,
        homeEngagedHostId,
    ) {
        val hostId = activeHost?.id ?: return@LaunchedEffect
        if (!realtimeConnected) return@LaunchedEffect
        val hasActivity = homeEngagedHostId == hostId ||
            briefingState.input.isNotBlank() ||
            briefingState.attachments.isNotEmpty() ||
            briefingState.isSending
        val hasDeepLink = incomingPairingUri != null || incomingQaAnchor != null || incomingNotificationRoute != null
        val saved = resolvedDevicePrefs.lastConversation(hostId)?.let { (projectId, sessionId) ->
            SavedConversationRef(projectId, sessionId)
        }
        when (
            val decision = decideStartupRestore(
                hostId = hostId,
                restoredHostId = restoredHostId,
                snapshotLoaded = snapshot != null,
                projects = snapshot?.projects.orEmpty(),
                hasDeepLink = hasDeepLink,
                hasUserActivityOnHome = hasActivity,
                backStackIsRootHome = backStack.size == 1 && backStack.first() == AppDestination.Home,
                saved = saved,
            )
        ) {
            StartupRestoreDecision.Wait -> Unit
            StartupRestoreDecision.LockHost -> restoredHostId = hostId
            is StartupRestoreDecision.OpenSession -> {
                restoredHostId = hostId
                backStack.add(decision.destination)
            }
        }
    }
    var lastHost by remember { mutableStateOf(activeHost) }
    var lastAuthExpired by remember { mutableStateOf(false) }
    var hostConnectionGeneration by remember { mutableStateOf(0L) }
    val turnJumpBookmarkStore = rememberTurnJumpBookmarkStore()
    LaunchedEffect(activeHost, homeState.authExpired) {
        workspace.forgetNotesOutside(activeHost?.takeUnless { homeState.authExpired })
        val turnJumpOwnerKey = activeHost?.takeUnless { homeState.authExpired }?.let(::turnJumpHostOwnerKey)
        if (homeState.authExpired ||
            (lastHost != null && activeHost == null) ||
            (activeHost != null && turnJumpOwnerKey == null)
        ) {
            turnJumpBookmarkStore.clearAll()
        } else if (turnJumpOwnerKey != null) {
            turnJumpBookmarkStore.syncHost(turnJumpOwnerKey)
        }
        val hostIdentityChanged = !isSameHostPairing(lastHost, activeHost)
        val authJustExpired = homeState.authExpired && !lastAuthExpired
        if (lastHost != activeHost || homeState.authExpired) {
            if (hostIdentityChanged || authJustExpired) {
                hostConnectionGeneration += 1L
                showCreateRoomSheet = false
                hostResourcesViewModel.closeSheet()
                sessionOverviewViewModel.resetConnection()
                accountManagementViewModel.cancelLogin()
                briefingViewModel.resetConnection()
                botLiveViewModel.resetConnection()
                projectSessionViewModel.resetConnection()
                pmWorkTasksViewModel.resetConnection()
                roomThreadViewModel.resetConnection()
            } else {
                briefingViewModel.syncSession(false, null)
            }
            backStack.followActiveHost(lastHost, activeHost)
            lastHost = activeHost
        }
        lastAuthExpired = homeState.authExpired
    }
    LaunchedEffect(activeHost?.id, activeHost?.baseUrl, homeState.authExpired) {
        workspace.clearProviderDiscovery()
        settingsViewModel.resetAccountFailoverForConnectionChange()
        settingsViewModel.syncRealtime(realtimeConnected)
        if (activeHost != null && !homeState.authExpired) {
            settingsViewModel.loadAccountFailover()
            workspace.providerModelsDiscovery(activeHost)
        }
    }
    val effectiveHostStatus = qaState.hostStatus ?: snapshot?.hostMode
        ?.takeIf { it != com.agentflow.mobile.core.model.HostMode.NORMAL }
        ?.let { mode ->
            com.agentflow.mobile.core.model.HostStatus(
                mode = mode,
                headlessHost = true,
                canResume = mode == com.agentflow.mobile.core.model.HostMode.BOOT_HOLD,
            )
        }

    val workspaceSnapshot = snapshot?.takeIf { realtimeConnected }
    val projectTabSelection = key(
        activeHost?.id,
        activeHost?.pairedAtEpochMs,
        backStack.firstOrNull() == AppDestination.Projects(),
    ) {
        rememberSaveable { mutableStateOf<String?>(null) }
    }
    val pendingOpenAddProject = remember { mutableStateOf(false) }
    val directoryHost = activeHost?.takeIf {
        allowEdit &&
            !homeState.authExpired &&
            !homeState.connectionLost &&
            !homeState.isHostOffline &&
            snapshot?.estop?.active != true &&
            effectiveHostStatus?.mode?.isRestricted != true
    }
    val providerDiscovery by workspace.providerDiscovery.collectAsStateWithLifecycle()
    val refreshModels: (suspend (List<String>, Map<String, String>) -> List<Pair<String, String?>>)? =
        remember(activeHost, allowEdit, workspace) {
            if (activeHost != null && allowEdit) {
                { ids, names -> workspace.refreshProviderModels(activeHost, ids, names) }
            } else {
                null
            }
        }
    val providerDirectory = snapshot?.providers ?: ProviderDirectory()
    val favoriteModels = rememberFavoriteModels(
        host = activeHost,
        stored = snapshot?.favoriteModels.orEmpty(),
        writable = directoryHost != null && realtimeConnected,
        workspace = workspace,
        onSaved = homeViewModel::refresh,
        onBackgroundFailed = { message ->
            snackbarHostState.currentSnackbarData?.dismiss()
            snackbarHostState.showAgentFlowSnackbar(message = message, tone = SnackbarTone.ERROR)
        },
    )
    val composerDirectorySource = remember(directoryHost, usageViewModel, providerDirectory) {
        directoryHost?.let { host ->
            com.agentflow.mobile.ui.components.ComposerDirectorySource(
                hostId = host.id,
                baseUrl = host.baseUrl,
                pairedAt = host.pairedAtEpochMs,
                cached = { target, skills, provider ->
                    usageViewModel.cachedComposerDirectoryItems(host, target, skills, provider, providerDirectory)
                },
            ) { target, skills, provider ->
                usageViewModel.composerDirectoryItems(host, target, skills, provider, providerDirectory)
            }
        }
    }
    val showShellReconnectNotice = homeState.authExpired && currentKey !in setOf(
        AppDestination.Pairing,
        AppDestination.Home,
        AppDestination.Approvals,
        AppDestination.Bots,
        AppDestination.Usage,
    ) && currentKey !is AppDestination.ProjectSession &&
        currentKey !is AppDestination.BotThread &&
        currentKey !is AppDestination.RoomThread &&
        currentKey !is AppDestination.Approval &&
        currentKey !is AppDestination.Projects
    val currentConversationKey = when (val key = currentKey) {
        is AppDestination.ProjectSession -> "session:${key.sessionId}"
        is AppDestination.BotThread -> "bot:${key.botId}"
        is AppDestination.RoomThread -> "room:${key.roomId}"
        else -> null
    }
    val pinAllowed = allowEdit && !homeState.authExpired && !homeState.isHostOffline
    val toggleSessionPin: (ProjectSessionSummary, Boolean) -> Unit = { target, pinned ->
        val host = homeState.activeHost
        val hostKey = host?.let(::pinHostKey)
        val latestTarget = currentSnapshot?.let { snap ->
            snap.projects.asSequence().flatMap { it.sessions.asSequence() }
                .firstOrNull { it.sessionId == target.sessionId }
                ?: snap.projectlessSessions.firstOrNull { it.sessionId == target.sessionId }
        } ?: target
        if (host != null && hostKey != null && pinAllowed && isPinEligible(latestTarget)) {
            workspace.pinCoordinator.toggle(
                scope = workspace.mutationScope,
                hostKey = hostKey,
                target = latestTarget,
                pinned = pinned,
                isCurrentHost = { currentActiveHostKey == hostKey },
                request = { requested -> workspace.setSessionPinned(host, latestTarget.sessionId, requested) },
                onApplyPin = { nextPinnedAt ->
                    homeViewModel.dispatch(
                        com.agentflow.mobile.domain.mvi.HomeUiIntent.SessionPinChanged(
                            sessionId = latestTarget.sessionId,
                            pinnedAt = nextPinnedAt,
                        ),
                    )
                    projectSessionViewModel.applySessionPinnedAt(latestTarget.sessionId, nextPinnedAt)
                },
                onRefresh = { homeViewModel.refresh() },
                onFailureMessage = {
                    snackbarHostState.showSnackbar("고정 상태를 바꾸지 못했어요. 다시 시도해 주세요.")
                },
            )
        }
    }
    val activeSessionId = (currentKey as? AppDestination.ProjectSession)?.sessionId
    val overviewHostKey = activeHost?.let(::pinHostKey)
    var pendingAgentPreviewTask by remember { mutableStateOf<com.agentflow.mobile.core.model.SessionAgentTarget.Task?>(null) }
    var pendingTeammateSheetTarget by remember { mutableStateOf<Pair<com.agentflow.mobile.core.model.SessionAgentTarget.Teammate, Int>?>(null) }
    var teammateSheetOpenNonce by remember { mutableStateOf(0) }
    fun sessionProjectNameOf(sessionId: String): String =
        snapshot?.projects.orEmpty()
            .firstOrNull { project -> project.sessions.any { it.sessionId == sessionId } }
            ?.name
            .orEmpty()
    var mirrorReturnOverviewTarget by remember { mutableStateOf<OverviewMirrorReturnTarget?>(null) }
    LaunchedEffect(overviewHostKey, activeSessionId, hostResourcesOffline) {
        val matchesCurrent = overviewHostKey != null &&
            activeSessionId != null &&
            mirrorReturnOverviewTarget == OverviewMirrorReturnTarget(overviewHostKey, activeSessionId)
        if (hostResourcesOffline || !matchesCurrent) {
            mirrorReturnOverviewTarget = null
        }
    }
    val openMirrorFromOverview: () -> Unit = {
        val reopenTarget = captureOverviewMirrorReturnTarget(
            sheetOpen = hostResourcesState.sheetOpen,
            hostKey = overviewHostKey,
            sessionId = activeSessionId,
            offline = hostResourcesOffline,
        )
        hostResourcesViewModel.closeSheet()
        mirrorReturnOverviewTarget = reopenTarget
        liveSurfaceViewModel.openOverlay()
    }
    val sessionSchedulesAvailable = snapshot?.sessionSchedulesAvailable == true
    val sessionsAgentsAvailable = snapshot?.sessionsAgentsAvailable == true
    LaunchedEffect(
        activeHost?.id,
        activeHost?.displayName,
        activeHost?.baseUrl,
        activeHost?.environmentId,
        activeHost?.scope,
        activeHost?.pairedAtEpochMs,
        activeSessionId,
        homeState.authExpired,
        hostResourcesOffline,
        sessionSchedulesAvailable,
        sessionsAgentsAvailable,
    ) {
        sessionOverviewViewModel.bindSession(
            host = activeHost?.takeUnless { homeState.authExpired },
            sessionId = activeSessionId,
            offline = hostResourcesOffline,
            revoked = homeState.authExpired,
            schedulesAvailable = sessionSchedulesAvailable,
            sessionsAgentsAvailable = sessionsAgentsAvailable,
        )
    }
    var overviewInitialSyncSkipped by remember(activeSessionId) { mutableStateOf(true) }
    LaunchedEffect(
        activeSessionId,
        projectSessionState.messages.size,
        projectSessionState.session?.updatedAt,
        hostResourcesOffline,
    ) {
        if (overviewInitialSyncSkipped) {
            overviewInitialSyncSkipped = false
            return@LaunchedEffect
        }
        if (activeSessionId != null &&
            sessionOverviewState.sessionId == activeSessionId &&
            !hostResourcesOffline
        ) {
            sessionOverviewViewModel.refresh()
        }
    }
    val activeLiveSurfaceDeviceName = if (
        activeSessionId != null &&
        liveSurfaceSummary.available &&
        liveSurfaceSummary.sessionId == activeSessionId
    ) {
        liveSurfaceSummary.activeDeviceName
    } else {
        null
    }
    val activeBackgroundChecks = if (activeSessionId != null && projectSessionState.sessionId == activeSessionId) {
        projectSessionState.completionChecks
    } else {
        emptyList()
    }
    val backgroundWorkSummary = activeBackgroundChecks.lastOrNull()?.let { latestCheck ->
        when ((latestCheck.status ?: latestCheck.state)?.trim()?.lowercase()) {
            "passed", "ok", "succeeded", "completed" -> "점검 통과"
            "failed", "error" -> "점검 실패"
            "running", "pending", "in_progress" -> "점검 중"
            "stopped", "cancelled", "canceled" -> "중지됨"
            else -> "${activeBackgroundChecks.size}건"
        }
    }
    val overviewBindings = SessionOverviewBindings(
        sessionStatusLabel = projectSessionState.session
            ?.takeIf { activeSessionId != null && it.sessionId == activeSessionId }
            ?.statusLabelKo,
        data = sessionOverviewState.data.takeIf { activeSessionId != null && it.sessionId == activeSessionId }
            ?: com.agentflow.mobile.core.model.SessionOverviewData(),
        workItems = if (activeSessionId != null && projectSessionState.sessionId == activeSessionId) {
            projectSessionState.workItems.items
        } else {
            emptyList()
        },
        sessionAgentsAvailable = sessionsAgentsAvailable && sessionOverviewState.agents.available,
        sessionAgentsPage = sessionOverviewState.agents.page.takeIf {
            sessionsAgentsAvailable &&
                sessionOverviewState.agents.available &&
                activeSessionId != null &&
                sessionOverviewState.sessionId == activeSessionId
        },
        sessionAgentsLoadedCount = if (
            sessionsAgentsAvailable &&
            sessionOverviewState.agents.available &&
            activeSessionId != null &&
            sessionOverviewState.sessionId == activeSessionId
        ) {
            sessionOverviewState.agents.items.size
        } else {
            0
        },
        sessionAgentsLoading = sessionsAgentsAvailable &&
            sessionOverviewState.agents.available &&
            activeSessionId != null &&
            sessionOverviewState.sessionId == activeSessionId &&
            sessionOverviewState.agents.isLoading,
        sessionAgentsError = sessionOverviewState.agents.errorMessage.takeIf {
            sessionsAgentsAvailable &&
                sessionOverviewState.agents.available &&
                activeSessionId != null &&
                sessionOverviewState.sessionId == activeSessionId
        },
        backgroundWorkSummary = backgroundWorkSummary,
        liveSurfaceDeviceName = activeLiveSurfaceDeviceName,
        onSwitchHost = {
            hostResourcesViewModel.closeSheet()
            sessionOverviewViewModel.openHostSwitcher()
        },
        onOpenServerUrl = { rawUrl ->
            val safeUrl = com.agentflow.mobile.core.model.SessionOverviewFormatter.safeExternalUri(rawUrl)
            when {
                safeUrl == null -> hostResourcesViewModel.closeSheet()
                com.agentflow.mobile.core.model.SessionOverviewFormatter.isLoopbackHost(safeUrl) -> {
                    if (activeLiveSurfaceDeviceName != null) {
                        openMirrorFromOverview()
                    } else {
                        hostResourcesViewModel.closeSheet()
                        overviewScope.launch {
                            snackbarHostState.showAgentFlowSnackbar(
                                "실행 컴퓨터 내부 주소는 휴대폰에서 바로 열 수 없어요. 원격 실행 화면으로 확인해 주세요.",
                            )
                        }
                    }
                }
                else -> {
                    hostResourcesViewModel.closeSheet()
                    runCatching { overviewUriHandler.openUri(safeUrl) }
                }
            }
        },
        onOpenFlowDetail = {
            hostResourcesViewModel.closeSheet()
            sessionOverviewViewModel.openFlowSheet()
        },
        onOpenSchedules = if (activeSessionId != null && sessionSchedulesAvailable) {
            {
                hostResourcesViewModel.closeSheet()
                sessionOverviewViewModel.openSchedulesSheet()
            }
        } else {
            null
        },
        onOpenAgents = if (sessionsAgentsAvailable && sessionOverviewState.agents.available) {
            {
                hostResourcesViewModel.closeSheet()
                sessionOverviewViewModel.openAgentsSheet()
            }
        } else {
            null
        },
        onOpenArtifacts = {
            hostResourcesViewModel.closeSheet()
            sessionOverviewViewModel.openArtifactsSheet()
        },
        onOpenWorkItems = {
            hostResourcesViewModel.closeSheet()
            sessionOverviewViewModel.openTodoSheet()
        },
        onOpenDiff = {
            hostResourcesViewModel.closeSheet()
            val matchedEvidence = activeSessionId?.let { sid ->
                snapshot?.evidence?.firstOrNull { it.sessionId == sid }
            }
            if (matchedEvidence != null) {
                push(AppDestination.EvidenceDetail(matchedEvidence.runId))
            } else {
                push(AppDestination.Projects(ProjectStart.CHANGES))
            }
        },
        onOpenGithub = {
            hostResourcesViewModel.closeSheet()
            sessionOverviewViewModel.openGithubSheet()
        },
        onOpenLiveSurface = activeLiveSurfaceDeviceName?.let { openMirrorFromOverview },
    )
    LaunchedEffect(
        activeHost?.id,
        activeHost?.baseUrl,
        activeHost?.pairedAtEpochMs,
        homeState.isHostOffline,
        homeState.connectionLost,
        homeState.authExpired,
    ) {
        if (activeHost != null && !homeState.isHostOffline && !homeState.connectionLost && !homeState.authExpired) {
            updatesViewModel.load(refresh = false)
            usageViewModel.load()
        }
    }
    val hostUpdateStatus = hostUpdatesState.overview.serverUpdate
    val hostUpdatesModeEnabled = hostUpdateStatus?.mode != com.agentflow.mobile.core.model.ServerUpdateMode.OFF &&
        hostUpdateStatus?.checkEnabled != false
    val hasHostCliUpdate = appReleaseUpdateState.alertsEnabled &&
        hostUpdatesModeEnabled &&
        activeHost != null &&
        !homeState.isHostOffline &&
        !homeState.connectionLost &&
        !homeState.authExpired &&
        hostUpdatesState.overview.providerCliTools.any {
            it.checkStatus == com.agentflow.mobile.core.model.CliUpdateCheckStatus.UPDATE_AVAILABLE &&
                !it.latestVersion.isNullOrBlank()
        }
    val hasConfirmedAppUpdate = !homeState.isHostOffline &&
        appReleaseUpdateState.shouldShowHomeNotice &&
        appReleaseUpdateState.availableRelease != null
    val updateNoticeLabel = when {
        hasConfirmedAppUpdate && hasHostCliUpdate -> "확인된 새 앱 · CLI 업데이트 있음"
        hasHostCliUpdate -> "확인된 새 CLI 업데이트 있음"
        hasConfirmedAppUpdate -> "확인된 새 버전 업데이트 있음"
        else -> null
    }
    val usageFooterState = remember(usageState, hostOnline) {
        val loadedUsage = (usageState as? com.agentflow.mobile.domain.mvi.Loadable.Loaded)?.value
        if (hostOnline && loadedUsage != null) {
            resolveNaraUsageFooterState(
                remainingPercents = loadedUsage.windows.map { it.remainingPercent },
                warnThresholdPercent = loadedUsage.warnRemainingPercent,
            )
        } else {
            NaraUsageFooterState(NaraUsageFooterKind.NORMAL, null)
        }
    }
    val showAdaptivePanes = currentKey != AppDestination.Pairing
    val hasTopNotice = showShellReconnectNotice || activeFailoverToast != null
    ShellScreen(
        state = shellUiState(
            currentKey,
            pendingConfirmCount,
            projectDetail = workspaceSnapshot != null && projectTabSelection.value != null,
            projectTarget = briefingState.selectedProjectId != null,
        ),
        onAction = { action ->
            if (action == ShellAction.SelectTab(TopLevelTab.HOME) &&
                briefingState.selectedProjectId != null && !briefingState.isSending
            ) {
                briefingViewModel.selectProjectTarget(null)
            }
            dispatch(action)
        },
        snackbarHostState = snackbarHostState,
        questionDockExpanded = questionDockExpanded,
        conversationKey = currentConversationKey,
        navPane = if (showAdaptivePanes) {
            { onCloseDrawer ->
                NaraResponsiveNavPane(
                    activeKey = currentKey,
                    pendingConfirmCount = pendingConfirmCount,
                    unreadCount = unread,
                    projects = snapshot?.projects.orEmpty(),
                    projectlessSessions = snapshot?.projectlessSessions.orEmpty(),
                    onSelectTab = { tab ->
                        if (tab == TopLevelTab.HOME && briefingState.selectedProjectId != null && !briefingState.isSending) {
                            briefingViewModel.selectProjectTarget(null)
                        }
                        selectTab(tab)
                    },
                    onOpenDestination = ::push,
                    onOpenSession = openSession,
                    onOpenUsage = {
                        push(AppDestination.Usage)
                    },
                    onCloseDrawer = onCloseDrawer,
                    onNewChat = {
                        push(AppDestination.Projects(ProjectStart.NEW_CHAT))
                    },
                    onAddProject = {
                        projectTabSelection.value = null
                        if (allowEdit && !homeState.isHostOffline && !homeState.authExpired) {
                            pendingOpenAddProject.value = true
                        }
                        selectTab(TopLevelTab.PROJECTS)
                    },
                    onToggleSessionPin = toggleSessionPin,
                    pinEnabled = pinAllowed,
                    updateNoticeLabel = updateNoticeLabel,
                    hasCliUpdate = hasHostCliUpdate,
                    usageFooterState = usageFooterState,
                )
            }
        } else {
            null
        },
        rightPane = if (showAdaptivePanes) {
            {
                HostResourcesSheetBody(
                    state = hostResourcesState,
                    currentProjectId = currentHostProjectId,
                    onHidePressure = hostResourcesViewModel::hidePressure,
                    onShowPressure = hostResourcesViewModel::showPressure,
                    executionHost = activeHost?.let(::executionHostLabel),
                    overview = overviewBindings,
                )
            }
        } else {
            null
        },
        topNotice = if (hasTopNotice) {
            {
                Column(
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
                    verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    if (showShellReconnectNotice) {
                        NaraReconnectionNote(
                            draftCleared = false,
                            onReconnect = { push(AppDestination.Pairing) },
                        )
                    }
                    activeFailoverToast?.let { toastEvent ->
                        FailoverToastBanner(
                            event = toastEvent,
                            providers = snapshot?.providers ?: ProviderDirectory(),
                            onOpenSettings = {
                                settingsViewModel.dismissFailoverToast()
                                push(AppDestination.Settings())
                            },
                            onDismiss = settingsViewModel::dismissFailoverToast,
                        )
                    }
                }
            }
        } else {
            null
        },
    ) { splitProjects ->
        Box(Modifier.fillMaxSize()) {
            androidx.compose.runtime.CompositionLocalProvider(
                LocalNaraMotionPaused provides homeState.isHostOffline,
                LocalTurnJumpBookmarkStore provides turnJumpBookmarkStore,
                com.agentflow.mobile.ui.components.LocalMobileMenu provides com.agentflow.mobile.ui.components.MobileMenuActions(
                    host = activeHost?.takeUnless { homeState.authExpired || homeState.connectionLost },
                    onUsage = {
                        push(AppDestination.Usage)
                    },
                    onScope = { push(AppDestination.Scope) },
                    onBots = { push(AppDestination.Bots) },
                    onSchedule = { push(AppDestination.Schedules) },
                    onOperations = { push(AppDestination.HealthStudio) },
                    onProjectTool = { push(AppDestination.Projects(it)) },
                    onSettingsTool = { push(AppDestination.Settings(it)) },
                    readLimits = usageViewModel::subscriptionLimits,
                    updateNoticeLabel = updateNoticeLabel,
                ),
                com.agentflow.mobile.ui.components.LocalComposerUsage provides activeHost?.let { host ->
                    com.agentflow.mobile.ui.components.ComposerUsageSource(
                        host.id,
                        host.baseUrl,
                        host.pairedAtEpochMs,
                        readChecks = { id -> usageViewModel.completionCheckUsage(host, id) },
                    ) { id ->
                        usageViewModel.sessionUsage(host, id)
                    }
                },
                com.agentflow.mobile.ui.components.LocalComposerDirectory provides composerDirectorySource,
                com.agentflow.mobile.ui.components.LocalFavoriteModels provides favoriteModels,
                com.agentflow.mobile.ui.components.LocalModelPreferences provides (snapshot?.modelPreferences ?: com.agentflow.mobile.core.model.ModelPreferences.EMPTY),
                com.agentflow.mobile.ui.components.LocalProviderDirectory provides (snapshot?.providers ?: ProviderDirectory()),
                com.agentflow.mobile.ui.components.LocalProviderDiscovery provides providerDiscovery,
                com.agentflow.mobile.ui.components.LocalProviderAccounts provides remember(accountFailoverState) {
                    com.agentflow.mobile.core.model.ProviderAccountDirectory(
                        accounts = accountFailoverState.slices
                            .flatMap { it.allAccounts }
                            .distinctBy { it.provider.wire.lowercase() to it.id }
                            .toImmutableList(),
                        isLoaded = !accountFailoverState.isLoading &&
                            accountFailoverState.errorMessage == null &&
                            accountFailoverState.slices.isNotEmpty(),
                    )
                },
                LocalSpeaker provides speaker,
            ) {
            NavDisplay(
                backStack = backStack,
                onBack = {
                    if (backStack.lastOrNull() == AppDestination.Pairing) {
                        closePairing()
                    } else {
                        pop()
                    }
                },
                modifier = Modifier.fillMaxSize(),
                entryProvider = entryProvider {
                entry<AppDestination.Home> {
                    DisposableEffect(lifecycle, briefingViewModel) {
                        val observer = LifecycleEventObserver { _, event ->
                            when (event) {
                                Lifecycle.Event.ON_START -> briefingViewModel.setVisible(true)
                                Lifecycle.Event.ON_STOP -> briefingViewModel.setVisible(false)
                                else -> Unit
                            }
                        }
                        briefingViewModel.setVisible(lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED))
                        lifecycle.addObserver(observer)
                        onDispose {
                            lifecycle.removeObserver(observer)
                            briefingViewModel.setVisible(false)
                        }
                    }
                    LaunchedEffect(activeHost, realtimeConnected, snapshot?.orchestratorSessionId) {
                        briefingViewModel.syncSession(
                            connected = realtimeConnected,
                            snapshotSessionId = snapshot?.orchestratorSessionId,
                        )
                    }
                    val activeProjects = snapshot?.projects.orEmpty()
                    LaunchedEffect(activeProjects) {
                        briefingViewModel.syncAvailableProjects(activeProjects)
                    }
                    LaunchedEffect(briefingState.connectionLost) {
                        if (!briefingState.connectionLost && homeState.isHostOffline) {
                            homeViewModel.refresh()
                        }
                    }
                    Column(modifier = Modifier.fillMaxSize()) {
                        BriefingScreen(
                            home = homeState,
                            state = briefingState,
                            unreadCount = unread,
                            pendingConfirmCount = pendingConfirmCount,
                            estopActive = snapshot?.estop?.active == true,
                            nowMs = nowMs,
                            onEdit = { text ->
                                if (text.isNotEmpty()) engageHome()
                                briefingViewModel.edit(text)
                            },
                            onSend = { sid ->
                                engageHome()
                                briefingViewModel.send(
                                    sid,
                                    activeProjects,
                                    homeState.activeHost,
                                    snapshot?.providers ?: ProviderDirectory(),
                                    compactLockNotice = resolveProjectSessionComposerLockReason(
                                        scope = MobileScope.MOBILE_STANDARD.wire,
                                        estopActive = snapshot?.estop?.active == true,
                                        hostMode = effectiveHostStatus?.mode
                                            ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                                        authExpired = homeState.authExpired,
                                        isOffline = homeState.isHostOffline,
                                    )?.let(::projectSessionLockNoticeText),
                                )
                            },
                            onRetry = {
                                homeViewModel.reconnect()
                                briefingViewModel.refresh()
                            },
                            onOpenSettings = { push(AppDestination.Settings()) },
                            onOpenNotifications = { push(AppDestination.Notifications) },
                            onOpenHalt = { push(AppDestination.GlobalHalt) },
                            onOpenPairing = { push(AppDestination.Pairing) },
                            onOpenApprovals = { selectTab(TopLevelTab.APPROVALS) },
                            hostStatus = effectiveHostStatus,
                            activeScope = actionScope,
                            isResumingHost = qaState.isResumingHost,
                            pendingQaCount = qaState.pendingApprovalCount,
                            onResumeHost = qaViewModel::resumeHost,
                            onOpenHostDetail = { push(AppDestination.HostModeDetail) },
                            onOpenQaList = {
                                qaViewModel.loadRequests()
                                push(AppDestination.QaList)
                            },
                            onOpenProjects = { selectTab(TopLevelTab.PROJECTS) },
                            onOpenSearch = { push(AppDestination.Search()) },
                            showFollowUps = prefs.followUps,
                            onOpenBots = { push(AppDestination.Bots) },
                            onSelectBot = { botId -> push(AppDestination.BotThread(botId)) },
                            onOpenBotCatalog = {
                                botCatalogViewModel.load()
                                push(AppDestination.BotCatalog)
                            },
                            lastReadEpochMs = lastRead,
                            onLoadModels = briefingViewModel::loadModels,
                            onRecentSessionLogin = briefingViewModel::recentSessionLogin,
                            onReadMaterial = briefingViewModel::recentProjectMaterial,
                            onReadMaterialResult = briefingViewModel::recentProjectMaterialResult,
                            onCachedMaterial = briefingViewModel::cachedProjectMaterial,
                            onOpenHostResources = if (hostResourcesState.offline) null else hostResourcesViewModel::openSheet,
                            onToggleSessionPin = toggleSessionPin,
                            pinEnabled = pinAllowed,
                            onSelectModel = briefingViewModel::selectModel,
                            onRefreshModels = refreshModels,
                            projects = activeProjects,
                            onSelectProjectTarget = { targetId ->
                                engageHome()
                                briefingViewModel.selectProjectTarget(targetId)
                            },
                            onConfirmProjectCandidate = briefingViewModel::confirmProjectCandidate,
                            onDismissProjectRequestCard = briefingViewModel::dismissProjectRequestCard,
                            onAddAttachment = { attachment ->
                                engageHome()
                                briefingViewModel.addAttachment(attachment)
                            },
                            onRemoveAttachment = briefingViewModel::removeAttachment,
                            onAttachmentError = briefingViewModel::reportAttachmentError,
                            onApplyStarter = { prompt, mode ->
                                engageHome()
                                briefingViewModel.applyStarter(prompt, mode)
                            },
                            onUndoStarter = briefingViewModel::undoStarter,
                            onDismissUndo = briefingViewModel::dismissUndo,
                            onChoiceSelected = { choice ->
                                briefingViewModel.submitChoice(snapshot?.orchestratorSessionId, choice)
                            },
                            onOpenProjectSession = { _, projectName, targetSessionId ->
                                push(
                                    AppDestination.ProjectSession(
                                        sessionId = targetSessionId,
                                        projectName = projectName,
                                    ),
                                )
                            },
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
                entry<AppDestination.Approvals> {
                    LaunchedEffect(activeHost?.id, realtimeConnected) {
                        if (realtimeConnected) homeViewModel.refresh()
                    }
                    val globalToolApprovalsOnline = realtimeConnected && !homeState.isHostOffline && !homeState.authExpired
                    LaunchedEffect(activeHost, globalToolApprovalsOnline, snapshot?.generatedAt) {
                        if (globalToolApprovalsOnline && activeHost != null) {
                            sessionParityViewModel.refreshGlobalToolApprovals(activeHost)
                        } else if (activeHost == null || homeState.authExpired || homeState.isHostOffline) {
                            sessionParityViewModel.refreshGlobalToolApprovals(null)
                        }
                    }
                    var approvalsDrawerOpen by remember { mutableStateOf(false) }
                    if (approvalsDrawerOpen) {
                        MobileQuickMenuSheet(
                            initiallyRecent = true,
                            projects = snapshot?.projects.orEmpty(),
                            projectlessSessions = snapshot?.projectlessSessions.orEmpty(),
                            onSearch = { approvalsDrawerOpen = false; push(AppDestination.Search()) },
                            onSession = { project, session -> approvalsDrawerOpen = false; openSession(session.sessionId, project.name) },
                            onOpenApprovals = { approvalsDrawerOpen = false },
                            bots = snapshot?.bots.orEmpty(),
                            onSelectBot = { botId -> approvalsDrawerOpen = false; push(AppDestination.BotThread(botId)) },
                            onOpenBots = { approvalsDrawerOpen = false; push(AppDestination.Bots) },
                            onOpenBotCatalog = {
                                approvalsDrawerOpen = false
                                botCatalogViewModel.load()
                                push(AppDestination.BotCatalog)
                            },
                            onSelect = { id ->
                                approvalsDrawerOpen = false
                                briefingViewModel.selectProjectTarget(id)
                                selectTab(TopLevelTab.HOME)
                            },
                            disabled = briefingState.isSending,
                            unreadCount = unread,
                            pendingQaCount = qaState.pendingApprovalCount,
                            estopActive = snapshot?.estop?.active == true,
                            onDismiss = { approvalsDrawerOpen = false },
                            onOpenProjects = { approvalsDrawerOpen = false; selectTab(TopLevelTab.PROJECTS) },
                            onOpenQaList = { approvalsDrawerOpen = false; qaViewModel.loadRequests(); push(AppDestination.QaList) },
                            onOpenNotifications = { approvalsDrawerOpen = false; push(AppDestination.Notifications) },
                            onOpenHalt = { approvalsDrawerOpen = false; push(AppDestination.GlobalHalt) },
                            onOpenSettings = { approvalsDrawerOpen = false; push(AppDestination.Settings()) },
                            onOpenPairing = { approvalsDrawerOpen = false; push(AppDestination.Pairing) },
                            onToggleSessionPin = toggleSessionPin,
                            pinEnabled = pinAllowed,
                            pendingConfirmCount = pendingConfirmCount,
                            notifications = snapshot?.notifications.orEmpty(),
                            lastReadEpochMs = lastRead,
                        )
                    }
                    BoardScreen(
                        state = homeState,
                        unreadCount = unread,
                        estopActive = snapshot?.estop?.active == true,
                        nowMs = nowMs,
                        onSelectFilter = homeViewModel::selectFilter,
                        onOpenSettings = { push(AppDestination.Settings()) },
                        onOpenNotifications = { push(AppDestination.Notifications) },
                        onOpenHalt = { push(AppDestination.GlobalHalt) },
                        onOpenDrawer = { approvalsDrawerOpen = true },
                        onOpenCard = { card ->
                            when {
                                card.approvalId != null -> push(AppDestination.Approval(card.approvalId!!))
                                card.runId != null -> push(AppDestination.EvidenceDetail(card.runId!!))
                                card.sessionId != null -> {
                                    val projectName = snapshot?.projects.orEmpty().firstOrNull { project ->
                                        project.projectId == card.projectId ||
                                            project.sessions.any { it.sessionId == card.sessionId }
                                    }?.name.orEmpty()
                                    openSession(card.sessionId!!, projectName)
                                }
                                card.id.startsWith("inbox:") -> push(AppDestination.Notifications)
                            }
                        },
                        onRetry = if (homeState.isHostOffline) homeViewModel::reconnect else homeViewModel::refresh,
                        onOpenPairing = { push(AppDestination.Pairing) },
                        hostStatus = effectiveHostStatus,
                        activeScope = actionScope,
                        isResumingHost = qaState.isResumingHost,
                        pendingQaCount = qaState.pendingApprovalCount,
                        pendingToolApprovalCount = if (globalToolApprovalsOnline) sessionParityState.globalToolApprovals.size else 0,
                        toolApprovalsSlot = {
                            GlobalToolApprovalsSection(
                                approvals = sessionParityState.globalToolApprovals,
                                loading = sessionParityState.loadingGlobalApprovals,
                                busyIds = sessionParityState.busyGlobalApprovalIds,
                                scope = actionScope,
                                nowMs = nowMs,
                                errorMessage = sessionParityState.globalApprovalsError,
                                noticeMessage = sessionParityState.globalApprovalNotice,
                                offline = homeState.isHostOffline,
                                authExpired = homeState.authExpired,
                                onRefresh = { sessionParityViewModel.refreshGlobalToolApprovals(activeHost) },
                                onDecide = { approval, decision ->
                                    sessionParityViewModel.decideGlobalToolApproval(
                                        host = activeHost,
                                        approval = approval,
                                        decision = decision,
                                        onSettled = homeViewModel::refresh,
                                    )
                                },
                                onOpenSession = { targetSessionId ->
                                    openSession(targetSessionId, "")
                                },
                            )
                        },
                        onResumeHost = qaViewModel::resumeHost,
                        onOpenHostDetail = { push(AppDestination.HostModeDetail) },
                        onOpenQaList = {
                            qaViewModel.loadRequests()
                            push(AppDestination.QaList)
                        },
                    )
                }
                entry<AppDestination.Search> { route ->
                    if (activeHost != null && snapshot != null && realtimeConnected) {
                        key(activeHost.id) {
                            TranscriptSearchScreen(
                                host = activeHost,
                                projects = snapshot.projects,
                                workspace = workspace,
                                onBack = ::pop,
                                onSession = openSession,
                                initialQuery = route.initialQuery,
                                projectlessSessions = snapshot.projectlessSessions,
                                notifications = snapshot.notifications,
                                approvals = snapshot.approvals,
                                lastReadEpochMs = lastRead,
                                nowMs = nowMs,
                            ) { id, name, item ->
                                push(AppDestination.ProjectSession(id, name, item))
                            }
                        }
                    } else {
                        androidx.compose.foundation.layout.Column {
                            TextButton(::pop) { Text("뒤로") }
                            if (!realtimeConnected && !homeState.authExpired) {
                                TextButton({ push(AppDestination.Pairing) }) { Text("기기 연결") }
                            } else if (realtimeConnected) {
                                TextButton(homeViewModel::refresh) { Text("목록 새로 고침") }
                            }
                        }
                    }
                }
                entry<AppDestination.Projects> { route ->
                    LaunchedEffect(activeHost, realtimeConnected) {
                        if (realtimeConnected) sessionRecoveryViewModel.load() else sessionRecoveryViewModel.clear()
                    }
                    val evidence: @Composable ((() -> Unit)?) -> Unit = { onOpenDrawer ->
                    EvidenceListScreen(
                        title = route.start.title,
                        targets = snapshot?.evidence.orEmpty(),
                        connected = connected,
                        authExpired = homeState.authExpired,
                        errorMessage = if (snapshot == null || homeState.authExpired) homeState.errorMessage else null,
                        onRetry = homeViewModel::refresh,
                        onOpenPairing = { push(AppDestination.Pairing) },
                        onOpen = { push(AppDestination.EvidenceDetail(it.runId)) },
                        projects = snapshot?.projects.orEmpty(),
                        onOpenSession = { session, project ->
                            projectSessionViewModel.openSession(
                                sessionId = session.sessionId,
                                projectName = project.name,
                                cachedSession = session,
                                projectMode = project.projectMode,
                            )
                            push(AppDestination.ProjectSession(session.sessionId, project.name))
                        },
                        resumableSessions = recoveryState.sessions,
                        resumingSessionIds = recoveryState.resumingIds,
                        canResumeSessions = allowEdit,
                        onResumeSession = sessionRecoveryViewModel::resume,
                        onOpenDrawer = onOpenDrawer,
                    )
                    }
                    var hasOpenProjectForm by remember(activeHost?.id) { mutableStateOf(false) }
                    LaunchedEffect(realtimeConnected, hasOpenProjectForm, route.start) {
                        if (route.start == ProjectStart.LIST && !realtimeConnected && !hasOpenProjectForm) {
                            projectTabSelection.value = null
                        }
                    }
                    val workspaceDisplaySnapshot = workspaceSnapshot ?: snapshot?.takeIf {
                        activeHost != null && homeState.authExpired && hasOpenProjectForm
                    }
                    if (route.start == ProjectStart.CHANGES || activeHost == null || workspaceDisplaySnapshot == null) {
                        if (route.start == ProjectStart.LIST) {
                            var offlineDrawerOpen by remember { mutableStateOf(false) }
                            if (offlineDrawerOpen) {
                                MobileQuickMenuSheet(
                                    initiallyRecent = true,
                                    projects = snapshot?.projects.orEmpty(),
                                    projectlessSessions = snapshot?.projectlessSessions.orEmpty(),
                                    onSearch = { offlineDrawerOpen = false; push(AppDestination.Search()) },
                                    onSession = { project, session -> offlineDrawerOpen = false; openSession(session.sessionId, project.name) },
                                    onOpenApprovals = { offlineDrawerOpen = false; selectTab(TopLevelTab.APPROVALS) },
                                    bots = snapshot?.bots.orEmpty(),
                                    onSelectBot = { botId -> offlineDrawerOpen = false; push(AppDestination.BotThread(botId)) },
                                    onOpenBots = { offlineDrawerOpen = false; push(AppDestination.Bots) },
                                    onOpenBotCatalog = {
                                        offlineDrawerOpen = false
                                        botCatalogViewModel.load()
                                        push(AppDestination.BotCatalog)
                                    },
                                    onSelect = { id ->
                                        offlineDrawerOpen = false
                                        briefingViewModel.selectProjectTarget(id)
                                        selectTab(TopLevelTab.HOME)
                                    },
                                    disabled = briefingState.isSending,
                                    unreadCount = unread,
                                    pendingConfirmCount = pendingConfirmCount,
                                    pendingQaCount = qaState.pendingApprovalCount,
                                    estopActive = snapshot?.estop?.active == true,
                                    onDismiss = { offlineDrawerOpen = false },
                                    onOpenProjects = { offlineDrawerOpen = false },
                                    onOpenQaList = { offlineDrawerOpen = false; qaViewModel.loadRequests(); push(AppDestination.QaList) },
                                    onOpenNotifications = { offlineDrawerOpen = false; push(AppDestination.Notifications) },
                                    onOpenHalt = { offlineDrawerOpen = false; push(AppDestination.GlobalHalt) },
                                    onOpenSettings = { offlineDrawerOpen = false; push(AppDestination.Settings()) },
                                    onOpenPairing = { offlineDrawerOpen = false; push(AppDestination.Pairing) },
                                    onToggleSessionPin = toggleSessionPin,
                                    pinEnabled = pinAllowed,
                                    notifications = snapshot?.notifications.orEmpty(),
                                    lastReadEpochMs = lastRead,
                                )
                            }
                            evidence { offlineDrawerOpen = true }
                        } else Column(Modifier.fillMaxSize()) {
                            BackHeader(onBack = ::pop)
                            Box(Modifier.weight(1f)) { evidence(null) }
                        }
                    } else key(activeHost.id) {
                        val selection = if (route.start == ProjectStart.LIST && route.projectId == null) projectTabSelection
                            else rememberSaveable(route.start, route.projectId) { mutableStateOf(route.projectId) }
                        var drawer by remember { mutableStateOf<ProjectDrawer?>(null) }
                        fun dismiss() { drawer = null }
                        drawer?.let {
                            MobileQuickMenuSheet(
                                initiallyRecent = true,
                                projects = workspaceDisplaySnapshot.projects,
                                projectlessSessions = workspaceDisplaySnapshot.projectlessSessions,
                                onSearch = { dismiss(); push(AppDestination.Search()) },
                                onSession = { project, session -> dismiss(); openSession(session.sessionId, project.name) },
                                onOpenApprovals = { dismiss(); selectTab(TopLevelTab.APPROVALS) },
                                bots = workspaceDisplaySnapshot.bots,
                                onSelectBot = { botId -> dismiss(); push(AppDestination.BotThread(botId)) },
                                onOpenBots = { dismiss(); push(AppDestination.Bots) },
                                onOpenBotCatalog = {
                                    dismiss()
                                    botCatalogViewModel.load()
                                    push(AppDestination.BotCatalog)
                                },
                                onSelect = { id ->
                                    dismiss()
                                    briefingViewModel.selectProjectTarget(id)
                                    selectTab(TopLevelTab.HOME)
                                },
                                disabled = briefingState.isSending,
                                unreadCount = unread,
                                pendingConfirmCount = pendingConfirmCount,
                                pendingQaCount = qaState.pendingApprovalCount,
                                estopActive = workspaceDisplaySnapshot.estop.active,
                                onDismiss = ::dismiss,
                                onOpenProjects = { dismiss(); selection.value = null },
                                onOpenQaList = { dismiss(); qaViewModel.loadRequests(); push(AppDestination.QaList) },
                                onOpenNotifications = { dismiss(); push(AppDestination.Notifications) },
                                onOpenHalt = { dismiss(); push(AppDestination.GlobalHalt) },
                                onOpenSettings = { dismiss(); push(AppDestination.Settings()) },
                                onOpenPairing = { dismiss(); push(AppDestination.Pairing) },
                                onToggleSessionPin = toggleSessionPin,
                                pinEnabled = pinAllowed,
                                notifications = workspaceDisplaySnapshot.notifications,
                                lastReadEpochMs = lastRead,
                            )
                        }
                        LaunchedEffect(activeHost) {
                            afParityViewModel.bind(activeHost)
                        }
                        WorkspaceScreen(
                            onOpenDrawer = { drawer = it },
                            start = route.start,
                            initialTab = if (route.openPermissionTab) ProjectTab.ENV else ProjectTab.OVERVIEW,
                            splitProjects = splitProjects,
                            selected = selection.value,
                            onSelectProject = { selection.value = it },
                            host = activeHost,
                            snapshot = workspaceDisplaySnapshot,
                            online = !homeState.isHostOffline && !homeState.authExpired,
                            isReconnecting = homeState.isReconnecting,
                            onRetryConnection = homeViewModel::reconnect,
                            scope = actionScope,
                            workspace = workspace,
                            onRefresh = homeViewModel::refresh,
                            onSearch = { push(AppDestination.Search()) },
                            onSearchWithQuery = { searchQuery -> push(AppDestination.Search(searchQuery)) },
                            onRequest = { id ->
                                briefingViewModel.selectProjectTarget(id)
                                selectTab(TopLevelTab.HOME)
                            },
                            onSession = openSession,
                            onSessionWithMode = openSessionWithMode,
                            onOpenArchivedSession = { archived, projectName ->
                                val archivedMode = snapshot?.projects.orEmpty()
                                    .firstOrNull { it.projectId == archived.projectId }
                                    ?.projectMode
                                projectSessionViewModel.openSession(
                                    sessionId = archived.sessionId,
                                    projectName = projectName,
                                    cachedSession = archived,
                                    projectMode = archivedMode,
                                )
                                push(AppDestination.ProjectSession(archived.sessionId, projectName))
                            },
                            onEvidence = { push(AppDestination.EvidenceDetail(it)) },
                            onModels = projectSessionViewModel::loadModels,
                            onBack = ::pop,
                            onAllWork = { push(AppDestination.Projects(ProjectStart.CHANGES)) },
                            selectedNewChatAccounts = if (allowEdit && accountFailoverState.allowConversationAccountSwitch) {
                                accountFailoverState.selectedNewChatAccounts
                            } else {
                                emptyMap()
                            },
                            onAddProjectAf = afParityViewModel::addProjectAwait,
                            onCreateEmptyProject = afParityViewModel::createEmptyProjectAwait,
                            onCreateEmptyProjectWithMode = { name, parentDir, mode ->
                                afParityViewModel.createEmptyProjectAwait(name, parentDir, mode)
                            },
                            lastReadEpochMs = lastRead,
                            authExpired = homeState.authExpired,
                            onReconnect = { push(AppDestination.Pairing) },
                            onFormVisibilityChange = { hasOpenProjectForm = it },
                            onToggleSessionPin = toggleSessionPin,
                            pendingQaCount = qaState.pendingApprovalCount,
                            onOpenQaList = {
                                qaViewModel.loadRequests()
                                push(AppDestination.QaList)
                            },
                            openAddProjectPending = pendingOpenAddProject.value,
                            onConsumeOpenAddProject = { pendingOpenAddProject.value = false },
                            onStartWithoutProject = {
                                briefingViewModel.selectProjectTarget(null)
                                selectTab(TopLevelTab.HOME)
                            },
                        )
                    }
                }
                entry<AppDestination.ProjectSession> { key ->
                    val cachedMatch = remember(snapshot?.projects, snapshot?.projectlessSessions, key.sessionId) {
                        snapshot?.projects.orEmpty().firstNotNullOfOrNull { project ->
                            project.sessions.firstOrNull { it.sessionId == key.sessionId }?.let { Triple(project.name, it, project.projectMode) }
                        } ?: snapshot?.projectlessSessions.orEmpty().firstOrNull { it.sessionId == key.sessionId }?.let { session ->
                            val label = if (session.role.equals("orchestrator", ignoreCase = true)) "총괄" else "일반"
                            Triple(label, session, null)
                        }
                    }
                    LaunchedEffect(key.sessionId, key.focusItemId) {
                        val current = projectSessionViewModel.state.value
                        val sameSession = current.sessionId == key.sessionId
                        val existingSession = current.session?.takeIf { sameSession }
                        val preservedMode = resolvePreservedProjectMode(
                            cachedMatchFound = cachedMatch != null,
                            cachedProjectMode = cachedMatch?.third,
                            sameSession = sameSession,
                            existingProjectMode = current.projectMode,
                        )
                        projectSessionViewModel.openSession(
                            sessionId = key.sessionId,
                            projectName = cachedMatch?.first ?: key.projectName,
                            cachedSession = cachedMatch?.second ?: existingSession,
                            focusItemId = key.focusItemId,
                            projectMode = preservedMode,
                        )
                    }
                    LaunchedEffect(key.sessionId, cachedMatch) {
                        if (cachedMatch != null && projectSessionViewModel.state.value.sessionId == key.sessionId) {
                            projectSessionViewModel.updateProjectMode(cachedMatch.third)
                        }
                    }
                    FollowSessionToolApprovals(
                        homeState.activeHost,
                        key.sessionId,
                        projectSessionState.takeIf { it.sessionId == key.sessionId }?.lastQuestionId,
                        projectSessionViewModel.toolApprovalChanges,
                        sessionParityViewModel,
                    )
                    FollowSecretRequests(
                        homeState.activeHost,
                        key.sessionId,
                        projectSessionViewModel.secretRequestChanges,
                        secretRequestViewModel,
                    )
                    val liveSurfaceState by liveSurfaceViewModel.state.collectAsStateWithLifecycle()
                    val liveSurfaceFrame by liveSurfaceViewModel.frameBytes.collectAsStateWithLifecycle()
                    val liveSurfaceClosed = projectSessionState.sessionId == key.sessionId &&
                        (projectSessionState.isDeleted || projectSessionState.session?.isArchived == true)
                    val liveSurfaceCapabilities = snapshot?.liveSurfaceCapabilities.takeUnless { liveSurfaceClosed }
                        ?: com.agentflow.mobile.core.model.LiveSurfaceCapabilities()
                    val liveSurfaceAvailable = liveSurfaceCapabilities.surfaceAvailable
                    val liveSurfaceHostKey = homeState.activeHost
                        ?.let { "${it.id}|${it.baseUrl}|${it.pairedAtEpochMs}" }.orEmpty()
                    var liveSurfaceInitialSyncSkipped by remember(key.sessionId) { mutableStateOf(true) }
                    LaunchedEffect(key.sessionId, liveSurfaceCapabilities, allowEdit, liveSurfaceHostKey) {
                        liveSurfaceViewModel.attachSession(
                            sessionId = key.sessionId,
                            capabilities = liveSurfaceCapabilities,
                            isReadOnly = !allowEdit,
                            hostKey = liveSurfaceHostKey,
                        )
                    }
                    LaunchedEffect(
                        key.sessionId,
                        liveSurfaceAvailable,
                        projectSessionState.messages.size,
                        projectSessionState.session?.updatedAt,
                    ) {
                        if (liveSurfaceInitialSyncSkipped) {
                            liveSurfaceInitialSyncSkipped = false
                            return@LaunchedEffect
                        }
                        if (liveSurfaceAvailable && liveSurfaceState.sessionId == key.sessionId) {
                            liveSurfaceViewModel.refreshSurfaces()
                        }
                    }
                    DisposableEffect(lifecycle, key.sessionId) {
                        val observer = LifecycleEventObserver { _, event ->
                            when (event) {
                                Lifecycle.Event.ON_START -> {
                                    projectSessionViewModel.setVisible(key.sessionId, true, key.focusItemId)
                                    liveSurfaceViewModel.onAppForegrounded()
                                    sessionOverviewViewModel.setForeground(true)
                                }
                                Lifecycle.Event.ON_STOP -> {
                                    projectSessionViewModel.setVisible(key.sessionId, false)
                                    liveSurfaceViewModel.onAppBackgrounded()
                                    sessionOverviewViewModel.setForeground(false)
                                }
                                else -> Unit
                            }
                        }
                        sessionOverviewViewModel.setForeground(lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED))
                        lifecycle.addObserver(observer)
                        onDispose {
                            lifecycle.removeObserver(observer)
                            projectSessionViewModel.closeSession(key.sessionId)
                            liveSurfaceViewModel.detachSession(key.sessionId)
                            if (mirrorReturnOverviewTarget?.sessionId == key.sessionId) {
                                mirrorReturnOverviewTarget = null
                            }
                        }
                    }
                    FollowNewSession(projectSessionState, key.sessionId, backStack) { homeViewModel.refresh() }
                    val sessionSynced = projectSessionState.sessionId == key.sessionId
                    val sessionOffline = homeState.isHostOffline ||
                        projectSessionState.isConnectionLost ||
                        (!homeState.authExpired && HomeBriefingHelpers.isConnectivityError(projectSessionState.errorMessage))
                    val sessionInaccessible = projectSessionState.errorMessage != null &&
                        com.agentflow.mobile.ui.screens.isInaccessibleSessionError(
                            projectSessionState.errorHttpStatus,
                            projectSessionState.errorCode,
                        )
                    LaunchedEffect(key.sessionId, sessionOffline, projectSessionState.isDeleted, sessionInaccessible) {
                        sessionOverviewViewModel.setSessionAccessible(
                            !(sessionOffline || projectSessionState.isDeleted || sessionInaccessible),
                        )
                    }
                    ReadFinishedAnswers(
                        screen = key.sessionId,
                        conversation = key.sessionId,
                        loaded = sessionSynced && !projectSessionState.isLoading,
                        loadEpoch = projectSessionState.historyEpoch,
                        stopped = projectSessionState.isInterrupting,
                        answers = projectAnswers(projectSessionState.messages),
                        prefs = prefs,
                        speaker = speaker,
                    )
                    val pmSessionProjectId = projectSessionState.session
                        ?.takeIf { sessionSynced && it.role.equals("pm", ignoreCase = true) }
                        ?.projectId
                        ?.takeIf { it.isNotBlank() }
                    val pmWorkTasksState by pmWorkTasksViewModel.state.collectAsStateWithLifecycle()
                    val workTasksParentSessionId = when {
                        pmSessionProjectId != null -> key.sessionId
                        sessionSynced && projectSessionState.session?.isWorkTask == true ->
                            projectSessionState.session?.parentSessionId?.takeIf { it.isNotBlank() }
                        pmWorkTasksState.viewingAttemptSessionId == key.sessionId ->
                            pmWorkTasksState.parentSessionId
                        else -> null
                    }
                    val workTasksProjectId = when {
                        pmSessionProjectId != null -> pmSessionProjectId
                        sessionSynced && projectSessionState.session?.isWorkTask == true ->
                            projectSessionState.session?.projectId?.takeIf { it.isNotBlank() }
                        pmWorkTasksState.viewingAttemptSessionId == key.sessionId ->
                            pmWorkTasksState.projectId
                        else -> null
                    }
                    val workTasksOnPm = pmSessionProjectId != null && workTasksParentSessionId == key.sessionId
                    val workTasksAvailable = snapshot?.pmWorkTasksAvailable == true
                    var showWorkTasksSheet by remember(key.sessionId) { mutableStateOf(false) }
                    var previewTaskId by remember(key.sessionId) { mutableStateOf<String?>(null) }
                    var openSubagentsSignal by remember(key.sessionId) { mutableStateOf(0) }
                    var openSubagentItemId by remember(key.sessionId) { mutableStateOf<String?>(null) }
                    LaunchedEffect(pendingAgentPreviewTask, key.sessionId, workTasksParentSessionId) {
                        val pending = pendingAgentPreviewTask ?: return@LaunchedEffect
                        if (key.sessionId == pending.sessionId || workTasksParentSessionId == pending.sessionId) {
                            previewTaskId = pending.taskId
                            pendingAgentPreviewTask = null
                        }
                    }
                    LaunchedEffect(previewTaskId, pmWorkTasksState.parentSessionId, workTasksParentSessionId) {
                        val targetTaskId = previewTaskId ?: return@LaunchedEffect
                        val parentSid = workTasksParentSessionId ?: return@LaunchedEffect
                        if (pmWorkTasksState.parentSessionId == parentSid && pmWorkTasksState.activeTaskId != targetTaskId) {
                            pmWorkTasksViewModel.openTask(targetTaskId)
                        }
                    }
                    LaunchedEffect(
                        pendingTeammateSheetTarget,
                        key.sessionId,
                        projectSessionState.sessionId,
                        projectSessionState.isLoading,
                        projectSessionState.subagents.items.size,
                    ) {
                        val pending = pendingTeammateSheetTarget ?: return@LaunchedEffect
                        val target = pending.first
                        if (target.sessionId == key.sessionId && projectSessionState.sessionId == key.sessionId) {
                            if (projectSessionState.subagents.items.isNotEmpty()) {
                                val byItemId = target.itemId
                                    ?.takeIf { it.isNotBlank() }
                                    ?.let { wanted ->
                                        projectSessionState.subagents.items.firstOrNull { it.itemId == wanted }
                                    }
                                val byThreadId = target.threadId
                                    ?.takeIf { it.isNotBlank() }
                                    ?.let { wanted ->
                                        projectSessionState.subagents.items.lastOrNull { it.childThreadId == wanted }
                                    }
                                openSubagentItemId = (byItemId ?: byThreadId)?.itemId
                                openSubagentsSignal += 1
                                pendingTeammateSheetTarget = null
                            } else if (!projectSessionState.isLoading) {
                                pendingTeammateSheetTarget = null
                            }
                        }
                    }
                    LaunchedEffect(
                        homeState.activeHost,
                        sessionSynced,
                        workTasksParentSessionId,
                        workTasksProjectId,
                        workTasksAvailable,
                        workTasksOnPm,
                        homeState.authExpired,
                    ) {
                        if (homeState.activeHost == null) {
                            pmWorkTasksViewModel.resetConnection()
                        } else if (homeState.authExpired) {
                            pmWorkTasksViewModel.clear()
                        } else if (workTasksParentSessionId != null && workTasksProjectId != null) {
                            pmWorkTasksViewModel.bind(
                                host = homeState.activeHost,
                                parentSessionId = workTasksParentSessionId,
                                projectId = workTasksProjectId,
                                available = workTasksAvailable,
                                onPmSession = workTasksOnPm,
                            )
                        } else if (sessionSynced) {
                            pmWorkTasksViewModel.clear()
                        }
                    }
                    LaunchedEffect(
                        key.sessionId,
                        pmWorkTasksState.tasks,
                        pmWorkTasksState.parentSessionId,
                        previewTaskId,
                        pendingAgentPreviewTask,
                    ) {
                        if (shouldSyncPmActiveSession(
                                boundParentSessionId = pmWorkTasksState.parentSessionId,
                                expectedParentSessionId = workTasksParentSessionId,
                                previewTaskId = previewTaskId,
                                pendingAgentPreviewTask = pendingAgentPreviewTask,
                            )
                        ) {
                            pmWorkTasksViewModel.syncActiveSession(key.sessionId)
                        }
                    }
                    LaunchedEffect(projectSessionState.workTasks, workTasksOnPm, workTasksParentSessionId) {
                        val seeded = projectSessionState.workTasks
                        if (workTasksOnPm && seeded != null && sessionSynced && workTasksAvailable) {
                            pmWorkTasksViewModel.seedSnapshot(seeded)
                        }
                    }
                    LaunchedEffect(settingsViewModel, homeState.activeHost, workTasksParentSessionId, workTasksAvailable, homeState.authExpired) {
                        if (workTasksParentSessionId != null && workTasksAvailable && homeState.activeHost != null && !homeState.authExpired) {
                            settingsViewModel.workTasksRefreshSignals.collect { event ->
                                pmWorkTasksViewModel.handleRealtimeUpdate(event)
                            }
                        }
                    }
                    var wasWorkTasksConnectionStale by remember(key.sessionId, workTasksParentSessionId) { mutableStateOf(false) }
                    val workTasksConnectionStaleNow = sessionOffline || homeState.authExpired
                    LaunchedEffect(workTasksConnectionStaleNow, workTasksParentSessionId, workTasksAvailable) {
                        if (workTasksConnectionStaleNow) {
                            wasWorkTasksConnectionStale = true
                            if (workTasksParentSessionId != null) {
                                pmWorkTasksViewModel.markConnectionStale()
                            }
                        } else if (wasWorkTasksConnectionStale) {
                            wasWorkTasksConnectionStale = false
                            if (workTasksParentSessionId != null && workTasksAvailable) {
                                pmWorkTasksViewModel.forceRefreshAfterReconnect()
                            }
                        }
                    }
                    LaunchedEffect(homeState.activeHost, key.sessionId, pmSessionProjectId, homeState.authExpired) {
                        if (pmSessionProjectId != null && homeState.activeHost != null && !homeState.authExpired) {
                            swarmPlanViewModel.bind(homeState.activeHost, pmSessionProjectId)
                        } else {
                            swarmPlanViewModel.clear()
                        }
                    }
                    LaunchedEffect(settingsViewModel, homeState.activeHost, pmSessionProjectId, homeState.authExpired) {
                        if (pmSessionProjectId != null && homeState.activeHost != null && !homeState.authExpired) {
                            settingsViewModel.swarmBatchRefreshSignals.collect { targetProjectId ->
                                if (targetProjectId.isEmpty() || targetProjectId == pmSessionProjectId) {
                                    swarmPlanViewModel.refresh()
                                }
                            }
                        }
                    }
                    DisposableEffect(lifecycle, key.sessionId, homeState.activeHost, pmSessionProjectId, homeState.authExpired) {
                        val swarmObserver = LifecycleEventObserver { _, event ->
                            if (event == Lifecycle.Event.ON_START &&
                                pmSessionProjectId != null &&
                                homeState.activeHost != null &&
                                !homeState.authExpired
                            ) {
                                swarmPlanViewModel.refresh()
                            }
                        }
                        lifecycle.addObserver(swarmObserver)
                        onDispose { lifecycle.removeObserver(swarmObserver) }
                    }
                    LaunchedEffect(projectSessionState.isConnectionLost) {
                        if (!projectSessionState.isConnectionLost && homeState.isHostOffline) {
                            homeViewModel.refresh()
                        }
                    }
                    val sessionArchived = projectSessionState.session?.isArchived == true
                    val sessionActionBlockedReason = when {
                        homeState.authExpired -> "기기 인증이 만료됐거나 해제됐어요. 다시 연결해 주세요."
                        sessionOffline -> "연결이 끊겨 지금은 바꿀 수 없어요."
                        snapshot?.estop?.active == true -> "전체 정지 중에는 바꿀 수 없어요."
                        sessionArchived -> "보관된 대화에서는 바꿀 수 없어요."
                        !allowEdit -> "보기만 권한에서는 바꿀 수 없어요."
                        !sessionSynced -> "대화 상태를 확인하고 있어요."
                        else -> null
                    }
                    val canMutateSession = allowEdit && sessionSynced && !sessionOffline &&
                        snapshot?.estop?.active != true && !sessionArchived
                    androidx.compose.runtime.CompositionLocalProvider(
                        LocalCompactionPolicyAction provides CompactionPolicyUiAction(
                            canEdit = canMutateSession,
                            blockedReason = sessionActionBlockedReason,
                            isSaving = sessionParityState.savingCompactionPolicy,
                            noticeMessage = sessionParityState.compactionPolicyNotice,
                            errorMessage = sessionParityState.compactionPolicyError,
                            revision = sessionParityState.compactionPolicyRevision,
                            onSave = { mode, thresholdPercent ->
                                sessionParityViewModel.saveCompactionPolicy(mode, thresholdPercent) {
                                    projectSessionViewModel.refresh()
                                }
                            },
                        ),
                    ) {
                        val sessionPermissionScope = homeState.hostPermissionScope(qaState.activeScope)
                        val modelPersistScope = rememberCoroutineScope()
                        val serviceTierCoordinator = remember(
                            key.sessionId,
                            activeHost?.id,
                            activeHost?.baseUrl,
                            activeHost?.pairedAtEpochMs,
                        ) {
                            ServiceTierSaveCoordinator()
                        }
                        val htmlPreviewEnabled = !homeState.authExpired &&
                            !sessionOffline &&
                            !sessionOverviewState.isOffline &&
                            !sessionOverviewState.isRevoked &&
                            sessionOverviewState.sessionId == key.sessionId
                        val htmlArtifactsByItem = remember(
                            htmlPreviewEnabled,
                            key.sessionId,
                            sessionOverviewState.data.artifacts,
                        ) {
                            if (htmlPreviewEnabled) {
                                com.agentflow.mobile.core.model.SessionHtmlArtifacts.groupByItemId(
                                    artifacts = sessionOverviewState.data.artifacts,
                                    sessionId = key.sessionId,
                                )
                            } else {
                                emptyMap()
                            }
                        }
                        val htmlPreviewScopeKey =
                            "${sessionOverviewState.hostKey.orEmpty()}|${sessionOverviewState.htmlPreviewEpoch}|${key.sessionId}"
                        val workTaskSessionLock = resolveWorkTaskSessionLock(
                            session = projectSessionState.session,
                            sessionSynced = sessionSynced,
                            state = pmWorkTasksState,
                            currentSessionId = key.sessionId,
                        )
                        val isPastAttemptView = workTaskSessionLock != WorkTaskSessionLock.NONE
                        val isConfirmedPastAttempt = workTaskSessionLock == WorkTaskSessionLock.PAST_ATTEMPT
                        val isUnverifiedWorkTask = workTaskSessionLock == WorkTaskSessionLock.UNVERIFIED
                        val currentTaskForView = if (workTasksParentSessionId != null && !workTasksOnPm) {
                            pmWorkTasksState.activeTask
                                ?: pmWorkTasksState.tasks.firstOrNull { it.sessionId == key.sessionId }
                        } else {
                            null
                        }
                        val hasWorkTasksError = workTasksParentSessionId != null &&
                            workTasksAvailable &&
                            pmWorkTasksState.parentSessionId == workTasksParentSessionId &&
                            pmWorkTasksState.snapshot == null &&
                            pmWorkTasksState.loadError != null
                        val hasWorkTasksPanel = workTasksParentSessionId != null &&
                            ((pmWorkTasksState.available && pmWorkTasksState.hasVisibleContent) || hasWorkTasksError)
                        val unblockProjectId = pmSessionProjectId ?: workTasksProjectId
                        val onWorkTaskUnblock: (com.agentflow.mobile.core.model.WorkTaskUnblockTarget) -> Unit = { target ->
                            when (target) {
                                com.agentflow.mobile.core.model.WorkTaskUnblockTarget.INBOX ->
                                    selectTab(TopLevelTab.APPROVALS)
                                com.agentflow.mobile.core.model.WorkTaskUnblockTarget.PROJECT_PERMISSION ->
                                    push(
                                        AppDestination.Projects(
                                            start = ProjectStart.MANAGE,
                                            projectId = unblockProjectId,
                                            openPermissionTab = unblockProjectId != null,
                                        ),
                                    )
                                com.agentflow.mobile.core.model.WorkTaskUnblockTarget.PERMISSION_LIMITS ->
                                    push(AppDestination.Settings(SettingsStart.ACCESS))
                            }
                        }
                        val effectiveHostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL
                        val estopActiveNow = snapshot?.estop?.active == true
                        val openWorkTask: (com.agentflow.mobile.core.model.WorkTaskItem) -> Unit = { task ->
                            val targetSession = task.sessionId?.takeIf { it.isNotBlank() }
                            if (targetSession != null) {
                                pmWorkTasksViewModel.openTask(task.id)
                                if (targetSession != key.sessionId) {
                                    openSession(targetSession, cachedMatch?.first ?: key.projectName)
                                }
                            } else {
                                pmWorkTasksViewModel.openTask(task.id)
                                previewTaskId = task.id
                            }
                        }
                        val goBackToPmParent: () -> Unit = {
                            val parentId = workTasksParentSessionId
                            if (!parentId.isNullOrBlank()) {
                                pmWorkTasksViewModel.clearActiveTask()
                                val prev = backStack.getOrNull(backStack.lastIndex - 1) as? AppDestination.ProjectSession
                                if (prev?.sessionId == parentId) {
                                    pop()
                                } else {
                                    openSession(parentId, cachedMatch?.first ?: key.projectName)
                                }
                            }
                        }
                        val workTaskDisabledReason = resolveWorkTaskActionDisabledReason(
                            writable = allowEdit && sessionSynced,
                            offline = sessionOffline,
                            authExpired = homeState.authExpired,
                            estopActive = estopActiveNow,
                            hostMode = effectiveHostMode,
                            isPastAttempt = isPastAttemptView,
                            isTaskArchived = sessionArchived,
                        )
                        val canMutateWorkTasksNow = allowEdit &&
                            sessionSynced &&
                            !sessionOffline &&
                            !homeState.authExpired &&
                            !estopActiveNow &&
                            effectiveHostMode == com.agentflow.mobile.core.model.HostMode.NORMAL &&
                            !isPastAttemptView &&
                            !sessionArchived
                        val onContinuePmTeamNow: () -> Unit = {
                            pmWorkTasksViewModel.continuePmTeam(
                                offline = sessionOffline,
                                estopActive = estopActiveNow,
                                hostMode = effectiveHostMode,
                                isSessionArchived = sessionArchived,
                                onContinued = {
                                    projectSessionViewModel.refresh()
                                    homeViewModel.refresh()
                                    swarmPlanViewModel.refresh()
                                },
                            )
                        }
                        val onResumeWorkTaskNow: (com.agentflow.mobile.core.model.WorkTaskItem) -> Unit = { task ->
                            pmWorkTasksViewModel.resumeTask(
                                taskId = task.id,
                                offline = sessionOffline,
                                estopActive = estopActiveNow,
                                hostMode = effectiveHostMode,
                                isSessionArchived = sessionArchived,
                                onMutated = swarmPlanViewModel::refresh,
                            )
                        }
                        val workTaskComposerPlaceholder = when {
                            isPastAttemptView -> null
                            currentTaskForView != null ->
                                "${com.agentflow.mobile.core.model.sanitizeWorkTaskEvidenceText(currentTaskForView.title)} 담당에게 메시지"
                            workTasksOnPm && pmWorkTasksState.tasks.isNotEmpty() -> "대표 PM에게 메시지"
                            else -> null
                        }
                        ProjectSessionScreen(
                            state = projectSessionState,
                            scope = if (sessionSynced) sessionPermissionScope else MobileScope.MOBILE_READONLY.wire,
                            estopActive = estopActiveNow,
                            hostMode = effectiveHostMode,
                            authExpired = homeState.authExpired,
                            isOffline = sessionOffline,
                            sessionSynced = sessionSynced,
                            focusItemId = key.focusItemId,
                            htmlArtifactsByItem = htmlArtifactsByItem,
                            htmlPreviewsByArtifactId = if (htmlPreviewEnabled) {
                                sessionOverviewState.htmlPreviewsByArtifactId
                            } else {
                                emptyMap()
                            },
                            htmlPreviewScopeKey = htmlPreviewScopeKey,
                            htmlPreviewEnabled = htmlPreviewEnabled,
                            composerPlaceholderOverride = workTaskComposerPlaceholder,
                            isPastAttemptReadOnly = isPastAttemptView,
                            composerLockNoticeOverride = when (workTaskSessionLock) {
                                WorkTaskSessionLock.UNVERIFIED -> "작업 상태를 확인하는 중이거나 확인할 수 없어 읽기 전용입니다."
                                WorkTaskSessionLock.PAST_ATTEMPT -> "지난 시도는 읽기 전용입니다. 새 말·답·멈춤·이어 가기는 할 수 없습니다."
                                WorkTaskSessionLock.NONE -> null
                            },
                            initialScrollPosition = if (workTasksParentSessionId != null) {
                                pmWorkTasksViewModel.scrollPositionFor(key.sessionId)
                            } else {
                                null
                            },
                            openSubagentsSignal = openSubagentsSignal,
                            openSubagentItemId = openSubagentItemId,
                            onScrollPositionChanged = if (workTasksParentSessionId != null) {
                                { index, offset ->
                                    pmWorkTasksViewModel.saveScrollPosition(key.sessionId, index, offset)
                                }
                            } else {
                                null
                            },
                            pmWorkTasksTopBarSlot = if (workTasksParentSessionId != null && !workTasksOnPm && (currentTaskForView != null || isPastAttemptView)) {
                                {
                                    val task = currentTaskForView
                                    val inFlight = task != null && task.id in pmWorkTasksState.inFlightTaskIds
                                    PmWorkTasksBackBar(
                                        task = task,
                                        isPastAttempt = isConfirmedPastAttempt,
                                        isUnverified = isUnverifiedWorkTask,
                                        newPmAnswerCount = pmWorkTasksState.newPmAnswerCount,
                                        canPause = task != null && !sessionArchived && canMutateWorkTask(
                                            writable = allowEdit && sessionSynced,
                                            offline = sessionOffline,
                                            authExpired = homeState.authExpired,
                                            estopActive = estopActiveNow,
                                            hostMode = effectiveHostMode,
                                            isPastAttempt = isPastAttemptView,
                                            inFlight = inFlight,
                                            taskFlag = task.canPause,
                                        ),
                                        canResume = task != null && !sessionArchived && canMutateWorkTask(
                                            writable = allowEdit && sessionSynced,
                                            offline = sessionOffline,
                                            authExpired = homeState.authExpired,
                                            estopActive = estopActiveNow,
                                            hostMode = effectiveHostMode,
                                            isPastAttempt = isPastAttemptView,
                                            inFlight = inFlight,
                                            taskFlag = task.canResume,
                                        ),
                                        isBusy = inFlight,
                                        onBackToPm = goBackToPmParent,
                                        onPause = {
                                            task?.let {
                                                pmWorkTasksViewModel.pauseTask(
                                                    taskId = it.id,
                                                    offline = sessionOffline,
                                                    estopActive = estopActiveNow,
                                                    hostMode = effectiveHostMode,
                                                    isSessionArchived = sessionArchived,
                                                    onMutated = swarmPlanViewModel::refresh,
                                                )
                                            }
                                        },
                                        onResume = {
                                            task?.let {
                                                pmWorkTasksViewModel.resumeTask(
                                                    taskId = it.id,
                                                    offline = sessionOffline,
                                                    estopActive = estopActiveNow,
                                                    hostMode = effectiveHostMode,
                                                    isSessionArchived = sessionArchived,
                                                    onMutated = swarmPlanViewModel::refresh,
                                                )
                                            }
                                        },
                                        continueDisabledReason = workTaskDisabledReason,
                                    )
                                }
                            } else {
                                null
                            },
                            pmWorkTasksHeaderCardSlot = if (currentTaskForView != null) {
                                {
                                    val activeDetail = pmWorkTasksState.activeDetail?.takeIf { it.task.id == currentTaskForView.id }
                                    val openReqId = activeDetail?.request?.id
                                    val isBusy = currentTaskForView.id in pmWorkTasksState.inFlightTaskIds ||
                                        (openReqId != null && openReqId in pmWorkTasksState.inFlightRequestIds)
                                    PmWorkTaskDetailHeaderCard(
                                        task = currentTaskForView,
                                        detail = activeDetail,
                                        isPastAttempt = isConfirmedPastAttempt,
                                        isUnverified = isUnverifiedWorkTask,
                                        disabledReason = workTaskDisabledReason ?: if (pmWorkTasksState.detailError != null || pmWorkTasksState.loadError != null) {
                                            "최신 작업 상세를 확인하지 못해 답할 수 없습니다."
                                        } else {
                                            null
                                        },
                                        isBusy = isBusy,
                                        actionError = pmWorkTasksState.actionError,
                                        actionNotice = pmWorkTasksState.actionNotice,
                                        selectedChoiceId = openReqId?.let { pmWorkTasksState.selectedChoiceByRequestId[it] },
                                        onSelectChoice = pmWorkTasksViewModel::selectChoice,
                                        onAnswer = { requestId, answer ->
                                            pmWorkTasksViewModel.answerRequest(
                                                taskSessionId = key.sessionId,
                                                requestId = requestId,
                                                answer = answer,
                                                offline = sessionOffline,
                                                estopActive = estopActiveNow,
                                                hostMode = effectiveHostMode,
                                                isSessionArchived = sessionArchived,
                                                onSettled = {
                                                    projectSessionViewModel.refresh()
                                                    swarmPlanViewModel.refresh()
                                                },
                                            )
                                        },
                                        onOpenPastAttempt = { attempt ->
                                            val attemptSid = attempt.sessionId?.takeIf { it.isNotBlank() } ?: return@PmWorkTaskDetailHeaderCard
                                            pmWorkTasksViewModel.openPastAttempt(currentTaskForView.id, attemptSid)
                                            openSession(attemptSid, cachedMatch?.first ?: key.projectName)
                                        },
                                        detailError = pmWorkTasksState.detailError,
                                        onRetryDetail = { pmWorkTasksViewModel.loadDetail(currentTaskForView.id) },
                                        onUnblock = onWorkTaskUnblock,
                                        connectionStale = sessionOffline ||
                                            homeState.authExpired ||
                                            pmWorkTasksState.detailRefreshPendingAfterReconnect,
                                        scopeMatches = sessionSynced &&
                                            pmWorkTasksState.parentSessionId == workTasksParentSessionId,
                                    )
                                }
                            } else {
                                null
                            },
                            pmWorkTasksRightRailSlot = if (hasWorkTasksPanel) {
                                {
                                    PmWorkTasksRightRail(
                                        state = pmWorkTasksState,
                                        activeSessionId = key.sessionId,
                                        onSelectFilter = pmWorkTasksViewModel::selectFilter,
                                        onOpenTask = openWorkTask,
                                        onRetry = pmWorkTasksViewModel::refresh,
                                        onUnblock = onWorkTaskUnblock,
                                        canContinueTeam = canMutateWorkTasksNow,
                                        continueTeamDisabledReason = workTaskDisabledReason,
                                        onContinueTeam = onContinuePmTeamNow,
                                        canMutateTasks = canMutateWorkTasksNow,
                                        taskActionDisabledReason = workTaskDisabledReason,
                                        onResumeTask = onResumeWorkTaskNow,
                                    )
                                }
                            } else {
                                null
                            },
                            pmWorkTasksAboveComposerSlot = if (hasWorkTasksPanel) {
                                {
                                    val pmSummaryNow = pmWorkTasksState.snapshot?.pm
                                    if (pmWorkTasksState.tasks.isEmpty() &&
                                        !hasWorkTasksError &&
                                        pmSummaryNow != null &&
                                        pmSummaryNow.hasTeamInfo
                                    ) {
                                        PmTeamSummaryStrip(
                                            team = pmSummaryNow.team,
                                            children = pmSummaryNow.children,
                                            isChildrenUnobserved = pmSummaryNow.isChildrenUnobserved,
                                            canContinueTeam = canMutateWorkTasksNow,
                                            isContinuingTeam = pmWorkTasksState.isContinuingPmTeam,
                                            continueDisabledReason = workTaskDisabledReason,
                                            continueError = pmWorkTasksState.pmTeamContinueError,
                                            onContinueTeam = onContinuePmTeamNow,
                                            modifier = Modifier.padding(
                                                horizontal = AgentFlowSpacing.s3u,
                                                vertical = AgentFlowSpacing.s1_5u,
                                            ),
                                        )
                                    } else {
                                        PmWorkTasksMobileTriggerLine(
                                            taskCount = pmWorkTasksState.tasks.size,
                                            onClick = { showWorkTasksSheet = true },
                                            loadFailed = hasWorkTasksError,
                                            pmSummary = pmSummaryNow,
                                        )
                                    }
                                }
                            } else {
                                null
                            },
                            onEditInput = projectSessionViewModel::editInput,
                            onAddAttachment = projectSessionViewModel::addAttachment,
                            onRemoveAttachment = projectSessionViewModel::removeAttachment,
                            onAttachmentError = projectSessionViewModel::reportAttachmentError,
                            onSendMessage = { projectSessionViewModel.sendMessage(providerDirectory) },
                            onChoiceSelected = projectSessionViewModel::submitChoice,
                            onInterrupt = { projectSessionViewModel.interruptTurn(key.sessionId) },
                            onLoadModels = projectSessionViewModel::loadModels,
                            onSelectModel = { selection ->
                                val prev = projectSessionViewModel.state.value
                                val transition = resolveServiceTierTransition(
                                    prevSelected = prev.selectedModel,
                                    prevSessionTier = prev.session?.serviceTier,
                                    nextSelection = selection,
                                )
                                val targetHost = activeHost
                                val handledByContextHandoff = projectSessionViewModel.selectModelOrContextHandoff(
                                    selection = selection,
                                    sessionsHandoffAvailable = snapshot?.sessionsHandoffAvailable == true,
                                    online = !sessionOffline && sessionSynced,
                                    authExpired = homeState.authExpired,
                                    scope = sessionPermissionScope,
                                    estopActive = snapshot?.estop?.active == true,
                                    providers = providerDirectory,
                                )
                                if (!handledByContextHandoff &&
                                    allowEdit &&
                                    targetHost != null &&
                                    transition.shouldPersist &&
                                    key.sessionId.isNotBlank()
                                ) {
                                    val targetSessionId = key.sessionId
                                    serviceTierCoordinator.submit(
                                        scope = modelPersistScope,
                                        nextTier = transition.nextTier,
                                        save = { tier ->
                                            workspace.apply(
                                                targetHost,
                                                com.agentflow.mobile.domain.repository.WorkspaceEdit.ServiceTier(targetSessionId, tier),
                                            )
                                        },
                                        onApplied = { tier ->
                                            projectSessionViewModel.applySessionServiceTier(targetSessionId, tier)
                                        },
                                    )
                                }
                            },
                            onRefreshModels = refreshModels,
                            onRetry = {
                                homeViewModel.refresh()
                                projectSessionViewModel.refresh()
                                secretRequestViewModel.refresh()
                                liveSurfaceViewModel.refreshSurfaces()
                                sessionOverviewViewModel.refresh()
                            },
                            onLoadEarlierTurns = projectSessionViewModel::loadEarlierTurns,
                            onBack = ::pop,
                            onReconnect = { push(AppDestination.Pairing) },
                            workItemsActions = projectSessionViewModel.workItemsActions,
                            starterActions = projectSessionViewModel.starterActions,
                            recallActions = projectSessionViewModel.recallActions,
                            subagentActions = projectSessionViewModel.subagentActions,
                            queueActions = projectSessionViewModel.queueActions,
                            onOpenExistingSession = openSession,
                            hostResourcesState = hostResourcesState,
                            currentProjectId = currentHostProjectId,
                            onOpenHostResourcesSheet = hostResourcesViewModel::openSheet,
                            showsCompletionChecks = snapshot?.completionChecksAvailable == true,
                            sideChatAvailable = snapshot?.sideChatAvailable == true,
                            providerSupportsReadOnly = snapshot?.providers?.entry(
                                projectSessionState.session?.provider ?: cachedMatch?.second?.provider,
                            )?.supportsReadOnly == true,
                            onOpenSideChat = { prefill ->
                                val allSessions = snapshot?.projects.orEmpty().flatMap { it.sessions }
                                projectSessionViewModel.syncSideChatHistory(allSessions)
                                projectSessionViewModel.openSideChat(prefill)
                            },
                            onSendQuestionFollowUp = { rawDraft, formattedPrompt ->
                                val allSessions = snapshot?.projects.orEmpty().flatMap { it.sessions }
                                projectSessionViewModel.syncSideChatHistory(allSessions)
                                projectSessionViewModel.sendQuestionFollowUp(rawDraft, formattedPrompt)
                            },
                            onCheckQuestionOutcome = if (sessionParityState.sessionId == key.sessionId) {
                                { requestId, messageId ->
                                    sessionParityViewModel.checkQuestionOutcome(
                                        requestId = requestId,
                                        loadSession = {
                                            projectSessionViewModel.fetchSessionForOutcomeCheck(
                                                sessionId = key.sessionId,
                                                focusItemId = messageId,
                                            ) { detail ->
                                                detail.messages.any { it.userQuestion?.requestId == requestId }
                                            }
                                        },
                                        onSettled = projectSessionViewModel::refresh,
                                    )
                                }
                            } else {
                                null
                            },
                            onCheckExpressQuestionOutcome = { messageId, source, onSettled ->
                                projectSessionViewModel.checkExpressQuestionOutcome(
                                    messageId = messageId,
                                    source = source,
                                    onSettled = onSettled,
                                )
                            },
                            onCloseSideChat = projectSessionViewModel::closeSideChat,
                            onInsertSideAnswer = projectSessionViewModel::insertSideAnswerIntoParent,
                            onEditSideChatDraft = projectSessionViewModel::editSideChatDraft,
                            onSelectSideChat = projectSessionViewModel::selectSideChat,
                            onNewSideChatQuestion = projectSessionViewModel::startNewSideChatQuestion,
                            onSendSideChat = projectSessionViewModel::sendSideChatQuestion,
                            followupsEnabled = prefs.followUps && (snapshot?.followupsEnabled ?: true),
                            followupsSendOnClick = snapshot?.followupsSendOnClick ?: false,
                            onSendFollowup = { projectSessionViewModel.sendFollowup(it, providerDirectory) },
                            onCancelModelHandoff = projectSessionViewModel::cancelModelHandoff,
                            onRetryModelHandoff = {
                                projectSessionViewModel.retryModelHandoff(
                                    sessionsHandoffAvailable = snapshot?.sessionsHandoffAvailable == true,
                                    online = !sessionOffline && sessionSynced,
                                    authExpired = homeState.authExpired,
                                    scope = sessionPermissionScope,
                                    estopActive = snapshot?.estop?.active == true,
                                )
                            },
                            hostName = activeHost?.displayName.orEmpty(),
                            lastReceivedAt = snapshot?.generatedAt,
                            compactAction = {
                                SessionCompactAction(
                                    enabled = canMutateSession && projectSessionState.session != null,
                                    blockedReason = sessionActionBlockedReason,
                                    isCompacting = projectSessionState.compaction.phase == com.agentflow.mobile.viewmodel.SessionCompactionPhase.BUSY,
                                    noticeMessage = null,
                                    errorMessage = null,
                                    showNotices = false,
                                    onCompact = {
                                        projectSessionViewModel.requestManualCompact(
                                            providers = providerDirectory,
                                            writable = canMutateSession,
                                        )
                                    },
                                )
                            },
                            compactActionNotices = {
                                SessionCompactNotices(
                                    enabled = canMutateSession && projectSessionState.session != null,
                                    blockedReason = sessionActionBlockedReason,
                                    noticeMessage = null,
                                    errorMessage = null,
                                )
                            },
                            onRetryCompact = {
                                if (canMutateSession && !sessionOffline && projectSessionState.session != null) {
                                    projectSessionViewModel.retryCompaction(
                                        providers = providerDirectory,
                                        writable = canMutateSession,
                                    )
                                }
                            },
                            swarmPlanSlot = if (
                                pmSessionProjectId != null &&
                                homeState.activeHost != null &&
                                swarmPlanState.hostId == homeState.activeHost?.id &&
                                swarmPlanState.projectId == pmSessionProjectId
                            ) {
                                {
                                    val activeWorkTasksForSwarm = if (workTasksParentSessionId != null && workTasksAvailable) {
                                        val sameWorkTasksContext = pmWorkTasksState.parentSessionId == workTasksParentSessionId &&
                                            pmWorkTasksState.projectId == pmSessionProjectId
                                        if (sameWorkTasksContext && (pmWorkTasksState.available || pmWorkTasksState.loadError != null)) {
                                            pmWorkTasksState
                                        } else {
                                            com.agentflow.mobile.viewmodel.PmWorkTasksUiState(
                                                hostId = homeState.activeHost?.id,
                                                projectId = pmSessionProjectId,
                                                parentSessionId = workTasksParentSessionId,
                                                available = true,
                                                isLoading = true,
                                            )
                                        }
                                    } else {
                                        null
                                    }
                                    SwarmPlanSection(
                                        state = swarmPlanState,
                                        canEdit = allowEdit && sessionSynced && !sessionArchived,
                                        authExpired = homeState.authExpired,
                                        isOffline = sessionOffline,
                                        estopActive = snapshot?.estop?.active == true,
                                        hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                                        actions = SwarmPlanActions(
                                            onRefresh = swarmPlanViewModel::refresh,
                                            onApprove = { batch, shown ->
                                                swarmPlanViewModel.approve(
                                                    batch = batch,
                                                    compositionsShown = shown,
                                                    onMutated = pmWorkTasksViewModel::refresh,
                                                )
                                            },
                                            onReject = { batch ->
                                                swarmPlanViewModel.reject(
                                                    batch = batch,
                                                    onMutated = pmWorkTasksViewModel::refresh,
                                                )
                                            },
                                            onRevise = { batch, baseOid, slices, onSuccess ->
                                                swarmPlanViewModel.revise(
                                                    batch = batch,
                                                    baseOid = baseOid,
                                                    slices = slices,
                                                    onSuccess = onSuccess,
                                                    onMutated = pmWorkTasksViewModel::refresh,
                                                )
                                            },
                                            onRetry = { batch, refs ->
                                                swarmPlanViewModel.retry(
                                                    batch = batch,
                                                    sliceRefs = refs,
                                                    sharedTasks = activeWorkTasksForSwarm?.takeIf { it.available }?.snapshot?.tasks,
                                                    onMutated = pmWorkTasksViewModel::refresh,
                                                )
                                            },
                                            onDismissBatchMessage = swarmPlanViewModel::dismissBatchMessage,
                                        ),
                                        onUnblock = onWorkTaskUnblock,
                                        workTasksState = activeWorkTasksForSwarm,
                                        onRefreshWorkTasks = if (activeWorkTasksForSwarm != null) {
                                            pmWorkTasksViewModel::refresh
                                        } else {
                                            null
                                        },
                                        onResumeWorkTask = if (activeWorkTasksForSwarm != null && !sessionArchived) {
                                            onResumeWorkTaskNow
                                        } else {
                                            null
                                        },
                                        isArchived = sessionArchived,
                                    )
                                }
                            } else {
                                null
                            },
                            toolApprovalsSlot = if (sessionParityState.sessionId == key.sessionId) {
                                {
                                    SessionToolApprovalsSection(
                                        state = sessionParityState,
                                        scope = actionScope,
                                        nowMs = nowMs,
                                        onRefresh = sessionParityViewModel::refreshToolApprovals,
                                        onDecide = { approval, decision ->
                                            sessionParityViewModel.decideToolApproval(approval, decision)
                                        },
                                        offline = sessionOffline,
                                        authExpired = homeState.authExpired,
                                    )
                                }
                            } else {
                                null
                            },
                            secretRequests = secretRequestsState.takeIf { it.sessionId == key.sessionId } ?: SecretRequestsUiState(),
                            secretRequestActions = secretRequestViewModel.actions,
                            onQuestionDockExpandedChanged = { questionDockExpanded = it },
                            onUpdateQuestionDockState = if (sessionParityState.sessionId == key.sessionId) {
                                sessionParityViewModel::updateQuestionDockState
                            } else {
                                null
                            },
                            onExpressQuestionSubmitted = if (sessionParityState.sessionId == key.sessionId) {
                                sessionParityViewModel::markExpressQuestionSubmitted
                            } else {
                                null
                            },
                            parityState = sessionParityState,
                            onAnswerQuestion = if (sessionParityState.sessionId == key.sessionId) {
                                { requestId, answers ->
                                    sessionParityViewModel.answerQuestion(requestId, answers, projectSessionViewModel::refresh)
                                }
                            } else {
                                null
                            },
                            onTellPm = if (sessionParityState.sessionId == key.sessionId) {
                                { projectId, sessionTitle, answerText ->
                                    sessionParityViewModel.tellPm(projectId, sessionTitle, answerText)
                                }
                            } else {
                                null
                            },
                            onExportSessionJson = if (sessionParityState.sessionId == key.sessionId) {
                                sessionParityViewModel::exportSessionJson
                            } else {
                                null
                            },
                            onDismissAnswerMenuNotice = sessionParityViewModel::clearAnswerMenuNotice,
                            liveSurfaceState = liveSurfaceState.takeIf { it.sessionId == key.sessionId && liveSurfaceAvailable },
                            onOpenLiveSurface = {
                                mirrorReturnOverviewTarget = null
                                liveSurfaceViewModel.openOverlay()
                            },
                            liveSurfaceToolSlot = if (
                                liveSurfaceState.sessionId == key.sessionId && liveSurfaceCapabilities.isReported
                            ) {
                                { dismiss ->
                                    com.agentflow.mobile.ui.components.MobileActionRow(
                                        label = "실행 화면",
                                        icon = com.agentflow.mobile.core.designsystem.icons.DsIcons.Device,
                                        hint = liveSurfaceState.surfaces.size.takeIf { it > 0 }?.let { "${it}개 열림" },
                                        modifier = Modifier.testTag("live-surface-tool"),
                                    ) {
                                        dismiss()
                                        mirrorReturnOverviewTarget = null
                                        liveSurfaceViewModel.openPicker()
                                    }
                                }
                            } else {
                                null
                            },
                            liveSurfaceOverlaySlot = if (
                                liveSurfaceState.sessionId == key.sessionId && liveSurfaceState.isOpen
                            ) {
                                {
                                    val captureScope = androidx.compose.runtime.rememberCoroutineScope()
                                    com.agentflow.mobile.ui.components.LiveSurfaceMirrorOverlay(
                                        state = liveSurfaceState,
                                        frameBytes = liveSurfaceFrame,
                                        onClose = {
                                            val shouldReopenOverview = shouldReopenOverviewAfterMirrorClose(
                                                savedTarget = mirrorReturnOverviewTarget,
                                                currentHostKey = overviewHostKey,
                                                currentSessionId = key.sessionId,
                                                offline = hostResourcesOffline,
                                                hostResourcesOffline = hostResourcesState.offline,
                                            )
                                            mirrorReturnOverviewTarget = null
                                            liveSurfaceViewModel.closeOverlay()
                                            if (shouldReopenOverview) {
                                                hostResourcesViewModel.openSheet()
                                            }
                                        },
                                        onSwitchSurface = liveSurfaceViewModel::switchSurface,
                                        onReconnect = liveSurfaceViewModel::reconnect,
                                        onClaimControl = liveSurfaceViewModel::claimControl,
                                        onReleaseControl = liveSurfaceViewModel::releaseControl,
                                        onTap = liveSurfaceViewModel::sendTap,
                                        onSwipe = liveSurfaceViewModel::sendSwipe,
                                        onRecents = liveSurfaceViewModel::openRecents,
                                        onKey = liveSurfaceViewModel::sendKey,
                                        onToggleTextInput = liveSurfaceViewModel::setTextInputOpen,
                                        onEditTextDraft = liveSurfaceViewModel::editTextDraft,
                                        onSubmitText = { composing -> liveSurfaceViewModel.submitTextInput(composing) },
                                        onCaptureScreenshot = {
                                            val bytes = liveSurfaceFrame
                                            val activeId = liveSurfaceState.activeSurfaceId ?: "screen"
                                            val isJpeg = liveSurfaceState.latestFrameHeader?.codec ==
                                                com.agentflow.mobile.core.model.LiveSurfaceFrameCodec.JPEG
                                            val extension = if (isJpeg) "jpg" else "png"
                                            val mimeType = if (isJpeg) "image/jpeg" else "image/png"
                                            val currentAttachments = projectSessionState.attachments
                                            val maxAttachments = com.agentflow.mobile.core.model.ChatAttachmentDraft.MAX_ATTACHMENTS
                                            val maxSingle = com.agentflow.mobile.core.model.ChatAttachmentDraft.MAX_SINGLE_BYTES
                                            val maxTotal = com.agentflow.mobile.core.model.ChatAttachmentDraft.MAX_TOTAL_BYTES
                                            when {
                                                bytes == null || bytes.isEmpty() ->
                                                    liveSurfaceViewModel.reportScreenshotResult(false, "첨부할 화면이 아직 없어요.")
                                                bytes.size.toLong() > maxSingle ->
                                                    liveSurfaceViewModel.reportScreenshotResult(false, "화면 크기가 8MB를 넘어 첨부할 수 없어요.")
                                                currentAttachments.size >= maxAttachments ->
                                                    liveSurfaceViewModel.reportScreenshotResult(false, "첨부 파일은 최대 ${maxAttachments}개까지 넣을 수 있어요.")
                                                currentAttachments.sumOf { it.sizeBytes } + bytes.size.toLong() > maxTotal ->
                                                    liveSurfaceViewModel.reportScreenshotResult(false, "전체 첨부 용량이 12MB를 넘어 넣을 수 없어요.")
                                                else -> captureScope.launch {
                                                    val encoded = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Default) {
                                                        android.util.Base64.encodeToString(bytes, android.util.Base64.NO_WRAP)
                                                    }
                                                    projectSessionViewModel.addAttachment(
                                                        com.agentflow.mobile.core.model.ChatAttachmentDraft(
                                                            id = "live-cap-${System.currentTimeMillis()}",
                                                            name = "live-surface-$activeId.$extension",
                                                            mimeType = mimeType,
                                                            dataBase64 = encoded,
                                                            sizeBytes = bytes.size.toLong(),
                                                        ),
                                                    )
                                                    liveSurfaceViewModel.reportScreenshotResult(true, "현재 화면을 대화 첨부에 넣었어요.")
                                                }
                                            }
                                        },
                                        onFrameRendered = liveSurfaceViewModel::acknowledgeFrame,
                                        onOpenKind = { liveSurfaceViewModel.openKind(it) },
                                        onOpenPicker = liveSurfaceViewModel::switchToPicker,
                                        onStopSurface = liveSurfaceViewModel::stopSurface,
                                        onShutdownDevice = liveSurfaceViewModel::shutdownDevice,
                                    )
                                    if (liveSurfaceCapabilities.isReported && liveSurfaceState.pickerOpen) {
                                        com.agentflow.mobile.ui.components.LiveSurfacePickerSheet(
                                            state = liveSurfaceState,
                                            onDismiss = liveSurfaceViewModel::closePicker,
                                            onOpenKind = liveSurfaceViewModel::openKind,
                                        )
                                    }
                                }
                            } else if (
                                liveSurfaceState.sessionId == key.sessionId &&
                                liveSurfaceCapabilities.isReported &&
                                liveSurfaceState.pickerOpen
                            ) {
                                {
                                    com.agentflow.mobile.ui.components.LiveSurfacePickerSheet(
                                        state = liveSurfaceState,
                                        onDismiss = liveSurfaceViewModel::closePicker,
                                        onOpenKind = liveSurfaceViewModel::openKind,
                                    )
                                }
                            } else {
                                null
                            },
                        )
                        if (showWorkTasksSheet && hasWorkTasksPanel) {
                            PmWorkTasksSheet(
                                state = pmWorkTasksState,
                                activeSessionId = key.sessionId,
                                onDismiss = { showWorkTasksSheet = false },
                                onSelectFilter = pmWorkTasksViewModel::selectFilter,
                                onOpenTask = openWorkTask,
                                onRetry = pmWorkTasksViewModel::refresh,
                                onUnblock = onWorkTaskUnblock,
                                canContinueTeam = canMutateWorkTasksNow,
                                continueTeamDisabledReason = workTaskDisabledReason,
                                onContinueTeam = onContinuePmTeamNow,
                                canMutateTasks = canMutateWorkTasksNow,
                                taskActionDisabledReason = workTaskDisabledReason,
                                onResumeTask = onResumeWorkTaskNow,
                            )
                        }
                        val previewTask = previewTaskId?.let { id ->
                            pmWorkTasksState.tasks.firstOrNull { it.id == id }
                                ?: pmWorkTasksState.activeDetail?.task?.takeIf { it.id == id }
                        }
                        if (previewTask != null) {
                            val previewDetail = pmWorkTasksState.activeDetail?.takeIf { it.task.id == previewTask.id }
                            com.agentflow.mobile.core.designsystem.components.nara.NaraSheet(
                                title = com.agentflow.mobile.core.model.sanitizeWorkTaskEvidenceText(previewTask.title),
                                sheetId = "pm-work-task-preview:${previewTask.id}",
                                onDismiss = {
                                    previewTaskId = null
                                    pmWorkTasksViewModel.clearActiveTask()
                                },
                            ) {
                                PmWorkTaskDetailHeaderCard(
                                    task = previewTask,
                                    detail = previewDetail,
                                    isPastAttempt = false,
                                    disabledReason = workTaskDisabledReason,
                                    isBusy = previewTask.id in pmWorkTasksState.inFlightTaskIds,
                                    actionError = pmWorkTasksState.actionError,
                                    actionNotice = pmWorkTasksState.actionNotice,
                                    selectedChoiceId = previewDetail?.request?.id?.let { pmWorkTasksState.selectedChoiceByRequestId[it] },
                                    onSelectChoice = pmWorkTasksViewModel::selectChoice,
                                    onAnswer = { _, _ -> },
                                    onOpenPastAttempt = { attempt ->
                                        val attemptSid = attempt.sessionId?.takeIf { it.isNotBlank() } ?: return@PmWorkTaskDetailHeaderCard
                                        previewTaskId = null
                                        pmWorkTasksViewModel.openPastAttempt(previewTask.id, attemptSid)
                                        openSession(attemptSid, cachedMatch?.first ?: key.projectName)
                                    },
                                    onUnblock = { target ->
                                        previewTaskId = null
                                        pmWorkTasksViewModel.clearActiveTask()
                                        onWorkTaskUnblock(target)
                                    },
                                    connectionStale = sessionOffline ||
                                        homeState.authExpired ||
                                        pmWorkTasksState.detailRefreshPendingAfterReconnect,
                                    scopeMatches = sessionSynced &&
                                        pmWorkTasksState.parentSessionId == workTasksParentSessionId,
                                )
                            }
                        }
                    }
                }
                entry<AppDestination.Bots> {
                    LaunchedEffect(connected) {
                        if (connected) sessionRecoveryViewModel.load() else sessionRecoveryViewModel.clear()
                    }
                    val threadBots = remember(snapshot?.bots, visibleApprovals, snapshot?.estop?.active) {
                        com.agentflow.mobile.data.mapper.DeskMappers.mapThreadBots(
                            snapshot?.bots.orEmpty(),
                            visibleApprovals,
                            snapshot?.estop?.active == true,
                        ).toImmutableList()
                    }
                    val rooms = remember(snapshot?.rooms) { snapshot?.rooms.orEmpty().toImmutableList() }
                    val canCreateRoom = allowEdit &&
                        snapshot?.estop?.active != true &&
                        (snapshot?.bots?.size ?: 0) >= 2
                    ThreadsScreen(
                        onBack = ::pop,
                        bots = threadBots,
                        rooms = rooms,
                        connected = connected,
                        authExpired = homeState.authExpired,
                        errorMessage = if (snapshot == null || homeState.authExpired) homeState.errorMessage else null,
                        onRetry = homeViewModel::refresh,
                        onOpenPairing = { push(AppDestination.Pairing) },
                        onOpenBot = { push(AppDestination.BotThread(it.botId)) },
                        onOpenCatalog = {
                            botCatalogViewModel.load()
                            push(AppDestination.BotCatalog)
                        },
                        onOpenSchedules = {
                            push(AppDestination.Schedules)
                        },
                        onOpenHealthStudio = {
                            push(AppDestination.HealthStudio)
                        },
                        onOpenRoom = { room ->
                            push(AppDestination.RoomThread(room.roomId))
                        },
                        onCreateRoomClick = {
                            if (!homeState.authExpired) showCreateRoomSheet = true
                        },
                        canCreateRoom = canCreateRoom,
                        resumableSessions = recoveryState.sessions,
                        resumingSessionIds = recoveryState.resumingIds,
                        canResumeSessions = allowEdit,
                        onResumeSession = sessionRecoveryViewModel::resume,
                    )
                }
                entry<AppDestination.RoomThread> { key ->
                    val cachedRoom = remember(snapshot?.rooms, key.roomId) {
                        snapshot?.rooms?.firstOrNull { it.roomId == key.roomId }
                    }
                    val installedBots = remember(snapshot?.bots) {
                        snapshot?.bots.orEmpty().toImmutableList()
                    }
                    if (activeHost == null || homeState.authExpired) {
                        Column(Modifier.padding(AgentFlowSpacing.s4u)) {
                            BackHeader(onBack = ::pop, label = "그룹")
                            NaraReconnectionNote(
                                draftCleared = true,
                                onReconnect = { push(AppDestination.Pairing) },
                            )
                        }
                        return@entry
                    }
                    if (lastHost != activeHost) return@entry
                    LaunchedEffect(key.roomId, activeHost.id, activeHost.baseUrl, activeHost.pairedAtEpochMs) {
                        roomThreadViewModel.openRoom(key.roomId, cachedRoom)
                    }
                    if (roomThreadState.roomId != key.roomId) return@entry
                    RoomThreadScreen(
                        state = roomThreadState,
                        installedBots = installedBots,
                        scope = actionScope,
                        estopActive = snapshot?.estop?.active == true,
                        hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                        nowMs = nowMs,
                        onEditInput = roomThreadViewModel::editInput,
                        onAddAttachment = roomThreadViewModel::addAttachment,
                        onRemoveAttachment = roomThreadViewModel::removeAttachment,
                        onAttachmentError = roomThreadViewModel::reportAttachmentError,
                        onInsertMention = roomThreadViewModel::insertMention,
                        onSendMessage = { roomThreadViewModel.sendMessage() },
                        onCheckExecution = if (homeState.isHostOffline) null else roomThreadViewModel::checkExecution,
                        onRetryDelivery = roomThreadViewModel::retryDelivery,
                        onResumeDelivery = roomThreadViewModel::resumeDelivery,
                        onDiscardDelivery = roomThreadViewModel::discardDelivery,
                        onSelectSendMode = roomThreadViewModel::selectSendMode,
                        onSelectReplyTarget = roomThreadViewModel::selectReplyTarget,
                        onReplyToBot = roomThreadViewModel::replyToBot,
                        onToggleDeepDrill = roomThreadViewModel::toggleDeepDrill,
                        onResumeRoom = roomThreadViewModel::resumeRoom,
                        onCommitOwnerCard = { card, actionKind, optionId, params ->
                            roomThreadViewModel.commitOwnerCard(card, actionKind, optionId, params)
                        },
                        onDismissCommitHandoff = roomThreadViewModel::dismissCommitHandoff,
                        onUpdateRoom = { nextName, nextBotIds, nextMode ->
                            roomThreadViewModel.updateRoom(nextName, nextBotIds, nextMode)
                        },
                        onStopRoom = { roomThreadViewModel.stopRoom() },
                        onStopBot = { botId -> roomThreadViewModel.stopRoom(botId = botId) },
                        onLoadOlderMessages = roomThreadViewModel::loadOlderMessages,
                        onRetry = roomThreadViewModel::refresh,
                        onBack = ::pop,
                        authExpired = homeState.authExpired,
                    )
                }
                entry<AppDestination.BotCatalog> {
                    LaunchedEffect(connected) {
                        if (connected && botCatalogState.templates.isEmpty()) {
                            botCatalogViewModel.load()
                        }
                    }
                    val installedBots = remember(snapshot?.bots) {
                        snapshot?.bots.orEmpty().toImmutableList()
                    }
                    BotCatalogScreen(
                        state = botCatalogState,
                        installedBots = installedBots,
                        scope = actionScope,
                        estopActive = snapshot?.estop?.active == true,
                        hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                        onSelectCategory = botCatalogViewModel::selectCategory,
                        onRetry = botCatalogViewModel::load,
                        onOpenBot = { botId -> push(AppDestination.BotThread(botId)) },
                        onBack = ::pop,
                        onCloseSettings = backStack.rememberSettingsCloseFor(AppDestination.BotCatalog),
                    )
                }
                entry<AppDestination.Schedules> {
                    val activeHostKey = activeHost?.let { "${it.id}|${it.baseUrl}" }
                    LaunchedEffect(connected, activeHostKey) {
                        if (connected) {
                            schedulesViewModel.bindHost(activeHostKey)
                            schedulesViewModel.refresh()
                        }
                    }
                    val installedBots = remember(snapshot?.bots) {
                        snapshot?.bots.orEmpty().toImmutableList()
                    }
                    SchedulesScreen(
                        state = schedulesState,
                        bots = installedBots,
                        scope = actionScope,
                        estopActive = snapshot?.estop?.active == true,
                        hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                        nowMs = nowMs,
                        onRefresh = schedulesViewModel::refresh,
                        onQuickInputChange = schedulesViewModel::updateQuickInput,
                        onSelectQuickBot = schedulesViewModel::selectQuickBot,
                        onSetQuickDeepDrill = schedulesViewModel::setQuickDeepDrill,
                        onParseQuickInput = schedulesViewModel::parseQuickInput,
                        onSubmitQuickCreate = schedulesViewModel::submitQuickCreate,
                        onCreateRoutine = schedulesViewModel::createRoutine,
                        onUpdateRoutine = schedulesViewModel::updateRoutine,
                        onToggleRoutinePaused = schedulesViewModel::toggleRoutinePaused,
                        onDeleteRoutine = { botId, routineId -> schedulesViewModel.deleteRoutine(botId, routineId) },
                        onRunRoutineNow = schedulesViewModel::runRoutineNow,
                        onOpenBot = { botId -> push(AppDestination.BotThread(botId)) },
                        onBack = ::pop,
                        onDeleteRoutineWithDone = schedulesViewModel::deleteRoutine,
                        onRequestPreview = { req, force -> schedulesViewModel.requestPreview(req, force) },
                        onClearPreview = schedulesViewModel::clearPreview,
                    )
                }
                entry<AppDestination.HealthStudio> {
                    LaunchedEffect(connected, homeState.activeHost?.id) {
                        if (connected) {
                            healthStudioViewModel.loadAll()
                        }
                    }
                    HealthStudioScreen(
                        state = healthStudioState,
                        connected = connected,
                        onSelectTab = healthStudioViewModel::selectTab,
                        onSelectWindow = healthStudioViewModel::selectWindow,
                        onSelectBotFilter = healthStudioViewModel::selectBotHealthFilter,
                        onRefreshAll = { healthStudioViewModel.loadAll(forceRefresh = true) },
                        onRetryHealth = { healthStudioViewModel.loadHealthSummary() },
                        onRetryRepro = { healthStudioViewModel.loadReproRuns() },
                        onRetryHillClimb = { healthStudioViewModel.loadHillClimbRuns() },
                        onSelectReproPlan = healthStudioViewModel::selectReproPlan,
                        onUpdateTitle = healthStudioViewModel::updateTitle,
                        onUpdateIncidentSummary = healthStudioViewModel::updateIncidentSummary,
                        onUpdateErrorLog = healthStudioViewModel::updateErrorLog,
                        onUpdateSurface = healthStudioViewModel::updateSurface,
                        onUpdateBaselineRef = healthStudioViewModel::updateBaselineRef,
                        onUpdateTargetRef = healthStudioViewModel::updateTargetRef,
                        onUpdateAffectedRoute = healthStudioViewModel::updateAffectedRoute,
                        onSubmitReproPlan = healthStudioViewModel::submitReproPlan,
                        onCloseSettings = backStack.rememberSettingsCloseFor(AppDestination.HealthStudio),
                        onOpenPairing = { push(AppDestination.Pairing) },
                        onBack = ::pop,
                    )
                }
                entry<AppDestination.PersonalAssistant> {
                    LaunchedEffect(connected, homeState.activeHost?.id) {
                        if (connected && homeState.activeHost != null) {
                            personalAssistantViewModel.refreshAll()
                        } else {
                            personalAssistantViewModel.onDeviceDisconnected()
                        }
                    }
                    DisposableEffect(Unit) {
                        personalAssistantViewModel.onScreenVisible(triggerRefresh = false)
                        onDispose {
                            personalAssistantViewModel.onScreenHidden()
                        }
                    }
                    PersonalAssistantScreen(
                        state = personalAssistantState,
                        botNames = snapshot?.bots.orEmpty().associate { it.botId to it.displayName },
                        onRefresh = personalAssistantViewModel::refreshAll,
                        onCalendarPermissionResult = { granted ->
                            personalAssistantViewModel.onCalendarPermissionResult(granted = granted)
                        },
                        onToggleCalendar = personalAssistantViewModel::toggleCalendarSelection,
                        onPrepareCalendarPreview = personalAssistantViewModel::prepareCalendarConsentPreview,
                        onPrepareContactPreview = personalAssistantViewModel::prepareContactConsentPreview,
                        onConfirmShareConsent = personalAssistantViewModel::confirmShareConsent,
                        onCancelConsentPreview = personalAssistantViewModel::clearConsentPreview,
                        onDenyDeviceQuery = personalAssistantViewModel::denyDeviceQuery,
                        onRequestBiometricForAction = { action ->
                            onRequestBiometric(
                                "외부 작업 승인 확인",
                                "${action.actionKind.labelKo} (${action.targetRef})",
                            ) { authenticated ->
                                if (authenticated) {
                                    personalAssistantViewModel.approveActionAfterBiometric(action)
                                }
                            }
                        },
                        onRejectAction = { action ->
                            personalAssistantViewModel.rejectAction(action)
                        },
                        onExecuteAction = personalAssistantViewModel::executeAction,
                        onReconcileAction = personalAssistantViewModel::reconcileAction,
                        onWebHandoffSessionInputChange = personalAssistantViewModel::updateWebHandoffSessionInput,
                        onRefreshWebHandoffStatus = personalAssistantViewModel::refreshWebHandoffStatus,
                        onBack = ::pop,
                    )
                }
                entry<AppDestination.Notifications> {
                    NotificationsScreen(
                        entries = snapshot?.notifications.orEmpty(),
                        connected = connected,
                        filter = notificationsState.filter,
                        lastReadEpochMs = lastRead,
                        nowMs = nowMs,
                        onSelectFilter = notificationsViewModel::selectFilter,
                        onMarkAllRead = notificationsViewModel::markAllRead,
                        dismissedIds = notificationsState.dismissedIds,
                        dismissNotice = notificationsState.dismissNotice,
                        canDismiss = allowEdit && connected,
                        onDismissEntry = { id ->
                            notificationsViewModel.dismissNotification(id) {
                                homeViewModel.refresh()
                            }
                        },
                        routeFor = { entry ->
                            com.agentflow.mobile.core.model.NotificationEntryRouteResolver.resolve(entry, snapshot)
                        },
                        onOpenRoute = { route ->
                            when (route) {
                                is com.agentflow.mobile.core.model.NotificationEntryRoute.Approval ->
                                    push(AppDestination.Approval(route.approvalId))
                                is com.agentflow.mobile.core.model.NotificationEntryRoute.EvidenceDetail ->
                                    push(AppDestination.EvidenceDetail(route.runId))
                                is com.agentflow.mobile.core.model.NotificationEntryRoute.BotThread ->
                                    push(AppDestination.BotThread(route.botId))
                                is com.agentflow.mobile.core.model.NotificationEntryRoute.ProjectSession ->
                                    push(AppDestination.ProjectSession(sessionId = route.sessionId, projectName = route.projectName))
                            }
                        },
                        onBack = ::pop,
                        writable = allowEdit,
                        busyIds = notificationsState.busyIds,
                        actionError = notificationsState.actionError,
                        onResolve = { id, status ->
                            notificationsViewModel.resolveItem(id, status) { homeViewModel.refresh() }
                        },
                    )
                }
                entry<AppDestination.GlobalHalt> {
                    GlobalHaltScreen(
                        state = haltState,
                        connected = connected,
                        onEngage = haltViewModel::engageGlobalHalt,
                        onConfirmStepOne = haltViewModel::confirmReleaseStepOne,
                        onRequestBiometricRelease = haltViewModel::release,
                        onResetRelease = { haltViewModel.dispatchReset() },
                        onBack = ::pop,
                    )
                }
                entry<AppDestination.Approval> { key ->
                    val globalToolApprovalsOnline = realtimeConnected && !homeState.isHostOffline && !homeState.authExpired
                    LaunchedEffect(activeHost, globalToolApprovalsOnline, homeState.authExpired, homeState.isHostOffline, key.approvalId) {
                        if (globalToolApprovalsOnline && activeHost != null) {
                            sessionParityViewModel.refreshGlobalToolApprovals(activeHost)
                        } else if (activeHost == null || homeState.authExpired || homeState.isHostOffline) {
                            sessionParityViewModel.refreshGlobalToolApprovals(null)
                        }
                    }
                    val listedApprovals = snapshot?.approvals.orEmpty()
                    ApprovalScreen(
                        item = approvalCard(listedApprovals, inboxState, key.approvalId),
                        inbox = inboxState,
                        nowMs = nowMs,
                        dispatch = inboxViewModel::dispatch,
                        onBack = ::pop,
                        scope = actionScope,
                        estopActive = snapshot?.estop?.active == true,
                        hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                        readStateOverride = outboundSendReadState(
                            base = resolveApprovalDetailReadState(inboxState.readState, homeState),
                            inbox = inboxState,
                            approvalId = key.approvalId,
                            isRefreshing = homeState.isLoading,
                            isListed = listedApprovals.any { it.approvalId == key.approvalId },
                        ),
                        onRetry = homeViewModel::refresh,
                        onReconnect = { push(AppDestination.Pairing) },
                        toolApprovalsSlot = {
                            GlobalToolApprovalsSection(
                                approvals = sessionParityState.globalToolApprovals,
                                loading = sessionParityState.loadingGlobalApprovals,
                                busyIds = sessionParityState.busyGlobalApprovalIds,
                                scope = actionScope,
                                nowMs = nowMs,
                                errorMessage = sessionParityState.globalApprovalsError,
                                noticeMessage = sessionParityState.globalApprovalNotice,
                                offline = homeState.isHostOffline,
                                authExpired = homeState.authExpired,
                                onRefresh = { sessionParityViewModel.refreshGlobalToolApprovals(activeHost) },
                                onDecide = { approval, decision ->
                                    sessionParityViewModel.decideGlobalToolApproval(
                                        host = activeHost,
                                        approval = approval,
                                        decision = decision,
                                        onSettled = homeViewModel::refresh,
                                    )
                                },
                                onOpenSession = { targetSessionId ->
                                    openSession(targetSessionId, "")
                                },
                            )
                        },
                    )
                }
                entry<AppDestination.EvidenceDetail> { key ->
                    val target = snapshot?.evidence?.firstOrNull { it.runId == key.runId }
                    val unlocked = evidenceState.unlockedRunId == key.runId
                    fun requestUnlock() {
                        onRequestBiometric("지문 인증", "Diff·증거 열기") { ok -> if (ok) evidenceViewModel.unlock(key.runId) }
                    }
                    LaunchedEffect(key.runId, target != null) { if (target != null && !unlocked) requestUnlock() }
                    LaunchedEffect(key.runId, unlocked, target?.headSha) { if (target != null && unlocked) evidenceViewModel.load(target) }
                    EvidenceDetailScreen(
                        target = target,
                        unlocked = unlocked,
                        state = evidenceState,
                        onUnlock = ::requestUnlock,
                        onSetMode = evidenceViewModel::setMode,
                        onAct = { action, answer -> target?.let { evidenceViewModel.act(it, action, answer) } },
                        workActionsBlocked = workActionsBlockedReason(actionScope, homeState.isHostOffline, homeState.authExpired),
                        onLoadImage = evidenceViewModel::loadImage,
                        onRetry = { target?.let(evidenceViewModel::load) },
                        onRereadWork = { evidenceViewModel.reread(key.runId) },
                        onBack = ::pop,
                    )
                }
                entry<AppDestination.BotThread> { key ->
                    if (homeState.authExpired) {
                        ExpiredBotThreadScreen(onBack = ::pop, onReconnect = { push(AppDestination.Pairing) })
                        return@entry
                    }
                    val bot = snapshot?.bots?.firstOrNull { it.botId == key.botId }
                    LaunchedEffect(bot?.botId, bot?.activeRunId) {
                        bot?.let { botLiveViewModel.attach(it) }
                    }
                    LaunchedEffect(key.botId, connected) {
                        if (connected) qaViewModel.loadRequests()
                    }
                    DisposableEffect(lifecycle, key.botId) {
                        val observer = LifecycleEventObserver { _, event ->
                            when (event) {
                                Lifecycle.Event.ON_START -> botLiveViewModel.setVisible(key.botId, true)
                                Lifecycle.Event.ON_STOP -> botLiveViewModel.setVisible(key.botId, false)
                                else -> Unit
                            }
                        }
                        lifecycle.addObserver(observer)
                        onDispose {
                            lifecycle.removeObserver(observer)
                            botLiveViewModel.setVisible(key.botId, false)
                        }
                    }
                    ReadFinishedAnswers(
                        screen = key.botId,
                        conversation = botLiveState.conversationId,
                        loaded = botLiveState.bot?.botId == key.botId && !botLiveState.isLoadingHistory,
                        loadEpoch = botLiveState.historyEpoch,
                        stopped = botLiveState.conversationStop?.phase?.isInProgress == true,
                        answers = botAnswers(botLiveState.chatMessages),
                        prefs = prefs,
                        speaker = speaker,
                    )
                    val botApprovals = remember(visibleApprovals, inboxState.outboundSends, key.botId) {
                        botApprovalCards(visibleApprovals, inboxState, key.botId)
                    }
                    val botQaRequests = remember(qaState.requests, key.botId, bot?.activeRunId) {
                        val allQa = (qaState.requests as? com.agentflow.mobile.domain.mvi.Loadable.Loaded)?.value.orEmpty()
                        allQa.filter { req ->
                            req.involvesBot(key.botId) || (bot?.activeRunId != null && req.afRun == bot.activeRunId)
                        }.toImmutableList()
                    }
                    val onSubmitForm = rememberBotFormSubmit(botLiveViewModel, botLiveState, key.botId)
                    val answeredCards by botLiveViewModel.answeredCards.collectAsStateWithLifecycle()
                    val botSchedulePreviewState by botLiveViewModel.schedulePreviewState.collectAsStateWithLifecycle()
                    val onCardReply = remember(botLiveViewModel, key.botId) {
                        { cardId: String, reply: String -> botLiveViewModel.sendCardReply(key.botId, cardId, reply) }
                    }
                    val onSendChatMessage = remember(botLiveViewModel, key.botId) {
                        { botLiveViewModel.sendChatMessage(key.botId) }
                    }
                    val onOpenApproval = remember(backStack) {
                        { approvalId: String -> push(AppDestination.Approval(approvalId)) }
                    }
                    val onToggleMcp = remember(botLiveViewModel, key.botId) {
                        { installId: String, enabled: Boolean ->
                            botLiveViewModel.toggleBotMcpInstall(installId, key.botId, enabled)
                        }
                    }
                    val onLoadBrowserShot = remember(botLiveViewModel) {
                        { botId: String, artifactId: String ->
                            botLiveViewModel.loadBrowserScreenshot(botId, artifactId)
                        }
                    }
                    val onResolveBrowserWall = remember(botLiveViewModel, key.botId) {
                        { action: String, runId: String?, wallKey: String ->
                            botLiveViewModel.resolveBrowserWall(key.botId, action, runId, wallKey)
                        }
                    }
                    val onToggleBotPaused = remember(botLiveViewModel, key.botId) {
                        { paused: Boolean -> botLiveViewModel.toggleBotPaused(key.botId, paused) }
                    }
                    val onStopConversation = remember(botLiveViewModel) {
                        botLiveViewModel::stopConversation
                    }
                    val onDeleteBot = remember(botLiveViewModel, key.botId) {
                        { botLiveViewModel.deleteBot(key.botId) }
                    }
                    val onToggleRoutinePaused = remember(botLiveViewModel, key.botId) {
                        { routineId: String, paused: Boolean ->
                            botLiveViewModel.toggleRoutinePaused(key.botId, routineId, paused)
                        }
                    }
                    val onCreateRoutine = remember(botLiveViewModel, key.botId) {
                        { spec: com.agentflow.mobile.core.model.RoutineWriteSpec, onDone: () -> Unit ->
                            botLiveViewModel.createRoutine(key.botId, spec, onDone)
                        }
                    }
                    val onUpdateRoutine = remember(botLiveViewModel, key.botId) {
                        { routineId: String, spec: com.agentflow.mobile.core.model.RoutineWriteSpec, onDone: () -> Unit ->
                            botLiveViewModel.updateRoutine(key.botId, routineId, spec, onDone)
                        }
                    }
                    val onDeleteRoutine = remember(botLiveViewModel, key.botId) {
                        { routineId: String -> botLiveViewModel.deleteRoutine(key.botId, routineId) }
                    }
                    val onDeleteRoutineWithDone = remember(botLiveViewModel, key.botId) {
                        { routineId: String, onDone: () -> Unit ->
                            botLiveViewModel.deleteRoutine(key.botId, routineId, onDone)
                        }
                    }
                    val onRunRoutineNow = remember(botLiveViewModel, key.botId) {
                        { routineId: String -> botLiveViewModel.runRoutineNow(key.botId, routineId) }
                    }
                    val onResolveWorkflowHandoff = remember(botLiveViewModel) {
                        { runId: String, handoffId: String, approved: Boolean ->
                            botLiveViewModel.resolveWorkflowHandoff(runId, handoffId, approved)
                        }
                    }
                    val onDiscardQa = remember(qaViewModel) {
                        { req: com.agentflow.mobile.core.model.QaRequest -> qaViewModel.discard(req.requestId) }
                    }
                    val onOpenQaDetail = remember(backStack) {
                        { req: com.agentflow.mobile.core.model.QaRequest ->
                            val latestAttempt = req.attemptNumbers().maxOrNull()
                            push(AppDestination.QaDetail(req.afRun, req.requestId, latestAttempt))
                        }
                    }
                    val checklistBlockIds = remember(botLiveState.genUiBlocks) {
                        botLiveState.genUiBlocks
                            .filterIsInstance<com.agentflow.mobile.core.model.GenUiGateResult.Allowed>()
                            .filter {
                                it.approvalId == null &&
                                    it.kind != com.agentflow.mobile.core.model.GenUiAllowedKind.FORM &&
                                    com.agentflow.mobile.core.model.ParityPermissionPolicy.isValidChecklistId(it.blockId)
                            }
                            .map { it.blockId }
                            .distinct()
                    }
                    val crossProjectBlocked = com.agentflow.mobile.viewmodel.isCrossProjectBot(
                        botProjectId = bot?.projectId,
                        currentHostProjectId = currentHostProjectId,
                    )
                    LaunchedEffect(activeHost, key.botId) {
                        botParityViewModel.bind(activeHost, key.botId)
                    }
                    LaunchedEffect(
                        activeHost,
                        key.botId,
                        snapshot?.estop?.active,
                        crossProjectBlocked,
                        effectiveHostStatus?.mode,
                    ) {
                        botParityViewModel.updateDashboardGuards(
                            estopActive = snapshot?.estop?.active == true,
                            crossProjectBlocked = crossProjectBlocked,
                            hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                        )
                    }
                    LaunchedEffect(key.botId, checklistBlockIds) {
                        botParityViewModel.syncChecklistBlockIds(checklistBlockIds)
                    }
                    BotThreadScreen(
                        bot = bot,
                        live = botLiveState,
                        composerStateFlow = botLiveViewModel.composerState,
                        approvals = botApprovals,
                        inbox = inboxState,
                        nowMs = nowMs,
                        dispatchInbox = inboxViewModel::dispatch,
                        formStates = formStates,
                        onReconnect = botLiveViewModel::reconnectIfDisconnected,
                        onSubmitForm = onSubmitForm,
                        onEditChatInput = botLiveViewModel::editChatInput,
                        onAddChatAttachment = botLiveViewModel::addChatAttachment,
                        onRemoveChatAttachment = botLiveViewModel::removeChatAttachment,
                        onChatAttachmentError = botLiveViewModel::reportChatAttachmentError,
                        onSendChatMessage = onSendChatMessage,
                        answeredCards = answeredCards,
                        onCardReply = onCardReply,
                        onToggleDeepDrill = botLiveViewModel::toggleDeepDrill,
                        onLoadModels = botLiveViewModel::loadChatModels,
                        onSelectModel = botLiveViewModel::selectChatModel,
                        onRefreshModels = refreshModels,
                        canToggleMcp = allowEdit,
                        onToggleMcpInstall = onToggleMcp,
                        onOpenApproval = onOpenApproval,
                        onBack = ::pop,
                        scope = actionScope,
                        grantedScope = activeHost?.scope,
                        estopActive = snapshot?.estop?.active == true,
                        hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                        browserScreenshotsFlow = botLiveViewModel.browserScreenshots,
                        onLoadBrowserScreenshot = onLoadBrowserShot,
                        onResolveBrowserWall = onResolveBrowserWall,
                        onToggleBotPaused = onToggleBotPaused,
                        onStopConversation = onStopConversation,
                        onDeleteBot = onDeleteBot,
                        onToggleRoutinePaused = onToggleRoutinePaused,
                        onCreateRoutine = onCreateRoutine,
                        onUpdateRoutine = onUpdateRoutine,
                        onDeleteRoutine = onDeleteRoutine,
                        onDeleteRoutineWithDone = onDeleteRoutineWithDone,
                        onRunRoutineNow = onRunRoutineNow,
                        schedulePreviewState = botSchedulePreviewState,
                        onRequestSchedulePreview = botLiveViewModel::requestSchedulePreview,
                        onClearSchedulePreview = botLiveViewModel::clearSchedulePreview,
                        onResolveWorkflowHandoff = onResolveWorkflowHandoff,
                        onLoadWorkflowRunSteps = botLiveViewModel::loadWorkflowRunSteps,
                        qaRequests = botQaRequests,
                        isMutatingQa = qaState.isMutating,
                        onApproveQa = qaViewModel::approve,
                        onDiscardQa = onDiscardQa,
                        onRerunQaPlatform = qaViewModel::rerun,
                        onOpenQaDetail = onOpenQaDetail,
                        resumableSessions = recoveryState.sessions,
                        resumingSessionIds = recoveryState.resumingIds,
                        onResumeSession = sessionRecoveryViewModel::resume,
                        authExpired = homeState.authExpired,
                        botParitySlot = if (botParityState.botId == key.botId) {
                            {
                                BotParitySection(
                                    state = botParityState,
                                    onRefresh = botParityViewModel::refreshAll,
                                    onOpenPage = botParityViewModel::openPageBundle,
                                    onClosePage = botParityViewModel::closePageBundle,
                                    onPageExpired = botParityViewModel::expireOpenPage,
                                    onRecheckPage = botParityViewModel::recheckOpenPage,
                                    onPageVisible = botParityViewModel::pageVisible,
                                    onRevokePage = botParityViewModel::revokePage,
                                    onConfirmDashboard = { sha -> botParityViewModel.confirmDashboard(sha) },
                                    onPreviewDashboard = botParityViewModel::previewDashboardGoalAndFirstMilestone,
                                    onRecordMetric = botParityViewModel::recordMetric,
                                    onDeleteDashboard = botParityViewModel::deleteDashboard,
                                    onRestoreDashboard = botParityViewModel::restoreDashboard,
                                    onConfirmDecision = botParityViewModel::confirmDecision,
                                    onEditMemoryDraft = botParityViewModel::editMemoryDraft,
                                    onSaveMemoryDraft = botParityViewModel::saveMemoryDraft,
                                    onApproveMemory = botParityViewModel::approveMemoryProposal,
                                    onForgetMemory = botParityViewModel::forgetMemory,
                                    onToggleChecklistItem = botParityViewModel::toggleChecklistItem,
                                    onSelectChecklistBlock = botParityViewModel::selectChecklistBlock,
                                    onRefreshMemory = botParityViewModel::reloadMemory,
                                    onAdoptLatestMemoryRev = botParityViewModel::adoptLatestMemoryRev,
                                )
                            }
                        } else {
                            null
                        },
                    )
                }
                entry<AppDestination.Settings> { route ->
                    val activeHostUrl = homeState.activeHost?.baseUrl
                    LaunchedEffect(activeHostUrl, hostOnline) {
                        if (activeHostUrl != null) {
                            if (hostOnline && snapshot != null && homeState.errorMessage == null) {
                                connectionViewModel.clearFailedProbeForOnlineHost(activeHostUrl)
                            }
                            connectionViewModel.probeActiveHost()
                            if (hostOnline) {
                                settingsViewModel.loadAccountFailover()
                            }
                        }
                    }
                    val reachable = resolveSettingsReachable(
                        hostOnline = hostOnline,
                        snapshotLoaded = snapshot != null,
                        homeErrorMessage = homeState.errorMessage,
                        lastProbeHostUrl = connectionState.lastProbeHostUrl,
                        activeHostUrl = activeHostUrl,
                        lastProbeReachable = connectionState.lastProbe?.reachable,
                    )
                    val accountManagementState by accountManagementViewModel.state.collectAsStateWithLifecycle()
                    LaunchedEffect(
                        homeState.activeHost,
                        accountFailoverState.allowAccountManagement,
                        accountFailoverState.isLoading,
                    ) {
                        accountManagementViewModel.setAccess(
                            homeState.activeHost,
                            accountFailoverState.allowAccountManagement,
                        )
                    }
                    val resolvedServerVersion = snapshot?.serverVersion?.takeIf { it.isNotBlank() }
                        ?: connectionState.probedServerVersion(activeHostUrl)
                    SettingsScreen(
                        start = route.start,
                        host = homeState.activeHost,
                        serverVersion = resolvedServerVersion,
                        reachable = reachable,
                        prefs = prefs,
                        onNotifications = settingsViewModel::setNotifications,
                        onReadAloud = settingsViewModel::setReadAloud,
                        onReadAloudScope = settingsViewModel::setReadAloudScope,
                        onQuietHours = settingsViewModel::setQuietHours,
                        onQuietRange = settingsViewModel::setQuietRange,
                        onDisplayMode = settingsViewModel::setDisplayMode,
                        onFollowUps = settingsViewModel::setFollowUps,
                        onProjects = { push(AppDestination.Projects(ProjectStart.MANAGE)) },
                        onSchedules = { push(AppDestination.Schedules) },
                        onBots = { push(AppDestination.BotCatalog) },
                        writable = allowEdit,
                        workspace = workspace,
                        onOpenScope = { push(AppDestination.Scope) },
                        onOpenUsage = { push(AppDestination.Usage) },
                        onOpenIncidents = { push(AppDestination.Incidents) },
                        onOpenHealthStudio = {
                            push(AppDestination.HealthStudio)
                        },
                        onOpenPersonalAssistant = {
                            push(AppDestination.PersonalAssistant)
                        },
                        onOpenReference = { push(AppDestination.Reference(it)) },
                        onOpenPairing = { push(AppDestination.Pairing) },
                        onOpenApprovals = { selectTab(TopLevelTab.APPROVALS) },
                        onSignOut = settingsViewModel::signOut,
                        hosts = connectionState.profiles,
                        hostsBusy = connectionState.isBusy,
                        onSwitchHost = connectionViewModel::switchHost,
                        onRemoveHost = connectionViewModel::removeHost,
                        devices = devicesState,
                        nowMs = nowMs,
                        onLoadDevices = devicesViewModel::load,
                        onRevokeCurrentDevice = devicesViewModel::revokeCurrent,
                        onRegisterBiometric = devicesViewModel::registerBiometricKey,
                        onBack = ::pop,
                        bots = snapshot?.bots.orEmpty(),
                        accountFailoverState = { accountFailoverState },
                        onLoadAccountFailover = settingsViewModel::loadAccountFailover,
                        onSelectConversationAccount = settingsViewModel::selectConversationAccount,
                        projects = snapshot?.projects.orEmpty(),
                        afParityViewModel = afParityViewModel,
                        realtimeEvents = settingsViewModel.realtimeEvents,
                        accountManagement = AccountManagementBinding(
                            state = accountManagementState,
                            actions = accountManagementViewModel,
                            onDenied = settingsViewModel::revokeAccountManagement,
                        ),
                        remoteEncryptedAvailable = snapshot?.remoteEncryptedAvailable == true,
                        remoteEncryptedReason = snapshot?.remoteEncryptedReason,
                        hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                        authExpired = homeState.authExpired,
                        connectionGeneration = hostConnectionGeneration,
                    )
                }
                entry<AppDestination.Reference> { key ->
                    val counts = BoardProjection.ongoingCounts(visibleBoardCards)
                    ReferenceScreen(key.page, BoardProjection.ongoingText(counts.working, counts.needsYou), ::pop, onCloseSettings = backStack.rememberSettingsCloseFor(key))
                }
                entry<AppDestination.Scope> { ScopeScreen(homeState.activeHost, ::pop, onCloseSettings = backStack.rememberSettingsCloseFor(AppDestination.Scope)) }
                entry<AppDestination.Usage> {
                    LaunchedEffect(activeHost?.id) {
                        usageViewModel.resetForHostChange()
                        usageViewModel.load()
                    }
                    val refreshUsageAndHost: () -> Unit = {
                        if (!homeState.authExpired && (homeState.isHostOffline || homeState.connectionLost)) {
                            homeViewModel.reconnect()
                        }
                        usageViewModel.load()
                    }
                    var showBudgetDetail by rememberSaveable(activeHost?.id) { mutableStateOf(false) }
                    val usageStateHolder = rememberSaveableStateHolder()
                    BackHandler(enabled = showBudgetDetail) { showBudgetDetail = false }
                    key(activeHost?.id) {
                        val usageOffline = !homeState.authExpired && activeHost != null && (homeState.isHostOffline || homeState.connectionLost)
                        if (showBudgetDetail) {
                            UsageScreen(
                                usageState,
                                nowMs,
                                refreshUsageAndHost,
                                onBack = { showBudgetDetail = false },
                                onCloseSettings = backStack.rememberSettingsCloseFor(AppDestination.Usage),
                                onBudget = if (activeHost != null && allowEdit && !homeState.authExpired && !usageOffline) {
                                    { limit -> workspace.apply(activeHost, com.agentflow.mobile.domain.repository.WorkspaceEdit.DailyAlert(limit)) }
                                } else null,
                                saveScope = workspace.mutationScope,
                                onBudgetSaveFailure = workspace::reportBudgetSaveError,
                                isUnpaired = activeHost == null,
                                authExpired = homeState.authExpired,
                                isOffline = usageOffline,
                                onOpenPairing = { push(AppDestination.Pairing) },
                            )
                        } else {
                            usageStateHolder.SaveableStateProvider("usage-sheet") {
                                com.agentflow.mobile.ui.components.NaraUsageSheet(
                                    state = usageState,
                                    activeHost = activeHost,
                                    providers = snapshot?.providers ?: ProviderDirectory(),
                                    nowEpochMs = nowMs,
                                    isRefreshing = usageRefreshing,
                                    refreshError = usageRefreshError,
                                    isOffline = usageOffline,
                                    authExpired = homeState.authExpired,
                                    onOpenPairing = { push(AppDestination.Pairing) },
                                    onRefresh = refreshUsageAndHost,
                                    onOpenSettings = { showBudgetDetail = true },
                                    onDismiss = ::pop,
                                    asFullScreen = true,
                                )
                            }
                        }
                    }
                }
                entry<AppDestination.Incidents> {
                    LaunchedEffect(Unit) { incidentsViewModel.load() }
                    IncidentsScreen(incidentsState, incidentsViewModel::load, ::pop, onCloseSettings = backStack.rememberSettingsCloseFor(AppDestination.Incidents))
                }
                entry<AppDestination.QaList> {
                    LaunchedEffect(connected) {
                        if (connected) qaViewModel.loadRequests()
                    }
                    QaListScreen(
                        state = qaState,
                        connected = connected,
                        onSelectFilter = qaViewModel::selectFilter,
                        onRefresh = { qaViewModel.loadRequests() },
                        onResumeHost = qaViewModel::resumeHost,
                        onOpenHostDetail = { push(AppDestination.HostModeDetail) },
                        onOpenRequest = { req ->
                            val latestAttempt = req.attemptNumbers().maxOrNull()
                            push(AppDestination.QaDetail(req.afRun, req.requestId, latestAttempt))
                        },
                        onBack = ::pop,
                    )
                }
                entry<AppDestination.QaDetail> { key ->
                    LaunchedEffect(key.afRun, key.requestId, key.attempt, key.platform) {
                        qaViewModel.openDetail(
                            afRun = key.afRun,
                            requestId = key.requestId,
                            attempt = key.attempt,
                            platform = QaPlatform.fromWire(key.platform),
                        )
                    }
                    QaDetailScreen(
                        state = qaState,
                        onSelectAttempt = qaViewModel::selectAttempt,
                        onApprove = qaViewModel::approve,
                        onCancel = qaViewModel::cancel,
                        onRerun = qaViewModel::rerun,
                        onLoadArtifact = qaViewModel::loadArtifactImage,
                        onRetry = {
                            qaViewModel.openDetail(
                                afRun = key.afRun,
                                requestId = key.requestId,
                                attempt = qaState.selectedAttempt ?: key.attempt,
                                platform = QaPlatform.fromWire(key.platform),
                            )
                        },
                        onBack = ::pop,
                        onDiscard = { req -> qaViewModel.discard(req.requestId) },
                    )
                }
                entry<AppDestination.HostModeDetail> {
                    LaunchedEffect(connected) {
                        if (connected) qaViewModel.refreshHostStatus()
                    }
                    HostModeDetailScreen(
                        hostName = homeState.activeHost?.displayName.orEmpty(),
                        status = effectiveHostStatus,
                        scope = actionScope,
                        isResuming = qaState.isResumingHost,
                        onResume = qaViewModel::resumeHost,
                        onBack = ::pop,
                        qaNodeOnline = qaState.qaNodeOnline,
                        pendingApprovalCount = pendingConfirmCount,
                        pendingQaCount = qaState.pendingApprovalCount,
                        onOpenApprovals = { selectTab(TopLevelTab.APPROVALS) },
                        onOpenQaList = {
                            qaViewModel.loadRequests()
                            push(AppDestination.QaList)
                        },
                    )
                }
                entry<AppDestination.AppUpdates> {
                    AppReleaseUpdateScreen(
                        state = appReleaseUpdateState,
                        onCheckForUpdates = appReleaseUpdateViewModel::checkForUpdates,
                        onToggleReleaseNotes = appReleaseUpdateViewModel::toggleReleaseNotes,
                        onOpenGuideSheet = appReleaseUpdateViewModel::openGuideSheet,
                        onCloseGuideSheet = appReleaseUpdateViewModel::closeGuideSheet,
                        onToggleDefer = { appReleaseUpdateViewModel.toggleDeferCurrentVersion() },
                        onToggleAlerts = appReleaseUpdateViewModel::toggleAlertsEnabled,
                        onBack = ::pop,
                        host = activeHost,
                        updatesState = hostUpdatesState,
                        onRefreshUpdates = { updatesViewModel.load(refresh = true) },
                        isOnline = hostOnline && !hostUpdatesState.authExpired,
                    )
                }
                entry<AppDestination.Pairing> {
                    PairingScreen(
                        devices = devicesState,
                        nowMs = nowMs,
                        state = connectionState,
                        installedAppVersion = appReleaseUpdateState.installedBuild.versionName,
                        availableAppVersion = appReleaseUpdateState.availableRelease?.versionName,
                        onOpenAppUpdates = { push(AppDestination.AppUpdates) },
                        showSkipAction = firstRunPairingActive,
                        onSkip = {
                            resolvedDevicePrefs.setSkippedFirstRunPairing(true)
                            firstRunPairingActive = false
                            connectionViewModel.restartPairing()
                            homeViewModel.refresh()
                            pop()
                        },
                        actions = PairingActions(
                            onUpdateInput = { connectionViewModel.dispatch(ConnectionUiIntent.UpdatePairingInput(it)) },
                            onStage = connectionViewModel::stagePairingPayload,
                            onConfirmQrSummary = connectionViewModel::confirmQrSummary,
                            onCodesMatch = connectionViewModel::codesMatch,
                            onCodesDiffer = connectionViewModel::codesDiffer,
                            onConnect = connectionViewModel::confirmPendingPairing,
                            onFinishPermissions = connectionViewModel::finishPairing,
                            onRestart = connectionViewModel::restartPairing,
                            onRetry = connectionViewModel::retryPairing,
                            onUpdateManualName = { connectionViewModel.dispatch(ConnectionUiIntent.UpdateManualName(it)) },
                            onUpdateManualHost = { connectionViewModel.dispatch(ConnectionUiIntent.UpdateManualHost(it)) },
                            onUpdateManualToken = { connectionViewModel.dispatch(ConnectionUiIntent.UpdateManualToken(it)) },
                            onSubmitManual = connectionViewModel::connectManual,
                            onLoadDevices = devicesViewModel::load,
                            onRevokeCurrentDevice = devicesViewModel::revokeCurrent,
                            onRegisterBiometric = devicesViewModel::registerBiometricKey,
                            onClearError = { connectionViewModel.dispatch(ConnectionUiIntent.ClearPairingError) },
                            onClose = closePairing,
                        ),
                    )
                }
            },
            )
            }
        }

        activeLimitNotice?.let { limitNotice ->
            LimitNoticeDialog(
                notice = limitNotice,
                providers = snapshot?.providers ?: ProviderDirectory(),
                onOpenSettings = {
                    settingsViewModel.dismissLimitNotice()
                    push(AppDestination.Settings())
                },
                onDismiss = settingsViewModel::dismissLimitNotice,
            )
        }
        HostResourcesSheet(
            state = hostResourcesState,
            currentProjectId = currentHostProjectId,
            onDismiss = hostResourcesViewModel::closeSheet,
            onHidePressure = hostResourcesViewModel::hidePressure,
            onShowPressure = hostResourcesViewModel::showPressure,
            executionHost = activeHost?.let(::executionHostLabel),
            overview = overviewBindings,
        )
        if (sessionOverviewState.hostSwitcherOpen) {
            OverviewHostSwitcherSheet(
                profiles = connectionState.profiles,
                activeHostId = activeHost?.id,
                isBusy = connectionState.isBusy,
                onSwitchHost = connectionViewModel::switchHost,
                onManageConnections = { push(AppDestination.Pairing) },
                onDismiss = {
                    if (!connectionState.isBusy) {
                        sessionOverviewViewModel.closeHostSwitcher()
                    }
                },
            )
        }
        if (sessionOverviewState.flowSheetOpen) {
            SessionFlowSheet(
                steps = overviewBindings.data.flow.steps,
                onDismiss = sessionOverviewViewModel::closeFlowSheet,
            )
        }
        if (sessionOverviewState.artifactsSheetOpen) {
            SessionArtifactsSheet(
                artifacts = overviewBindings.data.artifacts,
                onDismiss = sessionOverviewViewModel::closeArtifactsSheet,
                onOpenArtifact = sessionOverviewViewModel::openArtifact,
                preview = sessionOverviewState.artifactPreview,
                previewLoading = sessionOverviewState.artifactPreviewLoading,
                previewError = sessionOverviewState.artifactPreviewError,
                onClosePreview = sessionOverviewViewModel::closeArtifactPreview,
            )
        }
        if (sessionOverviewState.githubSheetOpen) {
            SessionGithubSheet(
                github = overviewBindings.data.github,
                onDismiss = sessionOverviewViewModel::closeGithubSheet,
            )
        }
        if (sessionOverviewState.schedulesSheetOpen && activeSessionId != null && sessionSchedulesAvailable) {
            SessionSchedulesSheet(
                snapshot = overviewBindings.data.schedules,
                busyId = sessionOverviewState.scheduleBusyId,
                errorMessage = sessionOverviewState.scheduleError,
                errorTitle = sessionOverviewState.scheduleErrorTitle,
                isLoading = sessionOverviewState.schedulesLoading,
                loadError = sessionOverviewState.schedulesLoadError ?: overviewBindings.data.schedulesLoadError,
                reloadFailedAfterWrite = sessionOverviewState.scheduleReloadFailed,
                onRetryLoad = sessionOverviewViewModel::refreshSchedules,
                onConfirmDraft = sessionOverviewViewModel::confirmScheduleDraft,
                onCancelDraft = sessionOverviewViewModel::cancelScheduleDraft,
                onPauseSchedule = sessionOverviewViewModel::pauseSchedule,
                onResumeSchedule = sessionOverviewViewModel::resumeSchedule,
                onRunScheduleNow = sessionOverviewViewModel::runScheduleNow,
                onDeleteSchedule = sessionOverviewViewModel::deleteSchedule,
                onDismiss = sessionOverviewViewModel::closeSchedulesSheet,
            )
        }
        if (sessionOverviewState.agentsSheetOpen &&
            activeSessionId != null &&
            sessionsAgentsAvailable &&
            sessionOverviewState.agents.available
        ) {
            val agentsState = sessionOverviewState.agents
            val subagentsState = projectSessionState.subagents
            val sameSession = projectSessionState.sessionId == activeSessionId
            val parentTurnActive = sameSession &&
                (projectSessionState.session?.isActiveTurn == true || projectSessionState.isSending)
            val canWriteSessionAgents = allowEdit &&
                sameSession &&
                projectSessionState.session?.isArchived != true &&
                !sessionOverviewState.isOffline &&
                !homeState.authExpired
            val stoppableItemIdsByKey = remember(
                agentsState.items,
                subagentsState,
                canWriteSessionAgents,
                parentTurnActive,
                sessionOverviewState.isOffline,
                homeState.authExpired,
            ) {
                if (!canWriteSessionAgents) {
                    emptyMap()
                } else {
                    buildMap {
                        agentsState.items.forEach { agent ->
                            val targetItemId = (agent.target as? com.agentflow.mobile.core.model.SessionAgentTarget.Teammate)?.itemId
                            val matched = subagentsState.items.firstOrNull { sub ->
                                (targetItemId != null && sub.itemId == targetItemId) ||
                                    agent.key == sub.itemId ||
                                    agent.key.endsWith(":${sub.itemId}") ||
                                    agent.key == sub.childThreadId
                            } ?: return@forEach
                            val canStop = com.agentflow.mobile.core.model.SubagentControlPolicy.canShowStopControl(
                                item = matched,
                                canWrite = canWriteSessionAgents,
                                isOffline = sessionOverviewState.isOffline,
                                authExpired = homeState.authExpired,
                                isArchived = projectSessionState.session?.isArchived == true,
                                isStopping = matched.itemId in subagentsState.stoppingItemIds,
                                isStopRequested = matched.itemId in subagentsState.stopRequestedItemIds,
                                isStopUnknown = matched.itemId in subagentsState.stopUnknownItemIds,
                                parentTurnActive = parentTurnActive,
                            )
                            if (canStop) {
                                put(agent.key, matched.itemId)
                            }
                        }
                    }
                }
            }
            SessionAgentsSheet(
                scope = agentsState.scope,
                page = agentsState.page,
                items = agentsState.items,
                isLoading = agentsState.isLoading,
                isLoadingMore = agentsState.isLoadingMore,
                errorMessage = agentsState.errorMessage,
                staleReloadNotice = agentsState.staleReloadNotice,
                onSelectScope = sessionOverviewViewModel::selectAgentsScope,
                onLoadMore = sessionOverviewViewModel::loadMoreSessionAgents,
                onRetry = sessionOverviewViewModel::refreshSessionAgents,
                onOpenTarget = { target ->
                    if (!target.isNavigable) return@SessionAgentsSheet
                    sessionOverviewViewModel.closeAgentsSheet()
                    when (target) {
                        is com.agentflow.mobile.core.model.SessionAgentTarget.Session -> {
                            if (target.sessionId != activeSessionId) {
                                openSession(target.sessionId, sessionProjectNameOf(target.sessionId))
                            }
                        }
                        is com.agentflow.mobile.core.model.SessionAgentTarget.Run -> Unit
                        is com.agentflow.mobile.core.model.SessionAgentTarget.Task -> {
                            pendingAgentPreviewTask = target
                            if (activeSessionId != target.sessionId) {
                                openSession(target.sessionId, sessionProjectNameOf(target.sessionId))
                            }
                        }
                        is com.agentflow.mobile.core.model.SessionAgentTarget.Teammate -> {
                            teammateSheetOpenNonce += 1
                            pendingTeammateSheetTarget = target to teammateSheetOpenNonce
                            if (target.sessionId != activeSessionId) {
                                openSession(target.sessionId, sessionProjectNameOf(target.sessionId))
                            }
                        }
                    }
                },
                onDismiss = sessionOverviewViewModel::closeAgentsSheet,
                isOffline = sessionOverviewState.isOffline,
                stoppableItemIdsByKey = stoppableItemIdsByKey,
                stoppingItemIds = subagentsState.stoppingItemIds,
                onStopAgent = if (canWriteSessionAgents) projectSessionViewModel.subagentActions.onStopSubagent else null,
            )
        }
        if (sessionOverviewState.todoSheetOpen &&
            activeSessionId != null &&
            projectSessionState.sessionId == activeSessionId
        ) {
            val sessionSynced = projectSessionState.sessionId == activeSessionId
            val sessionOffline = homeState.isHostOffline ||
                projectSessionState.isConnectionLost ||
                (!homeState.authExpired && HomeBriefingHelpers.isConnectivityError(projectSessionState.errorMessage))
            val sessionInaccessible = projectSessionState.errorMessage != null &&
                isInaccessibleSessionError(projectSessionState.errorHttpStatus, projectSessionState.errorCode)
            val sessionScope = homeState.hostPermissionScope(qaState.activeScope)
            val isArchived = projectSessionState.session?.isArchived == true
            val todoLockReason = resolveProjectSessionComposerLockReason(
                scope = if (sessionSynced) sessionScope else MobileScope.MOBILE_READONLY.wire,
                estopActive = snapshot?.estop?.active == true,
                hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                authExpired = homeState.authExpired,
                isOffline = sessionOffline,
                isInaccessible = sessionInaccessible,
                sessionSynced = sessionSynced,
                isArchived = isArchived,
                sessionLoaded = projectSessionState.session != null,
            )
            val canEditTodo = todoLockReason == null && !projectSessionState.isDeleted
            SessionTodoSheet(
                sessionId = activeSessionId,
                state = projectSessionState.workItems,
                canEdit = canEditTodo,
                lockReason = todoLockReason,
                isArchived = isArchived,
                actions = projectSessionViewModel.workItemsActions,
                onDismiss = sessionOverviewViewModel::closeTodoSheet,
            )
        }
        if (showCreateRoomSheet) {
            val installedBots = remember(snapshot?.bots) {
                snapshot?.bots.orEmpty().toImmutableList()
            }
            CreateRoomSheet(
                installedBots = installedBots,
                isCreating = roomThreadState.isCreating,
                onDismiss = { showCreateRoomSheet = false },
                onCreate = { name, botIds, mode ->
                    roomThreadViewModel.createRoom(name = name, botIds = botIds, mode = mode)
                },
                authExpired = homeState.authExpired,
                onReconnect = {
                    showCreateRoomSheet = false
                    push(AppDestination.Pairing)
                },
            )
        }
        LaunchedEffect(activeHost?.id, activeHost?.baseUrl) {
            usageViewModel.resetForHostChange()
            schedulesViewModel.bindHost(activeHost?.let { "${it.id}|${it.baseUrl}" })
        }
    }
}

private data class LiveSurfaceOverviewSummary(
    val sessionId: String? = null,
    val available: Boolean = false,
    val activeDeviceName: String? = null,
)

internal data class OverviewMirrorReturnTarget(
    val hostKey: String,
    val sessionId: String,
)

internal fun captureOverviewMirrorReturnTarget(
    sheetOpen: Boolean,
    hostKey: String?,
    sessionId: String?,
    offline: Boolean,
): OverviewMirrorReturnTarget? {
    if (!sheetOpen || offline || hostKey.isNullOrBlank() || sessionId.isNullOrBlank()) return null
    return OverviewMirrorReturnTarget(hostKey = hostKey, sessionId = sessionId)
}

internal fun shouldReopenOverviewAfterMirrorClose(
    savedTarget: OverviewMirrorReturnTarget?,
    currentHostKey: String?,
    currentSessionId: String,
    offline: Boolean,
    hostResourcesOffline: Boolean,
): Boolean {
    if (savedTarget == null || offline || hostResourcesOffline || currentHostKey.isNullOrBlank()) return false
    return savedTarget.hostKey == currentHostKey && savedTarget.sessionId == currentSessionId
}

internal fun resolvePreservedProjectMode(
    cachedMatchFound: Boolean,
    cachedProjectMode: ProjectMode?,
    sameSession: Boolean,
    existingProjectMode: ProjectMode?,
): ProjectMode? = when {
    cachedMatchFound -> cachedProjectMode
    sameSession -> existingProjectMode
    else -> null
}

internal data class ServiceTierTransition(
    val nextTier: String?,
    val shouldPersist: Boolean,
)

internal fun resolveServiceTierTransition(
    prevSelected: ChatModelOption?,
    prevSessionTier: String?,
    nextSelection: ChatModelOption?,
): ServiceTierTransition {
    val prevTierRaw = when {
        prevSelected == null -> prevSessionTier
        prevSelected.clearServiceTier -> null
        prevSelected.serviceTier != null -> prevSelected.serviceTier
        else -> prevSessionTier
    }
    val nextTierRaw = when {
        nextSelection == null -> prevTierRaw
        nextSelection.clearServiceTier -> null
        nextSelection.serviceTier != null -> nextSelection.serviceTier
        else -> prevTierRaw
    }
    val normPrev = normalizeServiceTierId(prevTierRaw)
    val normNext = normalizeServiceTierId(nextTierRaw)
    val explicitChange = nextSelection != null &&
        (nextSelection.clearServiceTier || nextSelection.serviceTier != null)
    return ServiceTierTransition(
        nextTier = normNext,
        shouldPersist = explicitChange && normNext != normPrev,
    )
}

internal class ServiceTierSaveCoordinator {
    private var latestSeq: Long = 0L
    private var pendingTier: String? = null
    private var hasPending: Boolean = false
    private var workerJob: Job? = null

    fun submit(
        scope: CoroutineScope,
        nextTier: String?,
        save: suspend (String?) -> Result<*>,
        onApplied: (String?) -> Unit,
    ) {
        latestSeq += 1L
        pendingTier = nextTier
        hasPending = true
        if (workerJob?.isActive == true) {
            return
        }
        workerJob = scope.launch {
            try {
                while (hasPending) {
                    val dispatchSeq = latestSeq
                    val dispatchTier = pendingTier
                    hasPending = false
                    val result = save(dispatchTier)
                    if (dispatchSeq == latestSeq && result.isSuccess) {
                        onApplied(dispatchTier)
                    }
                }
            } finally {
                workerJob = null
            }
        }
    }
}

internal suspend fun CoroutineScope.collectInboxEffects(
    effects: Flow<InboxUiEffect>,
    snackbarHostState: SnackbarHostState,
    onRefreshApprovals: () -> Unit,
    onOpenApproval: (String) -> Unit,
) {
    var snackbarJob: Job? = null
    effects.collect { effect ->
        when (effect) {
            is InboxUiEffect.ShowMessage -> {
                snackbarJob?.cancel()
                snackbarHostState.currentSnackbarData?.dismiss()
                snackbarJob = launch {
                    snackbarHostState.showAgentFlowSnackbar(
                        message = effect.message,
                        tone = if (effect.isError || effect.isRefusal) SnackbarTone.ERROR else SnackbarTone.SUCCESS,
                        duration = SnackbarDuration.Short,
                    )
                }
            }
            is InboxUiEffect.OpenApproval -> onOpenApproval(effect.approvalId)
            InboxUiEffect.RefreshApprovals -> onRefreshApprovals()
            is InboxUiEffect.ExecuteDecision,
            is InboxUiEffect.ExecuteOutboundSend,
            is InboxUiEffect.CheckOutboundSend,
            -> Unit
        }
    }
}
