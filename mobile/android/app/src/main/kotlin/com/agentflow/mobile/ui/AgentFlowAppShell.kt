package com.agentflow.mobile.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.NavigationRailItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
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
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.unit.dp
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.ui.NavDisplay
import com.agentflow.mobile.core.designsystem.components.AgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.TabSpec
import com.agentflow.mobile.core.designsystem.components.dismissTransientSuccessSnackbar
import com.agentflow.mobile.core.designsystem.components.showAgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.NotificationProjection
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaResumeAnchor
import com.agentflow.mobile.domain.mvi.ConnectionUiEffect
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiEffect
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.MobileShortcut
import com.agentflow.mobile.navigation.TopLevelTab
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
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.QaDetailScreen
import com.agentflow.mobile.ui.screens.QaListScreen
import com.agentflow.mobile.ui.screens.ReferenceScreen
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.ui.screens.SchedulesScreen
import com.agentflow.mobile.ui.screens.ScopeScreen
import com.agentflow.mobile.ui.screens.SettingsScreen
import com.agentflow.mobile.ui.screens.StopHandoffScreen
import com.agentflow.mobile.ui.screens.ThreadsScreen
import com.agentflow.mobile.ui.screens.TranscriptSearchScreen
import com.agentflow.mobile.ui.screens.UsageScreen
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.ui.screens.hasAuthoritativeApprovals
import com.agentflow.mobile.ui.screens.resolveApprovalDetailReadState
import com.agentflow.mobile.ui.screens.visibleApprovals
import com.agentflow.mobile.ui.screens.visibleBoardCards
import com.agentflow.mobile.ui.screens.visiblePendingConfirmCount
import com.agentflow.mobile.update.AppReleaseUpdateViewModel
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
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.QaAndHostViewModel
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import com.agentflow.mobile.viewmodel.SchedulesViewModel
import com.agentflow.mobile.viewmodel.SessionRecoveryViewModel
import com.agentflow.mobile.viewmodel.SettingsViewModel
import com.agentflow.mobile.viewmodel.UsageViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.delay

private val tabIcons = mapOf(
    TopLevelTab.HOME to DsIcons.TabHome,
    TopLevelTab.APPROVALS to DsIcons.TabApprovals,
    TopLevelTab.PROJECTS to DsIcons.TabProjects,
    TopLevelTab.BOTS to DsIcons.TabBots,
)

internal val mobileDockTabs = listOf(TopLevelTab.HOME, TopLevelTab.APPROVALS, TopLevelTab.PROJECTS)

internal fun buildTopLevelTabSpecs(pendingConfirmCount: Int): List<TabSpec> =
    mobileDockTabs.map { tab ->
        TabSpec(
            label = tab.labelKo,
            icon = tabIcons.getValue(tab),
            badgeCount = if (tab == TopLevelTab.APPROVALS) pendingConfirmCount else 0,
        )
    }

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
    val tokens = AgentFlowTokens.colors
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
    val qaViewModel: QaAndHostViewModel = hiltViewModel()
    val botCatalogViewModel: BotCatalogViewModel = hiltViewModel()
    val sessionRecoveryViewModel: SessionRecoveryViewModel = hiltViewModel()
    val roomThreadViewModel: RoomThreadViewModel = hiltViewModel()
    val projectSessionViewModel: ProjectSessionViewModel = hiltViewModel()
    val healthStudioViewModel: HealthStudioViewModel = hiltViewModel()
    val schedulesViewModel: SchedulesViewModel = hiltViewModel()
    val appReleaseUpdateViewModel: AppReleaseUpdateViewModel = hiltViewModel()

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
    val devicesState by devicesViewModel.state.collectAsStateWithLifecycle()
    val qaState by qaViewModel.state.collectAsStateWithLifecycle()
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
    val speak = rememberSpeaker()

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
            evidenceViewModel.onSnapshot()
        }
    }

    fun push(destination: NavKey) {
        backStack.add(destination)
    }

    fun pop() {
        if (backStack.size > 1) backStack.removeAt(backStack.lastIndex)
    }

    fun selectTab(tab: TopLevelTab) {
        snackbarHostState.dismissTransientSuccessSnackbar()
        backStack.clear()
        backStack.add(tab.destination)
    }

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
        backStack.clear()
        backStack.add(AppDestination.Home)
        when (target) {
            is com.agentflow.mobile.core.model.NotificationDeepLinkTarget.Approval -> {
                backStack.add(AppDestination.Approvals)
                backStack.add(AppDestination.Approval(target.approvalId))
            }
            is com.agentflow.mobile.core.model.NotificationDeepLinkTarget.BotThread -> {
                backStack.add(AppDestination.Bots)
                backStack.add(AppDestination.BotThread(target.botId))
            }
            is com.agentflow.mobile.core.model.NotificationDeepLinkTarget.ProjectSession -> {
                backStack.add(AppDestination.Projects)
                backStack.add(AppDestination.ProjectSession(sessionId = target.sessionId, projectName = target.projectName))
            }
            is com.agentflow.mobile.core.model.NotificationDeepLinkTarget.RoomThread -> {
                backStack.add(AppDestination.Bots)
                backStack.add(AppDestination.RoomThread(target.roomId))
            }
            is com.agentflow.mobile.core.model.NotificationDeepLinkTarget.QaDetail -> {
                val anchor = target.anchor
                qaViewModel.openDetail(
                    afRun = anchor.afRun,
                    requestId = anchor.requestId,
                    attempt = anchor.attempt,
                    platform = anchor.platform,
                )
                backStack.add(AppDestination.QaList)
                backStack.add(
                    AppDestination.QaDetail(
                        afRun = anchor.afRun,
                        requestId = anchor.requestId,
                        attempt = anchor.attempt,
                        platform = anchor.platform?.wire,
                    ),
                )
            }
            com.agentflow.mobile.core.model.NotificationDeepLinkTarget.NotificationsInbox -> {
                backStack.add(AppDestination.Notifications)
            }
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
                is InboxUiEffect.ExecuteDecision -> Unit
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
    val currentTab = TopLevelTab.entries.firstOrNull { it.destination == currentKey }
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
    val rail = currentTab != null && LocalConfiguration.current.screenWidthDp >= 600
    val openSession: (String, String) -> Unit = { id, title -> push(AppDestination.ProjectSession(id, title)) }
    var lastHost by remember { mutableStateOf(activeHost) }
    var lastAuthExpired by remember { mutableStateOf(false) }
    LaunchedEffect(activeHost, homeState.authExpired) {
        val hostIdentityChanged = lastHost?.id != activeHost?.id ||
            lastHost?.baseUrl != activeHost?.baseUrl ||
            lastHost?.pairedAtEpochMs != activeHost?.pairedAtEpochMs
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
            if (lastHost != null && lastHost != activeHost && currentKey is AppDestination.ProjectSession) pop()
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

    Scaffold(
        modifier = Modifier.fillMaxSize().background(tokens.bg).onPreviewKeyEvent { event ->
            if ((!event.isCtrlPressed && !event.isMetaPressed) || event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
            val destination = when (event.key) {
                Key.K -> AppDestination.Search
                Key.Comma -> AppDestination.Settings
                Key.Two -> AppDestination.Projects
                Key.Three -> AppDestination.Home
                Key.Five -> AppDestination.Approvals
                Key.Six -> AppDestination.Bots
                else -> return@onPreviewKeyEvent false
            }
            if (destination != currentKey) push(destination)
            true
        },
        containerColor = tokens.bg,
        snackbarHost = { SnackbarHost(hostState = snackbarHostState) { AgentFlowSnackbar(it) } },
        bottomBar = {
            if (currentTab != null && !rail) {
                AgentFlowTabBar(
                    tabs = buildTopLevelTabSpecs(pendingConfirmCount),
                    selectedIndex = mobileDockTabs.indexOf(currentTab),
                    onSelect = { selectTab(mobileDockTabs[it]) },
                )
            }
        },
    ) { innerPadding ->
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .consumeWindowInsets(innerPadding)
                .imePadding(),
        ) {
            if (rail) {
                NavigationRail(containerColor = tokens.bg) {
                    TopLevelTab.entries.forEach { tab ->
                        NavigationRailItem(
                            selected = currentTab == tab,
                            onClick = { selectTab(tab) },
                            icon = { Icon(tabIcons.getValue(tab), contentDescription = null) },
                            label = { Text(tab.labelKo) },
                            colors = NavigationRailItemDefaults.colors(
                                indicatorColor = tokens.accentTint,
                                selectedIconColor = tokens.accentTintInk,
                                selectedTextColor = tokens.accentTintInk,
                                unselectedIconColor = tokens.fg3,
                                unselectedTextColor = tokens.fg3,
                            ),
                        )
                    }
                }
            }
            Box(Modifier.weight(1f)) {
            androidx.compose.runtime.CompositionLocalProvider(
                com.agentflow.mobile.ui.components.LocalMobileMenu provides com.agentflow.mobile.ui.components.MobileMenuActions(
                    host = activeHost,
                    onUsage = { push(AppDestination.Usage) },
                    onScope = { push(AppDestination.Scope) },
                    onBots = { selectTab(TopLevelTab.BOTS) },
                    onShortcut = { push(AppDestination.Shortcut(it)) },
                    onSchedule = { push(AppDestination.Schedules) },
                    onOperations = { push(AppDestination.HealthStudio) },
                    readLimits = usageViewModel::subscriptionWindows,
                ),
                com.agentflow.mobile.ui.components.LocalComposerUsage provides activeHost?.let { host ->
                    com.agentflow.mobile.ui.components.ComposerUsageSource(host.id, host.baseUrl, host.pairedAtEpochMs) { id ->
                        usageViewModel.sessionUsage(host, id)
                    }
                },
            ) {
            val showProjects: @Composable (MobileShortcut?) -> Unit = { shortcut ->
                LaunchedEffect(activeHost, realtimeConnected) {
                    if (realtimeConnected) sessionRecoveryViewModel.load() else sessionRecoveryViewModel.clear()
                }
                val evidence: @Composable () -> Unit = {
                    EvidenceListScreen(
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
                if (activeHost == null || snapshot == null || !realtimeConnected) {
                    if (shortcut == null) evidence()
                    else androidx.compose.foundation.layout.Column {
                        TextButton(::pop) { Text("뒤로") }
                        Text("프로젝트에 연결한 뒤 다시 시도해 주세요.")
                        if (!realtimeConnected) TextButton({ push(AppDestination.Pairing) }) { Text("기기 연결") }
                        else TextButton(homeViewModel::refresh) { Text("목록 새로 고침") }
                    }
                } else key(activeHost.id) {
                    WorkspaceScreen(
                        shortcut = shortcut,
                        onBackToHome = ::pop,
                        host = activeHost,
                        snapshot = snapshot,
                        online = homeState.errorMessage == null,
                        scope = actionScope,
                        workspace = workspace,
                        onRefresh = homeViewModel::refresh,
                        onSearch = { push(AppDestination.Search) },
                        onRequest = { id ->
                            briefingViewModel.selectProjectTarget(id)
                            selectTab(TopLevelTab.HOME)
                        },
                        onSession = openSession,
                        onEvidence = { push(AppDestination.EvidenceDetail(it)) },
                        onModels = projectSessionViewModel::loadModels,
                        allWork = evidence,
                    )
                }
            }
            val showSettings: @Composable (MobileShortcut?) -> Unit = { shortcut ->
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
                    shortcut = shortcut,
                    host = homeState.activeHost,
                    serverVersion = resolvedServerVersion,
                    reachable = reachable,
                    prefs = prefs,
                    onNotifications = settingsViewModel::setNotifications,
                    onReadAloud = settingsViewModel::setReadAloud,
                    onQuietHours = settingsViewModel::setQuietHours,
                    onQuietRange = settingsViewModel::setQuietRange,
                    onDisplayMode = settingsViewModel::setDisplayMode,
                    onFollowUps = settingsViewModel::setFollowUps,
                    onProjects = { push(AppDestination.Projects) },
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
                    onOpenReference = { push(AppDestination.Reference(it)) },
                    onOpenPairing = { push(AppDestination.Pairing) },
                    onSignOut = settingsViewModel::signOut,
                    devices = devicesState,
                    nowMs = nowMs,
                    onLoadDevices = devicesViewModel::load,
                    onRevokeCurrentDevice = devicesViewModel::revokeCurrent,
                    onRegisterBiometric = devicesViewModel::registerBiometricKey,
                    onBack = ::pop,
                    bots = snapshot?.bots.orEmpty(),
                    accountFailoverState = { accountFailoverState },
                    onLoadAccountFailover = settingsViewModel::loadAccountFailover,
                    onToggleAccountFailover = settingsViewModel::setAutoSwitchOnLimit,
                    onMoveBackupAccount = settingsViewModel::moveBackupAccount,
                    onAddBackupAccount = settingsViewModel::addBackupAccount,
                    onRemoveBackupAccount = settingsViewModel::removeBackupAccount,
                    projects = snapshot?.projects.orEmpty(),
                )
            }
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
                    val homeUpdateRelease = appReleaseUpdateState.availableRelease
                    Column(modifier = Modifier.fillMaxSize()) {
                        if (appReleaseUpdateState.shouldShowHomeNotice && homeUpdateRelease != null) {
                            AppUpdateHomeNoticeBanner(
                                versionName = homeUpdateRelease.versionName,
                                onOpenUpdates = { push(AppDestination.AppUpdates) },
                                modifier = Modifier
                                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
                            )
                        }
                        BriefingScreen(
                            home = homeState,
                            state = briefingState,
                            unreadCount = unread,
                            pendingConfirmCount = pendingConfirmCount,
                            estopActive = snapshot?.estop?.active == true,
                            nowMs = nowMs,
                            onEdit = briefingViewModel::edit,
                            onSend = { sid -> briefingViewModel.send(sid, activeProjects) },
                            onRetry = {
                                homeViewModel.refresh()
                                briefingViewModel.refresh()
                            },
                            onOpenSettings = { push(AppDestination.Settings) },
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
                            onOpenBots = { selectTab(TopLevelTab.BOTS) },
                            onLoadModels = briefingViewModel::loadModels,
                            onRecentSessionLogin = briefingViewModel::recentSessionLogin,
                            onReadMaterialKind = briefingViewModel::recentProjectMaterialKind,
                            onSelectModel = briefingViewModel::selectModel,
                            projects = activeProjects,
                            onSelectProjectTarget = briefingViewModel::selectProjectTarget,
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
                    BoardScreen(
                        state = homeState,
                        unreadCount = unread,
                        estopActive = snapshot?.estop?.active == true,
                        nowMs = nowMs,
                        onSelectFilter = homeViewModel::selectFilter,
                        onOpenSettings = { push(AppDestination.Settings) },
                        onOpenNotifications = { push(AppDestination.Notifications) },
                        onOpenHalt = { push(AppDestination.GlobalHalt) },
                        onOpenCard = { card ->
                            when {
                                card.approvalId != null -> push(AppDestination.Approval(card.approvalId!!))
                                card.runId != null -> push(AppDestination.EvidenceDetail(card.runId!!))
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
                entry<AppDestination.Shortcut> { key ->
                    when (key.target) {
                        MobileShortcut.FLOW, MobileShortcut.CHANNELS -> showSettings(key.target)
                        MobileShortcut.CHAT, MobileShortcut.RECENT, MobileShortcut.DIFF, MobileShortcut.TASK -> showProjects(key.target)
                    }
                }
                entry<AppDestination.Search> {
                    if (activeHost != null && snapshot != null && realtimeConnected) {
                        key(activeHost.id) {
                            TranscriptSearchScreen(activeHost, snapshot.projects, workspace, ::pop, openSession)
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
                entry<AppDestination.Projects> { showProjects(null) }
                entry<AppDestination.ProjectSession> { key ->
                    val cachedMatch = remember(snapshot?.projects, key.sessionId) {
                        snapshot?.projects.orEmpty().firstNotNullOfOrNull { project ->
                            project.sessions.firstOrNull { it.sessionId == key.sessionId }?.let { project to it }
                        }
                    }
                    LaunchedEffect(key.sessionId) {
                        projectSessionViewModel.openSession(
                            sessionId = key.sessionId,
                            projectName = cachedMatch?.first?.name ?: key.projectName,
                            cachedSession = cachedMatch?.second,
                        )
                    }
                    DisposableEffect(lifecycle, key.sessionId) {
                        val observer = LifecycleEventObserver { _, event ->
                            when (event) {
                                Lifecycle.Event.ON_START -> projectSessionViewModel.setVisible(key.sessionId, true)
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
                    val sessionSynced = projectSessionState.sessionId == key.sessionId
                    val sessionOffline = homeState.isHostOffline ||
                        projectSessionState.isConnectionLost ||
                        (!homeState.authExpired && HomeBriefingHelpers.isConnectivityError(projectSessionState.errorMessage))
                    LaunchedEffect(projectSessionState.isConnectionLost) {
                        if (!projectSessionState.isConnectionLost && homeState.isHostOffline) {
                            homeViewModel.refresh()
                        }
                    }
                    ProjectSessionScreen(
                        state = projectSessionState,
                        scope = if (allowEdit && sessionSynced) actionScope else MobileScope.MOBILE_READONLY.wire,
                        estopActive = snapshot?.estop?.active == true,
                        hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                        authExpired = homeState.authExpired,
                        isOffline = sessionOffline,
                        sessionSynced = sessionSynced,
                        onEditInput = projectSessionViewModel::editInput,
                        onAddAttachment = projectSessionViewModel::addAttachment,
                        onRemoveAttachment = projectSessionViewModel::removeAttachment,
                        onAttachmentError = projectSessionViewModel::reportAttachmentError,
                        onSendMessage = projectSessionViewModel::sendMessage,
                        onChoiceSelected = projectSessionViewModel::submitChoice,
                        onInterrupt = projectSessionViewModel::interruptTurn,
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
                        onOpenExistingSession = openSession,
                    )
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
                        onOpenPairing = { push(AppDestination.Pairing) },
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
                        onOpenEntry = { entry ->
                            when (val route = com.agentflow.mobile.core.model.NotificationEntryRouteResolver.resolve(entry, snapshot)) {
                                is com.agentflow.mobile.core.model.NotificationEntryRoute.Approval ->
                                    push(AppDestination.Approval(route.approvalId))
                                is com.agentflow.mobile.core.model.NotificationEntryRoute.EvidenceDetail ->
                                    push(AppDestination.EvidenceDetail(route.runId))
                                is com.agentflow.mobile.core.model.NotificationEntryRoute.BotThread ->
                                    push(AppDestination.BotThread(route.botId))
                                is com.agentflow.mobile.core.model.NotificationEntryRoute.ProjectSession ->
                                    push(AppDestination.ProjectSession(sessionId = route.sessionId, projectName = route.projectName))
                                null -> Unit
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
                    ApprovalScreen(
                        item = snapshot?.approvals?.firstOrNull { it.approvalId == key.approvalId },
                        inbox = inboxState,
                        nowMs = nowMs,
                        dispatch = inboxViewModel::dispatch,
                        onBack = ::pop,
                        scope = actionScope,
                        estopActive = snapshot?.estop?.active == true,
                        hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                        readStateOverride = resolveApprovalDetailReadState(inboxState.readState, homeState),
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
                        onAct = { action -> target?.let { evidenceViewModel.act(it, action) } },
                        onLoadImage = evidenceViewModel::loadImage,
                        onRetry = { target?.let(evidenceViewModel::load) },
                        onBack = ::pop,
                    )
                }
                entry<AppDestination.BotThread> { key ->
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
                    val finished = botLiveState.streamState.lastOutcome
                    LaunchedEffect(finished) {
                        if (finished != null && prefs.readAloud) {
                            botLiveState.streamState.messages.lastOrNull()?.content?.takeIf { it.isNotBlank() }?.let(speak)
                        }
                    }
                    val botApprovals = remember(visibleApprovals, key.botId) {
                        visibleApprovals.filter { it.botId == key.botId }.toImmutableList()
                    }
                    val botQaRequests = remember(qaState.requests, key.botId, bot?.activeRunId) {
                        val allQa = (qaState.requests as? com.agentflow.mobile.domain.mvi.Loadable.Loaded)?.value.orEmpty()
                        allQa.filter { req ->
                            req.involvesBot(key.botId) || (bot?.activeRunId != null && req.afRun == bot.activeRunId)
                        }.toImmutableList()
                    }
                    val onSubmitForm = remember(botLiveViewModel, key.botId) {
                        { block: com.agentflow.mobile.core.model.GenUiGateResult.Allowed, values: Map<String, String> ->
                            botLiveViewModel.submitForm(key.botId, block, values)
                        }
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
                        estopActive = snapshot?.estop?.active == true,
                        hostMode = effectiveHostStatus?.mode ?: com.agentflow.mobile.core.model.HostMode.NORMAL,
                        browserScreenshotsFlow = botLiveViewModel.browserScreenshots,
                        onLoadBrowserScreenshot = onLoadBrowserShot,
                        onResolveBrowserWall = onResolveBrowserWall,
                        onToggleBotPaused = onToggleBotPaused,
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
                    )
                }
                entry<AppDestination.Settings> { showSettings(null) }
                entry<AppDestination.Reference> { key ->
                    val counts = BoardProjection.ongoingCounts(visibleBoardCards)
                    ReferenceScreen(key.page, BoardProjection.ongoingText(counts.working, counts.needsYou), ::pop)
                }
                entry<AppDestination.Scope> { ScopeScreen(homeState.activeHost, ::pop) }
                entry<AppDestination.Usage> {
                    LaunchedEffect(activeHost) { usageViewModel.load() }
                    key(activeHost?.id) {
                        UsageScreen(usageState, nowMs, usageViewModel::load, ::pop, onBudget = if (activeHost != null && allowEdit) {
                            { limit -> workspace.apply(activeHost, com.agentflow.mobile.domain.repository.WorkspaceEdit.DailyAlert(limit)) }
                        } else null)
                    }
                }
                entry<AppDestination.Incidents> {
                    LaunchedEffect(Unit) { incidentsViewModel.load() }
                    IncidentsScreen(incidentsState, incidentsViewModel::load, ::pop)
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
                entry<AppDestination.StopHandoff> { key ->
                    StopHandoffScreen(
                        runId = key.runId,
                        exitCode = key.exitCode,
                        onBack = ::pop,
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
                    onOpenSettings = {
                        settingsViewModel.dismissFailoverToast()
                        push(AppDestination.Settings)
                    },
                    onDismiss = settingsViewModel::dismissFailoverToast,
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .padding(AgentFlowSpacing.s4u),
                )
            }
            }
        }
    }

    activeLimitNotice?.let { limitNotice ->
        LimitNoticeDialog(
            notice = limitNotice,
            onEnableAutoSwitch = { settingsViewModel.enableAutoSwitchFromLimitNotice(limitNotice) },
            onOpenSettings = {
                settingsViewModel.dismissLimitNotice()
                push(AppDestination.Settings)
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
