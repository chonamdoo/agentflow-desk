package com.agentflow.mobile.ui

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
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.ui.NavDisplay
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.dismissTransientSuccessSnackbar
import com.agentflow.mobile.core.designsystem.components.showAgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.MessageDelivery
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.NotificationProjection
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaResumeAnchor
import com.agentflow.mobile.core.model.lastSent
import com.agentflow.mobile.domain.mvi.ConnectionUiEffect
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiEffect
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.ChatStart
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.navigation.SettingsStart
import com.agentflow.mobile.navigation.ShellAction
import com.agentflow.mobile.navigation.TopLevelTab
import com.agentflow.mobile.navigation.dispatchShell
import com.agentflow.mobile.navigation.ensureShellRoot
import com.agentflow.mobile.navigation.followActiveHost
import com.agentflow.mobile.navigation.isChatRoot
import com.agentflow.mobile.navigation.isSameHostPairing
import com.agentflow.mobile.navigation.openWorkTask
import com.agentflow.mobile.navigation.rememberSettingsCloseFor
import com.agentflow.mobile.navigation.resolveChatStart
import com.agentflow.mobile.navigation.returnToPm
import com.agentflow.mobile.navigation.shellUiState
import com.agentflow.mobile.navigation.showChat
import com.agentflow.mobile.navigation.waitsForSend
import com.agentflow.mobile.ui.components.AskAside
import com.agentflow.mobile.ui.screens.AppReleaseUpdateScreen
import com.agentflow.mobile.ui.screens.AppUpdateHomeNoticeBanner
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
import com.agentflow.mobile.ui.screens.SideChatUi
import com.agentflow.mobile.ui.screens.sideChatBlockedReason
import com.agentflow.mobile.ui.screens.ThreadsScreen
import com.agentflow.mobile.ui.screens.TranscriptSearchScreen
import com.agentflow.mobile.ui.screens.USAGE_LIMIT_NOTICE
import com.agentflow.mobile.ui.screens.rememberUsageLimit
import com.agentflow.mobile.ui.screens.UsageScreen
import com.agentflow.mobile.ui.screens.canStartWithAnotherAccount
import com.agentflow.mobile.ui.screens.MobileQuickMenuSheet
import com.agentflow.mobile.ui.screens.ProjectDrawer
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.ui.screens.approvalCard
import com.agentflow.mobile.ui.screens.botApprovalCards
import com.agentflow.mobile.ui.screens.hasAuthoritativeApprovals
import com.agentflow.mobile.ui.screens.outboundSendReadState
import com.agentflow.mobile.ui.screens.resolveApprovalDetailReadState
import com.agentflow.mobile.ui.screens.visibleApprovals
import com.agentflow.mobile.ui.screens.visibleBoardCards
import com.agentflow.mobile.ui.screens.visiblePendingConfirmCount
import com.agentflow.mobile.update.AppReleaseUpdateViewModel
import com.agentflow.mobile.viewmodel.newChatStartLabel
import com.agentflow.mobile.viewmodel.BotCatalogViewModel
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.BriefingViewModel
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.DevicesViewModel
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
import com.agentflow.mobile.viewmodel.WorkTasksViewModel
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.ui.screens.FollowSessionToolApprovals
import com.agentflow.mobile.ui.screens.ChatWithoutProjects
import com.agentflow.mobile.ui.screens.FloatingConnectionStatusPill
import com.agentflow.mobile.ui.screens.HomeStatusPillAction
import com.agentflow.mobile.ui.screens.ProjectSwitchSheet
import com.agentflow.mobile.ui.screens.SessionCompactAction
import com.agentflow.mobile.ui.screens.SessionToolApprovalsSection
import com.agentflow.mobile.ui.screens.WorkTasksUi
import com.agentflow.mobile.ui.screens.lastQuestionId
import com.agentflow.mobile.ui.screens.workActionsBlockedReason
import com.agentflow.mobile.viewmodel.PersonalAssistantViewModel
import com.agentflow.mobile.viewmodel.ProjectOverviewViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.QaAndHostViewModel
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import com.agentflow.mobile.viewmodel.SchedulesViewModel
import com.agentflow.mobile.viewmodel.SessionRecoveryViewModel
import com.agentflow.mobile.viewmodel.SettingsViewModel
import com.agentflow.mobile.viewmodel.SideChatViewModel
import com.agentflow.mobile.viewmodel.UsageViewModel
import com.agentflow.mobile.viewmodel.GitWorkViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import com.agentflow.mobile.viewmodel.ThinkMemoViewModel
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.delay

internal fun HomeUiState.actionScope(reported: String): String = when {
    activeHost == null || authExpired || connectionLost || errorMessage != null -> MobileScope.MOBILE_READONLY.wire
    MobileScope.isMobileOwner(reported) && !MobileScope.isMobileOwner(activeHost?.scope) -> MobileScope.MOBILE_READONLY.wire
    else -> reported
}

@Composable
fun AgentFlowAppShell(
    incomingPairingUri: String?,
    onPairingUriConsumed: () -> Unit,
    incomingQaAnchor: QaResumeAnchor? = null,
    onQaAnchorConsumed: () -> Unit = {},
    incomingNotificationRoute: com.agentflow.mobile.core.model.NotificationDeepLinkGateState.ReadyToRoute? = null,
    onNotificationTargetConsumed: () -> Unit = {},
    onRequestBiometric: (title: String, subtitle: String, onResult: (Boolean) -> Unit) -> Unit,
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
    val thinkMemoViewModel: ThinkMemoViewModel = hiltViewModel()
    val usageViewModel: UsageViewModel = hiltViewModel()
    val incidentsViewModel: IncidentsViewModel = hiltViewModel()
    val settingsViewModel: SettingsViewModel = hiltViewModel()
    val workspace: WorkspaceViewModel = hiltViewModel()
    val gitWork: GitWorkViewModel = hiltViewModel()
    val devicesViewModel: DevicesViewModel = hiltViewModel()
    val qaViewModel: QaAndHostViewModel = hiltViewModel()
    val botCatalogViewModel: BotCatalogViewModel = hiltViewModel()
    val sessionRecoveryViewModel: SessionRecoveryViewModel = hiltViewModel()
    val roomThreadViewModel: RoomThreadViewModel = hiltViewModel()
    val projectSessionViewModel: ProjectSessionViewModel = hiltViewModel()
    val healthStudioViewModel: HealthStudioViewModel = hiltViewModel()
    val schedulesViewModel: SchedulesViewModel = hiltViewModel()
    val appReleaseUpdateViewModel: AppReleaseUpdateViewModel = hiltViewModel()
    val personalAssistantViewModel: PersonalAssistantViewModel = hiltViewModel()
    val botParityViewModel: BotParityViewModel = hiltViewModel()
    val sessionParityViewModel: SessionParityViewModel = hiltViewModel()
    val workTasksViewModel: WorkTasksViewModel = hiltViewModel()
    val afParityViewModel: AfParityViewModel = hiltViewModel()
    val sideChatViewModel: SideChatViewModel = hiltViewModel()
    val sideAnswersViewModel: SessionParityViewModel = hiltViewModel(key = "side-chat")
    val projectOverviewViewModel: ProjectOverviewViewModel = hiltViewModel()

    var showCreateRoomSheet by remember { mutableStateOf(false) }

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
    val incidentsState by incidentsViewModel.state.collectAsStateWithLifecycle()
    val prefs by settingsViewModel.prefs.collectAsStateWithLifecycle()
    val accountFailoverState by settingsViewModel.accountFailover.collectAsStateWithLifecycle()
    val activeFailoverToast by settingsViewModel.activeFailoverToast.collectAsStateWithLifecycle()
    val activeLimitNotice by settingsViewModel.activeLimitNotice.collectAsStateWithLifecycle()
    val limitStops by settingsViewModel.limitStops.collectAsStateWithLifecycle()
    val devicesState by devicesViewModel.state.collectAsStateWithLifecycle()
    val qaState by qaViewModel.state.collectAsStateWithLifecycle()
    val personalAssistantState by personalAssistantViewModel.state.collectAsStateWithLifecycle()
    val botParityState by botParityViewModel.state.collectAsStateWithLifecycle()
    val sessionParityState by sessionParityViewModel.state.collectAsStateWithLifecycle()
    val sideChatState by sideChatViewModel.state.collectAsStateWithLifecycle()
    val workTasksState by workTasksViewModel.state.collectAsStateWithLifecycle()
    val sideAnswersState by sideAnswersViewModel.state.collectAsStateWithLifecycle()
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

    val nowMs by produceState(System.currentTimeMillis()) {
        while (true) {
            value = System.currentTimeMillis()
            delay(30_000)
        }
    }
    val speaker = rememberSpeaker()

    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle, homeViewModel, qaViewModel) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_START -> {
                    homeViewModel.setForeground(true)
                    qaViewModel.reloadOnForegroundResume()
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
        }
    }

    LaunchedEffect(haltState.estop.active) { personalAssistantViewModel.onEstopChanged(haltState.estop.active) }
    LaunchedEffect(settingsViewModel) {
        settingsViewModel.estopChanges.collect { active ->
            personalAssistantViewModel.onEstopChanged(active)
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

    LaunchedEffect(incomingPairingUri) {
        if (!incomingPairingUri.isNullOrBlank()) {
            connectionViewModel.handleIncomingDeepLink(incomingPairingUri)
            backStack.clear()
            backStack.add(AppDestination.Home)
            backStack.add(AppDestination.Pairing)
            onPairingUriConsumed()
        }
    }

    LaunchedEffect(incomingQaAnchor) {
        val anchor = incomingQaAnchor ?: return@LaunchedEffect
        qaViewModel.openDetail(
            afRun = anchor.afRun,
            requestId = anchor.requestId,
            attempt = anchor.attempt,
            platform = anchor.platform,
        )
        backStack.clear()
        backStack.add(AppDestination.Home)
        backStack.add(AppDestination.QaList)
        backStack.add(
            AppDestination.QaDetail(
                afRun = anchor.afRun,
                requestId = anchor.requestId,
                attempt = anchor.attempt,
                platform = anchor.platform?.wire,
            ),
        )
        onQaAnchorConsumed()
    }

    LaunchedEffect(incomingNotificationRoute) {
        val route = incomingNotificationRoute ?: return@LaunchedEffect
        val target = route.request.target
        if (target is com.agentflow.mobile.core.model.NotificationDeepLinkTarget.QaDetail) {
            val anchor = target.anchor
            qaViewModel.openDetail(
                afRun = anchor.afRun,
                requestId = anchor.requestId,
                attempt = anchor.attempt,
                platform = anchor.platform,
            )
        }
        dispatch(ShellAction.Notification(target))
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
        inboxViewModel.effects.collect { effect ->
            when (effect) {
                is InboxUiEffect.ShowMessage -> {
                    snackbarHostState.currentSnackbarData?.dismiss()
                    snackbarHostState.showAgentFlowSnackbar(
                        message = effect.message,
                        tone = if (effect.isError || effect.isRefusal) SnackbarTone.ERROR else SnackbarTone.SUCCESS,
                        duration = SnackbarDuration.Short,
                    )
                }
                is InboxUiEffect.OpenApproval -> {
                    homeViewModel.refresh()
                    push(AppDestination.Approval(effect.approvalId))
                }
                InboxUiEffect.RefreshApprovals -> homeViewModel.refresh()
                is InboxUiEffect.ExecuteDecision,
                is InboxUiEffect.ExecuteOutboundSend,
                is InboxUiEffect.CheckOutboundSend,
                -> Unit
            }
        }
    }
    LaunchedEffect(connectionViewModel) {
        connectionViewModel.effects.collect { effect ->
            if (effect is ConnectionUiEffect.Notify) {
                snackbarHostState.currentSnackbarData?.dismiss()
                snackbarHostState.showAgentFlowSnackbar(
                    message = effect.message,
                    tone = if (effect.isError) SnackbarTone.ERROR else SnackbarTone.SUCCESS,
                )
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
    val visibleBoardCards = remember(snapshot?.boardCards, approvalsAuthoritative) {
        visibleBoardCards(snapshot?.boardCards.orEmpty(), approvalsAuthoritative)
    }
    val visibleApprovals = remember(snapshot?.approvals, approvalsAuthoritative) {
        visibleApprovals(snapshot?.approvals.orEmpty(), approvalsAuthoritative)
    }
    val pendingConfirmCount = remember(snapshot?.boardCards, approvalsAuthoritative) {
        visiblePendingConfirmCount(snapshot?.boardCards.orEmpty(), approvalsAuthoritative)
    }
    val activeHost = homeState.activeHost
    val connected = activeHost != null
    val realtimeConnected = connected && !homeState.authExpired
    val actionScope = homeState.actionScope(qaState.activeScope)
    val allowEdit = MobileScope.isMobileOwner(actionScope)
    val openSession: (String, String) -> Unit = { id, title -> push(AppDestination.ProjectSession(id, title)) }
    var newChat by rememberSaveable { mutableStateOf(false) }
    var overallChat by rememberSaveable { mutableStateOf(false) }
    var lastHost by remember { mutableStateOf(activeHost) }
    var lastAuthExpired by remember { mutableStateOf(false) }
    LaunchedEffect(activeHost, homeState.authExpired) {
        workspace.forgetNotesOutside(activeHost?.takeUnless { homeState.authExpired })
        val hostIdentityChanged = !isSameHostPairing(lastHost, activeHost)
        val authJustExpired = homeState.authExpired && !lastAuthExpired
        if (lastHost != activeHost || homeState.authExpired) {
            if (hostIdentityChanged || authJustExpired) {
                briefingViewModel.resetConnection()
                botLiveViewModel.resetConnection()
                projectSessionViewModel.resetConnection()
                roomThreadViewModel.resetConnection()
            } else {
                briefingViewModel.syncSession(false, null)
            }
            if (hostIdentityChanged) {
                newChat = false
                overallChat = false
            }
            backStack.followActiveHost(lastHost, activeHost)
            lastHost = activeHost
        }
        lastAuthExpired = homeState.authExpired
    }
    LaunchedEffect(activeHost?.id, activeHost?.baseUrl, homeState.authExpired) {
        settingsViewModel.resetAccountFailoverForConnectionChange()
        settingsViewModel.syncRealtime(realtimeConnected)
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
    val projectTabSelection = key(activeHost?.id, realtimeConnected, backStack.firstOrNull() == AppDestination.Projects()) {
        rememberSaveable { mutableStateOf<String?>(null) }
    }
    val directoryHost = activeHost?.takeIf {
        allowEdit &&
            !homeState.authExpired &&
            !homeState.connectionLost &&
            !homeState.isHostOffline &&
            snapshot?.estop?.active != true &&
            effectiveHostStatus?.mode != com.agentflow.mobile.core.model.HostMode.QUARANTINE &&
            effectiveHostStatus?.mode != com.agentflow.mobile.core.model.HostMode.ADOPTING
    }
    val composerDirectorySource = remember(directoryHost, usageViewModel) {
        directoryHost?.let { host ->
            com.agentflow.mobile.ui.components.ComposerDirectorySource(
                hostId = host.id,
                baseUrl = host.baseUrl,
                pairedAt = host.pairedAtEpochMs,
            ) { target, skills ->
                usageViewModel.composerDirectory(host, target, skills)
            }
        }
    }
    val newChatAccounts = if (allowEdit && accountFailoverState.allowConversationAccountSwitch) {
        accountFailoverState.selectedNewChatAccounts
    } else {
        emptyMap()
    }
    var switchingProject by remember { mutableStateOf(false) }
    val chatProjects = workspaceSnapshot?.projects.orEmpty()
    fun showChat(sessionId: String, projectName: String) {
        newChat = false
        overallChat = false
        snackbarHostState.dismissTransientSuccessSnackbar()
        backStack.showChat(AppDestination.ProjectSession(sessionId, projectName))
    }
    fun waits(projectId: String?, opens: List<RegisteredProject> = emptyList()): Boolean =
        briefingViewModel.state.value.let { waitsForSend(projectId, it.isSending, it.selectedProjectId, opens) }
    fun startNewChat(projectId: String) {
        if (waits(projectId)) return
        newChat = true
        overallChat = false
        if (!briefingViewModel.state.value.isSending) briefingViewModel.dismissProjectRequestCard()
        briefingViewModel.selectProjectTarget(projectId)
        activeHost?.let { workspace.rememberChat(it, projectId, null) }
        selectTab(TopLevelTab.CHAT)
    }
    fun openOverallChat() {
        if (waits(null)) return
        newChat = false
        overallChat = true
        if (!briefingViewModel.state.value.isSending) briefingViewModel.dismissProjectRequestCard()
        briefingViewModel.selectProjectTarget(null)
        selectTab(TopLevelTab.CHAT)
    }
    fun openChat(start: ChatStart?): Boolean {
        val session = start?.session
        when {
            start == null -> return false
            session == null -> if (waits(start.project.projectId)) return false else startNewChat(start.project.projectId)
            else -> showChat(session.sessionId, start.project.name)
        }
        return true
    }
    fun switchToProject(projectId: String) {
        if (!openChat(resolveChatStart(chatProjects.filter { it.projectId == projectId }, null))) startNewChat(projectId)
    }
    fun openLastChat(): Boolean =
        activeHost != null && lastHost == activeHost && openChat(resolveChatStart(chatProjects, workspace.lastChat(activeHost)))
    fun selectChat() {
        if (backStack.isChatRoot()) return
        if (newChat || overallChat || !openLastChat()) selectTab(TopLevelTab.CHAT)
    }
    val atHomeRoot = backStack.singleOrNull() == AppDestination.Home
    LaunchedEffect(atHomeRoot, chatProjects, newChat, overallChat, briefingState.selectedProjectId, activeHost, lastHost) {
        if (atHomeRoot && !overallChat && (!newChat || briefingViewModel.state.value.selectedProjectId == null)) openLastChat()
    }
    LaunchedEffect(atHomeRoot, briefingState.projectRequestState) {
        val delivered = briefingState.projectRequestState as? HomeProjectRequestUiState.Delivered
        if (atHomeRoot && delivered != null) {
            briefingViewModel.dismissProjectRequestCard()
            homeViewModel.refresh()
            showChat(delivered.sessionId, delivered.projectName)
        }
    }
    if (switchingProject) {
        ProjectSwitchSheet(
            projects = chatProjects,
            selectedId = chatProjects.firstOrNull { project ->
                project.allSessions.any { it.sessionId == (currentKey as? AppDestination.ProjectSession)?.sessionId }
            }?.projectId,
            onSelect = { id ->
                switchingProject = false
                if (id == null) openOverallChat() else switchToProject(id)
            },
            onDismiss = { switchingProject = false },
            allSelected = false,
            waits = { waitsForSend(it, briefingState.isSending, briefingState.selectedProjectId, chatProjects) },
        )
    }
    val chatStatusPill = HomeBriefingHelpers.resolveTopStatusPill(
        contentState = HomeContentState.from(homeState),
        estopActive = snapshot?.estop?.active == true,
        pendingConfirmCount = pendingConfirmCount,
        hostStatus = effectiveHostStatus,
        isOffline = homeState.isHostOffline,
    )
    val chatStatus: @Composable () -> Unit = {
        FloatingConnectionStatusPill(
            pill = chatStatusPill,
            onClick = {
                when (chatStatusPill.action) {
                    HomeStatusPillAction.OPEN_HALT -> push(AppDestination.GlobalHalt)
                    HomeStatusPillAction.OPEN_PAIRING -> push(AppDestination.Pairing)
                    HomeStatusPillAction.RETRY -> homeViewModel.refresh()
                    HomeStatusPillAction.OPEN_HOST_DETAIL -> push(AppDestination.HostModeDetail)
                    HomeStatusPillAction.OPEN_APPROVALS -> selectTab(TopLevelTab.APPROVALS)
                    HomeStatusPillAction.OPEN_QA -> {
                        qaViewModel.loadRequests()
                        push(AppDestination.QaList)
                    }
                    HomeStatusPillAction.OPEN_SETTINGS -> push(AppDestination.Settings())
                }
            },
        )
    }
    val updateNotice: @Composable () -> Unit = {
        val release = appReleaseUpdateState.availableRelease
        if (appReleaseUpdateState.shouldShowHomeNotice && release != null) {
            AppUpdateHomeNoticeBanner(
                versionName = release.versionName,
                onOpenUpdates = { push(AppDestination.AppUpdates) },
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
            )
        }
    }
    val shellDrawer: @Composable (ProjectDrawer, () -> Unit, () -> Unit) -> Unit = { initial, onOpenProjects, dismiss ->
        MobileQuickMenuSheet(
            statusPill = null,
            initiallyRecent = initial == ProjectDrawer.RECENT,
            projects = chatProjects,
            onSearch = { dismiss(); push(AppDestination.Search) },
            onSession = { project, session -> dismiss(); showChat(session.sessionId, project.name) },
            onOpenApprovals = { dismiss(); selectTab(TopLevelTab.APPROVALS) },
            onOpenBots = { dismiss(); push(AppDestination.Bots) },
            onSelect = { id -> dismiss(); startNewChat(id) },
            waits = { waitsForSend(it, briefingState.isSending, briefingState.selectedProjectId) },
            unreadCount = unread,
            pendingQaCount = qaState.pendingApprovalCount,
            estopActive = snapshot?.estop?.active == true,
            onDismiss = dismiss,
            onOpenProjects = { dismiss(); onOpenProjects() },
            onOpenQaList = { dismiss(); qaViewModel.loadRequests(); push(AppDestination.QaList) },
            onOpenNotifications = { dismiss(); push(AppDestination.Notifications) },
            onOpenHalt = { dismiss(); push(AppDestination.GlobalHalt) },
            onOpenSettings = { dismiss(); push(AppDestination.Settings()) },
            onOpenPairing = { dismiss(); push(AppDestination.Pairing) },
        )
    }
    ShellScreen(
        state = shellUiState(
            currentKey,
            pendingConfirmCount,
            projectDetail = workspaceSnapshot != null && projectTabSelection.value != null,
            chatRoot = backStack.isChatRoot(),
        ),
        onAction = { action ->
            if (action == ShellAction.SelectTab(TopLevelTab.CHAT)) selectChat() else dispatch(action)
        },
        snackbarHostState = snackbarHostState,
    ) { splitProjects ->
        Box(Modifier.fillMaxSize()) {
            androidx.compose.runtime.CompositionLocalProvider(
                com.agentflow.mobile.ui.components.LocalMobileMenu provides com.agentflow.mobile.ui.components.MobileMenuActions(
                    host = activeHost?.takeUnless { homeState.authExpired || homeState.connectionLost },
                    onUsage = { push(AppDestination.Usage) },
                    onScope = { push(AppDestination.Scope) },
                    onBots = { push(AppDestination.Bots) },
                    onSchedule = { push(AppDestination.Schedules) },
                    onOperations = { push(AppDestination.HealthStudio) },
                    onProjectTool = { push(AppDestination.Projects(it)) },
                    onSettingsTool = { push(AppDestination.Settings(it)) },
                    readLimits = usageViewModel::subscriptionLimits,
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
                com.agentflow.mobile.ui.components.LocalProviderDirectory provides (snapshot?.providers ?: ProviderDirectory()),
                LocalSpeaker provides speaker,
            ) {
            NavDisplay(
                backStack = backStack,
                onBack = { pop() },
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
                    if (workspaceSnapshot != null && activeProjects.isEmpty()) {
                        var drawer by remember { mutableStateOf<ProjectDrawer?>(null) }
                        drawer?.let { shellDrawer(it, { selectTab(TopLevelTab.PROJECTS) }) { drawer = null } }
                        Column(modifier = Modifier.fillMaxSize()) {
                            updateNotice()
                            ChatWithoutProjects(
                                onOpenDrawer = { drawer = ProjectDrawer.MENU },
                                onOpenProjects = { selectTab(TopLevelTab.PROJECTS) },
                                status = chatStatus,
                            )
                        }
                        return@entry
                    }
                    Column(modifier = Modifier.fillMaxSize()) {
                        updateNotice()
                        BriefingScreen(
                            home = homeState,
                            state = briefingState,
                            unreadCount = unread,
                            pendingConfirmCount = pendingConfirmCount,
                            estopActive = snapshot?.estop?.active == true,
                            nowMs = nowMs,
                            onEdit = briefingViewModel::edit,
                            onSend = { sid ->
                                briefingViewModel.send(
                                    sid,
                                    activeProjects,
                                    newChatAccounts,
                                    settingsViewModel.holdNewChatAccounts(snapshot?.providers ?: ProviderDirectory()),
                                    snapshot?.providers ?: ProviderDirectory(),
                                )
                            },
                            newChatStart = newChatStartLabel(
                                snapshot?.providers ?: ProviderDirectory(),
                                activeProjects.firstOrNull { it.projectId == briefingState.selectedProjectId },
                                newChatAccounts,
                                accountFailoverState.slices,
                            ),
                            onRetry = {
                                homeViewModel.refresh()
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
                            onOpenSearch = { push(AppDestination.Search) },
                            showFollowUps = prefs.followUps,
                            onOpenBots = { push(AppDestination.Bots) },
                            onLoadModels = briefingViewModel::loadModels,
                            onRecentSessionLogin = briefingViewModel::recentSessionLogin,
                            onReadMaterial = briefingViewModel::recentProjectMaterial,
                            onSelectModel = briefingViewModel::selectModel,
                            projects = activeProjects,
                            onSelectProjectTarget = { id -> if (id == null) openOverallChat() else switchToProject(id) },
                            onConfirmProjectCandidate = briefingViewModel::confirmProjectCandidate,
                            onDismissProjectRequestCard = briefingViewModel::dismissProjectRequestCard,
                            onAddAttachment = briefingViewModel::addAttachment,
                            onRemoveAttachment = briefingViewModel::removeAttachment,
                            onAttachmentError = briefingViewModel::reportAttachmentError,
                            onApplyStarter = briefingViewModel::applyStarter,
                            onUndoStarter = briefingViewModel::undoStarter,
                            onDismissUndo = briefingViewModel::dismissUndo,
                            onChoiceSelected = { choice ->
                                briefingViewModel.submitChoice(snapshot?.orchestratorSessionId, choice)
                            },
                            onOpenProjectSession = { _, projectName, targetSessionId ->
                                showChat(targetSessionId, projectName)
                            },
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
                entry<AppDestination.Approvals> {
                    LaunchedEffect(activeHost?.id, realtimeConnected) {
                        if (realtimeConnected) homeViewModel.refresh()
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
                        onOpenCard = { card ->
                            when {
                                card.approvalId != null -> push(AppDestination.Approval(card.approvalId!!))
                                card.runId != null -> push(AppDestination.EvidenceDetail(card.runId!!))
                                card.sessionId != null -> push(
                                    AppDestination.ProjectSession(
                                        sessionId = card.sessionId!!,
                                        projectName = snapshot?.projects?.find { it.projectId == card.projectId }?.name.orEmpty(),
                                    ),
                                )
                            }
                        },
                        onRetry = homeViewModel::refresh,
                        onOpenPairing = { push(AppDestination.Pairing) },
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
                    )
                }
                entry<AppDestination.Search> {
                    if (activeHost != null && snapshot != null && realtimeConnected) {
                        key(activeHost.id) {
                            TranscriptSearchScreen(activeHost, snapshot.projects, workspace, ::pop, openSession) { id, name, item ->
                                push(AppDestination.ProjectSession(id, name, item))
                            }
                        }
                    } else {
                        androidx.compose.foundation.layout.Column {
                            TextButton(::pop) { Text("뒤로") }
                            if (homeState.authExpired) homeState.errorMessage?.let { Text(it) }
                            if (!realtimeConnected) TextButton({ push(AppDestination.Pairing) }) { Text("기기 연결") }
                            else TextButton(homeViewModel::refresh) { Text("목록 새로 고침") }
                        }
                    }
                }
                entry<AppDestination.Projects> { route ->
                    LaunchedEffect(activeHost, realtimeConnected) {
                        if (realtimeConnected) sessionRecoveryViewModel.load() else sessionRecoveryViewModel.clear()
                    }
                    val evidence: @Composable () -> Unit = {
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
                            )
                            push(AppDestination.ProjectSession(session.sessionId, project.name))
                        },
                        resumableSessions = recoveryState.sessions,
                        resumingSessionIds = recoveryState.resumingIds,
                        canResumeSessions = allowEdit,
                        onResumeSession = sessionRecoveryViewModel::resume,
                    )
                    }
                    if (route.start == ProjectStart.CHANGES || activeHost == null || workspaceSnapshot == null) {
                        if (route.start == ProjectStart.LIST) evidence()
                        else Column(Modifier.fillMaxSize()) {
                            BackHeader(onBack = ::pop)
                            Box(Modifier.weight(1f)) { evidence() }
                        }
                    } else key(activeHost.id) {
                        val selection = if (route.start == ProjectStart.LIST) projectTabSelection
                            else rememberSaveable { mutableStateOf<String?>(null) }
                        var drawer by remember { mutableStateOf<ProjectDrawer?>(null) }
                        fun dismiss() { drawer = null }
                        drawer?.let { initial ->
                            shellDrawer(initial, { selection.value = null }, ::dismiss)
                        }
                        LaunchedEffect(activeHost) {
                            afParityViewModel.bind(activeHost)
                        }
                        WorkspaceScreen(
                            onOpenDrawer = { drawer = it },
                            start = route.start,
                            splitProjects = splitProjects,
                            selected = selection.value,
                            onSelectProject = { selection.value = it },
                            host = activeHost,
                            snapshot = workspaceSnapshot,
                            online = homeState.errorMessage == null,
                            scope = actionScope,
                            workspace = workspace,
                            gitWork = gitWork,
                            readProjectNames = afParityViewModel::projectNamesAwait,
                            onRefresh = homeViewModel::refresh,
                            onSearch = { push(AppDestination.Search) },
                            onRequest = { id ->
                                startNewChat(id)
                            },
                            onSession = openSession,
                            onEvidence = { push(AppDestination.EvidenceDetail(it)) },
                            think = thinkMemoViewModel,
                            onModels = projectSessionViewModel::loadModels,
                            onBack = ::pop,
                            onAllWork = { push(AppDestination.Projects(ProjectStart.CHANGES)) },
                            selectedNewChatAccounts = newChatAccounts,
                            accountSlices = accountFailoverState.slices,
                            holdNewChatAccounts = { settingsViewModel.holdNewChatAccounts(snapshot?.providers ?: ProviderDirectory()) },
                            waits = { waitsForSend(it, briefingState.isSending, briefingState.selectedProjectId) },
                            onAddProjectAf = afParityViewModel::addProjectAwait,
                            loadWorkTasks = workTasksViewModel::readBoard,
                            overview = projectOverviewViewModel,
                        )
                    }
                }
                entry<AppDestination.ProjectSession> { key ->
                    val cachedMatch = remember(snapshot?.projects, key.sessionId) {
                        snapshot?.projects.orEmpty().firstNotNullOfOrNull { project ->
                            project.allSessions.firstOrNull { it.sessionId == key.sessionId }?.let { project to it }
                        }
                    }
                    LaunchedEffect(key.sessionId, key.focusItemId) {
                        projectSessionViewModel.openSession(
                            sessionId = key.sessionId,
                            projectName = cachedMatch?.first?.name ?: key.projectName,
                            cachedSession = cachedMatch?.second,
                            focusItemId = key.focusItemId,
                        )
                    }
                    val chatRoot = backStack.firstOrNull() == key
                    LaunchedEffect(activeHost, key.sessionId, cachedMatch?.first?.projectId) {
                        val project = cachedMatch?.first ?: return@LaunchedEffect
                        activeHost?.let { workspace.rememberChat(it, project.projectId, key.sessionId) }
                    }
                    var drawer by remember { mutableStateOf<ProjectDrawer?>(null) }
                    drawer?.let { shellDrawer(it, { selectTab(TopLevelTab.PROJECTS) }) { drawer = null } }
                    FollowSessionToolApprovals(
                        homeState.activeHost,
                        key.sessionId,
                        projectSessionState.takeIf { it.sessionId == key.sessionId }?.lastQuestionId,
                        projectSessionViewModel.toolApprovalChanges,
                        sessionParityViewModel,
                    )
                    val sideChatParent = key.sessionId.takeIf { !homeState.authExpired }
                    LaunchedEffect(homeState.activeHost, sideChatParent) {
                        sideChatViewModel.bind(homeState.activeHost, sideChatParent)
                    }
                    LaunchedEffect(homeState.activeHost, sideChatState.sessionId) {
                        sideAnswersViewModel.bind(homeState.activeHost, sideChatState.sessionId)
                    }
                    DisposableEffect(sideChatParent) { onDispose(sideChatViewModel::close) }
                    val pastSideChats = remember(snapshot?.projects, key.sessionId) {
                        snapshot?.projects.orEmpty().flatMap { it.sideChats }.filter { it.sideChatOf == key.sessionId }.toImmutableList()
                    }
                    val stoppedByLimit = projectSessionState.sessionId == key.sessionId &&
                        projectSessionState.messages.lastSent?.isUsageLimit == true
                    val usageLimit = rememberUsageLimit(
                        host = homeState.activeHost,
                        sessionId = key.sessionId,
                        stoppedByLimit = stoppedByLimit,
                        stop = limitStops[key.sessionId],
                        nowMs = nowMs,
                        canPickAccount = allowEdit && canStartWithAnotherAccount(
                            accounts = accountFailoverState,
                            provider = projectSessionState.session?.provider,
                            project = cachedMatch?.first,
                            providers = snapshot?.providers ?: ProviderDirectory(),
                        ),
                        workspace = workspace,
                        loadAccounts = settingsViewModel::loadAccountFailover,
                        onOpenSettings = { push(AppDestination.Settings(SettingsStart.LIMIT)) },
                    )
                    val openedSession = projectSessionState.session?.takeIf { projectSessionState.sessionId == key.sessionId && it.sessionId == key.sessionId }
                    val pmSessionId = when {
                        snapshot?.workTasksAvailable != true || homeState.authExpired -> null
                        openedSession?.parentSessionId != null -> openedSession.parentSessionId
                        openedSession?.role == "pm" -> key.sessionId
                        else -> null
                    }
                    LaunchedEffect(homeState.activeHost, pmSessionId, key.sessionId) {
                        workTasksViewModel.bind(homeState.activeHost, pmSessionId, viewingSessionId = key.sessionId)
                    }
                    DisposableEffect(lifecycle, key.sessionId) {
                        val observer = LifecycleEventObserver { _, event ->
                            when (event) {
                                Lifecycle.Event.ON_START -> projectSessionViewModel.setVisible(key.sessionId, true, key.focusItemId)
                                Lifecycle.Event.ON_STOP -> projectSessionViewModel.setVisible(key.sessionId, false)
                                else -> Unit
                            }
                        }
                        lifecycle.addObserver(observer)
                        onDispose {
                            lifecycle.removeObserver(observer)
                            projectSessionViewModel.closeSession(key.sessionId)
                        }
                    }
                    FollowNewSession(projectSessionState, key.sessionId, backStack) { homeViewModel.refresh() }
                    val sessionSynced = projectSessionState.sessionId == key.sessionId
                    val sessionOffline = homeState.isHostOffline ||
                        projectSessionState.isConnectionLost ||
                        (!homeState.authExpired && HomeBriefingHelpers.isConnectivityError(projectSessionState.errorMessage))
                    ReadFinishedAnswers(
                        screen = key.sessionId,
                        conversation = key.sessionId,
                        loaded = sessionSynced && !projectSessionState.isLoading,
                        loadEpoch = projectSessionState.historyEpoch,
                        stopped = projectSessionState.isInterrupting,
                        answers = projectAnswers(projectSessionState.messages.filter { it.delivery == MessageDelivery.SENT }),
                        prefs = prefs,
                        speaker = speaker,
                    )
                    LaunchedEffect(projectSessionState.isConnectionLost) {
                        if (!projectSessionState.isConnectionLost && homeState.isHostOffline) {
                            homeViewModel.refresh()
                        }
                    }
                    Column(modifier = Modifier.fillMaxSize()) {
                        if (chatRoot) updateNotice()
                        ProjectSessionScreen(
                            modifier = Modifier.weight(1f),
                            onOpenDrawer = if (chatRoot) ({ drawer = ProjectDrawer.MENU }) else null,
                            onSwitchProject = if (chatProjects.isNotEmpty()) ({ switchingProject = true }) else null,
                            headerStatus = chatStatus,
                            onQuoteAnswer = projectSessionViewModel::quoteAnswer,
                            onReturnToDraft = projectSessionViewModel::returnToDraft,
                            keepsReturnButton = MobileScope.isMobileOwner(activeHost?.scope),
                            usageLimit = usageLimit,
                            sideChat = if (sideChatParent != null && sideChatState.parentSessionId == sideChatParent) {
                                SideChatUi(
                                    state = sideChatState,
                                    past = pastSideChats,
                                    entry = AskAside(
                                        blockedReason = sideChatBlockedReason(
                                            snapshot?.sideChatAvailable,
                                            projectSessionState.session?.provider,
                                            snapshot?.providersWithoutReadOnly.orEmpty(),
                                        ),
                                        onOpen = sideChatViewModel::open,
                                    ),
                                    onClose = sideChatViewModel::close,
                                    onEdit = sideChatViewModel::edit,
                                    onAsk = { sideChatViewModel.ask(homeViewModel::refresh) },
                                    onShow = sideChatViewModel::show,
                                    onReload = sideChatViewModel::reload,
                                    answers = sideAnswersState,
                                    onAnswer = { requestId, answers ->
                                        sideAnswersViewModel.answerQuestion(requestId, answers, sideChatViewModel::reload)
                                    },
                                )
                            } else {
                                null
                            },
                            workTasks = if (pmSessionId != null && workTasksState.pmSessionId == pmSessionId) {
                                WorkTasksUi(
                                    state = workTasksState,
                                    nowMs = nowMs,
                                    onOpenTask = { task ->
                                        task.sessionId?.takeIf { it != key.sessionId }?.let { target ->
                                            backStack.openWorkTask(AppDestination.ProjectSession(target, key.projectName), pmSessionId)
                                        }
                                    },
                                    onOpenPm = {
                                        if (key.sessionId != pmSessionId) {
                                            backStack.returnToPm(AppDestination.ProjectSession(pmSessionId, key.projectName))
                                        }
                                    },
                                    onResume = workTasksViewModel::resume,
                                    onReload = workTasksViewModel::refresh,
                                    onReloadDetail = workTasksViewModel::reloadDetail,
                                    onAnswer = { task, requestId, answer ->
                                        workTasksViewModel.answer(task, requestId, answer, projectSessionViewModel::refresh)
                                    },
                                )
                            } else {
                                null
                            },
                            state = projectSessionState,
                            scope = if (allowEdit && sessionSynced) actionScope else MobileScope.MOBILE_READONLY.wire,
                            estopActive = snapshot?.estop?.active == true,
                            hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                            authExpired = homeState.authExpired,
                            isOffline = sessionOffline,
                            sessionSynced = sessionSynced,
                            focusItemId = key.focusItemId,
                            onEditInput = projectSessionViewModel::editInput,
                            onAddAttachment = projectSessionViewModel::addAttachment,
                            onRemoveAttachment = projectSessionViewModel::removeAttachment,
                            onAttachmentError = projectSessionViewModel::reportAttachmentError,
                            onSendMessage = projectSessionViewModel::sendMessage,
                            onChoiceSelected = projectSessionViewModel::submitChoice,
                            onInterrupt = { projectSessionViewModel.interruptTurn(key.sessionId) },
                            onLoadModels = projectSessionViewModel::loadModels,
                            onSelectModel = projectSessionViewModel::selectModel,
                            onRetry = {
                                homeViewModel.refresh()
                                projectSessionViewModel.refresh()
                            },
                            onBack = ::pop,
                            workItemsActions = projectSessionViewModel.workItemsActions,
                            starterActions = projectSessionViewModel.starterActions,
                            recallActions = projectSessionViewModel.recallActions,
                            subagentActions = projectSessionViewModel.subagentActions,
                            onOpenExistingSession = openSession,
                            compactAction = {
                                SessionCompactAction(
                                    enabled = allowEdit && sessionSynced && !sessionOffline &&
                                        snapshot?.estop?.active != true,
                                    isCompacting = sessionParityState.isCompacting,
                                    noticeMessage = sessionParityState.noticeMessage,
                                    errorMessage = sessionParityState.compactError,
                                    onCompact = {
                                        sessionParityViewModel.compactSession {
                                            projectSessionViewModel.refresh()
                                        }
                                    },
                                )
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
                            parityState = sessionParityState,
                            showsCompletionChecks = snapshot?.completionChecksAvailable == true,
                            onAnswerQuestion = if (sessionParityState.sessionId == key.sessionId) {
                                { requestId, answers ->
                                    sessionParityViewModel.answerQuestion(requestId, answers) {
                                        projectSessionViewModel.refresh()
                                        workTasksViewModel.refresh()
                                    }
                                }
                            } else {
                                null
                            },
                        )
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
                            schedulesViewModel.refresh()
                            push(AppDestination.Schedules)
                        },
                        onOpenHealthStudio = {
                            push(AppDestination.HealthStudio)
                        },
                        onOpenRoom = { room ->
                            push(AppDestination.RoomThread(room.roomId))
                        },
                        onCreateRoomClick = { showCreateRoomSheet = true },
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
                        androidx.compose.foundation.layout.Column {
                            TextButton(::pop) { Text("뒤로") }
                            if (homeState.authExpired) Text("세션이 만료되었습니다")
                            TextButton({ push(AppDestination.Pairing) }) { Text("기기 다시 연결") }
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
                        onToggleBotPaused = botCatalogViewModel::toggleBotPaused,
                        onOpenBot = { botId -> push(AppDestination.BotThread(botId)) },
                        onBack = ::pop,
                        onDeleteBot = botCatalogViewModel::deleteBot,
                        onCloseSettings = backStack.rememberSettingsCloseFor(AppDestination.BotCatalog),
                    )
                }
                entry<AppDestination.Schedules> {
                    LaunchedEffect(connected) {
                        if (connected) {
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
                        onDeleteRoutine = schedulesViewModel::deleteRoutine,
                        onRunRoutineNow = schedulesViewModel::runRoutineNow,
                        onOpenBot = { botId -> push(AppDestination.BotThread(botId)) },
                        onBack = ::pop,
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
                        personalAssistantViewModel.onScreenVisible()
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
                    val onOpenQaDetail = remember(qaViewModel, backStack) {
                        { req: com.agentflow.mobile.core.model.QaRequest ->
                            val latestAttempt = req.attemptNumbers().maxOrNull()
                            qaViewModel.openDetail(req.afRun, req.requestId, latestAttempt)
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
                    LaunchedEffect(activeHost, key.botId) {
                        botParityViewModel.bind(activeHost, key.botId)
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
                        onSubmitForm = onSubmitForm,
                        onEditChatInput = botLiveViewModel::editChatInput,
                        onAddChatAttachment = botLiveViewModel::addChatAttachment,
                        onRemoveChatAttachment = botLiveViewModel::removeChatAttachment,
                        onChatAttachmentError = botLiveViewModel::reportChatAttachmentError,
                        onSendChatMessage = onSendChatMessage,
                        onToggleDeepDrill = botLiveViewModel::toggleDeepDrill,
                        onLoadModels = botLiveViewModel::loadChatModels,
                        onSelectModel = botLiveViewModel::selectChatModel,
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
                        onRunRoutineNow = onRunRoutineNow,
                        onResolveWorkflowHandoff = onResolveWorkflowHandoff,
                        qaRequests = botQaRequests,
                        isMutatingQa = qaState.isMutating,
                        onApproveQa = qaViewModel::approve,
                        onDiscardQa = onDiscardQa,
                        onRerunQaPlatform = qaViewModel::rerun,
                        onOpenQaDetail = onOpenQaDetail,
                        resumableSessions = recoveryState.sessions,
                        resumingSessionIds = recoveryState.resumingIds,
                        onResumeSession = sessionRecoveryViewModel::resume,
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
                                    onConfirmDecision = botParityViewModel::confirmDecision,
                                    onEditMemoryDraft = botParityViewModel::editMemoryDraft,
                                    onSaveMemoryDraft = botParityViewModel::saveMemoryDraft,
                                    onApproveMemory = botParityViewModel::approveMemoryProposal,
                                    onForgetMemory = botParityViewModel::forgetMemory,
                                    onToggleChecklistItem = botParityViewModel::toggleChecklistItem,
                                    onSelectChecklistBlock = botParityViewModel::selectChecklistBlock,
                                )
                            }
                        } else {
                            null
                        },
                    )
                }
                entry<AppDestination.Settings> { route ->
                    val activeHostUrl = homeState.activeHost?.baseUrl
                    LaunchedEffect(activeHostUrl) {
                        if (activeHostUrl != null) {
                            connectionViewModel.probeActiveHost()
                            settingsViewModel.loadAccountFailover()
                        }
                    }
                    val reachable = (snapshot != null && homeState.errorMessage == null) ||
                        connectionState.isHostReachable(activeHostUrl)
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
                            personalAssistantViewModel.refreshAll()
                            push(AppDestination.PersonalAssistant)
                        },
                        onOpenReference = { push(AppDestination.Reference(it)) },
                        onOpenPairing = { push(AppDestination.Pairing) },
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
                    )
                }
                entry<AppDestination.Reference> { key ->
                    val counts = BoardProjection.ongoingCounts(visibleBoardCards)
                    ReferenceScreen(key.page, BoardProjection.ongoingText(counts.working, counts.needsYou), ::pop, onCloseSettings = backStack.rememberSettingsCloseFor(key))
                }
                entry<AppDestination.Scope> { ScopeScreen(homeState.activeHost, ::pop, onCloseSettings = backStack.rememberSettingsCloseFor(AppDestination.Scope)) }
                entry<AppDestination.Usage> {
                    LaunchedEffect(activeHost) { usageViewModel.load() }
                    key(activeHost?.id) {
                        UsageScreen(usageState, nowMs, usageViewModel::load, ::pop, onCloseSettings = backStack.rememberSettingsCloseFor(AppDestination.Usage), onBudget = if (activeHost != null && allowEdit) {
                            { limit -> workspace.apply(activeHost, com.agentflow.mobile.domain.repository.WorkspaceEdit.DailyAlert(limit)) }
                        } else null)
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
                            qaViewModel.openDetail(req.afRun, req.requestId, latestAttempt)
                            push(AppDestination.QaDetail(req.afRun, req.requestId, latestAttempt))
                        },
                        onBack = ::pop,
                    )
                }
                entry<AppDestination.QaDetail> { key ->
                    LaunchedEffect(key.requestId, key.attempt) {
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
                            onClose = {
                                connectionViewModel.restartPairing()
                                homeViewModel.refresh()
                                pop()
                            },
                        ),
                    )
                }
            },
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
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .padding(AgentFlowSpacing.s4u),
                )
            }
        }
    }

    val limitedHere = activeLimitNotice != null &&
        activeLimitNotice?.sessionId == (currentKey as? AppDestination.ProjectSession)?.sessionId
    LaunchedEffect(limitedHere) { if (limitedHere) settingsViewModel.dismissLimitNotice() }
    activeLimitNotice?.takeIf { USAGE_LIMIT_NOTICE && !limitedHere }?.let { limitNotice ->
        LimitNoticeDialog(
            notice = limitNotice,
            providers = snapshot?.providers ?: ProviderDirectory(),
            nowMs = nowMs,
            hasCard = snapshot?.projects.orEmpty().any { project -> project.sessions.any { it.sessionId == limitNotice.sessionId } },
            onOpenSettings = {
                settingsViewModel.dismissLimitNotice()
                push(AppDestination.Settings(SettingsStart.LIMIT))
            },
            onDismiss = settingsViewModel::dismissLimitNotice,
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
        )
    }
}
