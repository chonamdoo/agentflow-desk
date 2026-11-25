package com.agentflow.mobile.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.Home
import androidx.compose.material.icons.outlined.Inbox
import androidx.compose.material.icons.outlined.PowerSettingsNew
import androidx.compose.material.icons.outlined.SmartToy
import androidx.compose.material.icons.outlined.VpnLock
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.ui.NavDisplay
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.components.GlobalHaltSheet
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiEffect
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.TopLevelTab
import com.agentflow.mobile.ui.screens.BotLiveRunScreen
import com.agentflow.mobile.ui.screens.BotsScreen
import com.agentflow.mobile.ui.screens.ConnectionScreen
import com.agentflow.mobile.ui.screens.HomeScreen
import com.agentflow.mobile.ui.screens.InboxScreen
import com.agentflow.mobile.ui.screens.ProjectsScreen
import com.agentflow.mobile.ui.screens.RunDiffScreen
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.GlobalHaltViewModel
import com.agentflow.mobile.viewmodel.HomeViewModel
import com.agentflow.mobile.viewmodel.InboxViewModel

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AgentFlowAppShell(
    darkTheme: Boolean,
    onToggleTheme: () -> Unit,
    incomingPairingUri: String?,
    onPairingUriConsumed: () -> Unit,
    onRequestBiometric: (title: String, subtitle: String, onResult: (Boolean) -> Unit) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val backStack = rememberNavBackStack(AppDestination.Home)
    val snackbarHostState = remember { SnackbarHostState() }
    var showHaltSheet by remember { mutableStateOf(false) }

    val homeViewModel: HomeViewModel = hiltViewModel()
    val inboxViewModel: InboxViewModel = hiltViewModel()
    val botLiveViewModel: BotLiveViewModel = hiltViewModel()
    val connectionViewModel: ConnectionViewModel = hiltViewModel()
    val haltViewModel: GlobalHaltViewModel = hiltViewModel()

    val homeState by homeViewModel.state.collectAsStateWithLifecycle()
    val inboxState by inboxViewModel.state.collectAsStateWithLifecycle()
    val botLiveState by botLiveViewModel.state.collectAsStateWithLifecycle()
    val connectionState by connectionViewModel.state.collectAsStateWithLifecycle()
    val haltState by haltViewModel.state.collectAsStateWithLifecycle()

    LaunchedEffect(homeState.snapshot?.estop) {
        homeState.snapshot?.estop?.let(haltViewModel::syncFromSnapshot)
    }

    LaunchedEffect(incomingPairingUri) {
        if (!incomingPairingUri.isNullOrBlank()) {
            connectionViewModel.handleIncomingDeepLink(incomingPairingUri)
            backStack.clear()
            backStack.add(AppDestination.Connection)
            onPairingUriConsumed()
        }
    }

    LaunchedEffect(inboxViewModel) {
        inboxViewModel.effects.collect { effect ->
            when (effect) {
                is InboxUiEffect.RequireBiometric -> {
                    val actionLabel = if (effect.scope == ApprovalScopeChoice.REJECT) "거절" else "승인"
                    onRequestBiometric(
                        "원격 봇 작업 $actionLabel (${effect.item.descriptor.actionClass.wireName})",
                        "${effect.item.descriptor.toolName} · ${effect.item.descriptor.target}",
                    ) { verified ->
                        inboxViewModel.onBiometricCompleted(effect.item, effect.scope, verified)
                    }
                }
                is InboxUiEffect.ShowMessage -> {
                    snackbarHostState.showSnackbar(effect.message)
                }
                is InboxUiEffect.ExecuteDecision -> Unit
            }
        }
    }

    val currentTopKey = backStack.lastOrNull() ?: AppDestination.Home

    Scaffold(
        modifier = Modifier
            .fillMaxSize()
            .background(tokens.bg),
        containerColor = tokens.bg,
        snackbarHost = { SnackbarHost(hostState = snackbarHostState) },
        topBar = {
            TopAppBar(
                title = {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        BrandLogo(size = 26.dp)
                        Text("AgentFlow", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    }
                },
                actions = {
                    IconButton(onClick = { showHaltSheet = true }) {
                        Icon(
                            imageVector = Icons.Outlined.PowerSettingsNew,
                            contentDescription = "전역 정지",
                            tint = if (haltState.estop.active) tokens.failed else tokens.fg2,
                        )
                    }
                },
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = tokens.s1,
                    titleContentColor = tokens.fg,
                ),
            )
        },
        bottomBar = {
            NavigationBar(
                containerColor = tokens.s1,
                contentColor = tokens.fg,
            ) {
                TopLevelTab.entries.forEach { tab ->
                    val selected = currentTopKey == tab.destination
                    NavigationBarItem(
                        selected = selected,
                        onClick = {
                            if (currentTopKey != tab.destination) {
                                backStack.clear()
                                backStack.add(tab.destination)
                            }
                        },
                        icon = {
                            val icon = when (tab) {
                                TopLevelTab.HOME -> Icons.Outlined.Home
                                TopLevelTab.INBOX -> Icons.Outlined.Inbox
                                TopLevelTab.BOTS -> Icons.Outlined.SmartToy
                                TopLevelTab.PROJECTS -> Icons.Outlined.Folder
                                TopLevelTab.CONNECTION -> Icons.Outlined.VpnLock
                            }
                            Icon(imageVector = icon, contentDescription = tab.labelKo)
                        },
                        label = { Text(tab.labelKo, style = MaterialTheme.typography.labelMedium) },
                        colors = NavigationBarItemDefaults.colors(
                            selectedIconColor = tokens.fg,
                            selectedTextColor = tokens.fg,
                            unselectedIconColor = tokens.fg3,
                            unselectedTextColor = tokens.fg3,
                            indicatorColor = tokens.s3,
                        ),
                    )
                }
            }
        },
    ) { innerPadding ->
        NavDisplay(
            backStack = backStack,
            onBack = {
                if (backStack.size > 1) {
                    backStack.removeAt(backStack.lastIndex)
                }
            },
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
            entryProvider = entryProvider {
                entry<AppDestination.Home> {
                    HomeScreen(
                        state = homeState,
                        onRefresh = homeViewModel::refresh,
                        onOpenInbox = {
                            backStack.clear()
                            backStack.add(AppDestination.Inbox)
                        },
                        onOpenBotLive = { botId ->
                            homeState.snapshot?.bots?.firstOrNull { it.botId == botId }?.let { bot ->
                                botLiveViewModel.attach(bot)
                            }
                            backStack.add(AppDestination.BotLiveRun(botId))
                        },
                        onOpenSessionDiff = { sessionId ->
                            backStack.add(AppDestination.RunDiff(sessionId))
                        },
                        onOpenConnection = {
                            backStack.clear()
                            backStack.add(AppDestination.Connection)
                        },
                        onOpenGlobalHalt = { showHaltSheet = true },
                    )
                }

                entry<AppDestination.Inbox> {
                    InboxScreen(
                        state = inboxState,
                        onRefresh = inboxViewModel::refresh,
                        onDecision = { item, scope ->
                            inboxViewModel.dispatch(InboxUiIntent.RequestDecision(item, scope))
                        },
                        onRejectReasonChange = { id, text ->
                            inboxViewModel.dispatch(InboxUiIntent.UpdateRejectDraft(id, text))
                        },
                    )
                }

                entry<AppDestination.Bots> {
                    BotsScreen(
                        bots = homeState.snapshot?.bots.orEmpty(),
                        onSelectBot = { botId ->
                            homeState.snapshot?.bots?.firstOrNull { it.botId == botId }?.let { bot ->
                                botLiveViewModel.attach(bot)
                            }
                            backStack.add(AppDestination.BotLiveRun(botId))
                        },
                    )
                }

                entry<AppDestination.BotLiveRun> { key ->
                    LaunchedEffect(key.botId) {
                        homeState.snapshot?.bots?.firstOrNull { it.botId == key.botId }?.let { bot ->
                            if (botLiveState.bot?.botId != bot.botId) {
                                botLiveViewModel.attach(bot)
                            }
                        }
                    }
                    BotLiveRunScreen(
                        state = botLiveState,
                        onBack = {
                            if (backStack.size > 1) {
                                backStack.removeAt(backStack.lastIndex)
                            }
                        },
                        onOpenInbox = {
                            backStack.clear()
                            backStack.add(AppDestination.Inbox)
                        },
                    )
                }

                entry<AppDestination.RunDiff> { key ->
                    val session = homeState.snapshot?.sessions?.firstOrNull { it.sessionId == key.sessionId }
                    RunDiffScreen(
                        session = session,
                        onBack = {
                            if (backStack.size > 1) {
                                backStack.removeAt(backStack.lastIndex)
                            }
                        },
                    )
                }

                entry<AppDestination.Projects> {
                    ProjectsScreen(
                        projects = homeState.snapshot?.projects.orEmpty(),
                        onOpenRunDiff = { runId ->
                            backStack.add(AppDestination.RunDiff(runId))
                        },
                    )
                }

                entry<AppDestination.Connection> {
                    ConnectionScreen(
                        state = connectionState,
                        darkTheme = darkTheme,
                        onToggleTheme = onToggleTheme,
                        onUpdatePairingInput = {
                            connectionViewModel.dispatch(ConnectionUiIntent.UpdatePairingInput(it))
                        },
                        onSubmitPairing = {
                            connectionViewModel.stagePairingPayload(connectionState.pairingInput)
                        },
                        onConfirmPendingPairing = connectionViewModel::confirmPendingPairing,
                        onDismissPendingPairing = connectionViewModel::dismissPendingPairing,
                        onUpdateManualName = {
                            connectionViewModel.dispatch(ConnectionUiIntent.UpdateManualName(it))
                        },
                        onUpdateManualHost = {
                            connectionViewModel.dispatch(ConnectionUiIntent.UpdateManualHost(it))
                        },
                        onUpdateManualToken = {
                            connectionViewModel.dispatch(ConnectionUiIntent.UpdateManualToken(it))
                        },
                        onSubmitManual = connectionViewModel::connectManual,
                        onSwitchHost = connectionViewModel::switchHost,
                        onRemoveHost = connectionViewModel::removeHost,
                        onProbeActive = connectionViewModel::probeActiveHost,
                    )
                }
            },
        )
    }

    if (showHaltSheet) {
        GlobalHaltSheet(
            estop = haltState.estop,
            releaseStepOneConfirmed = haltState.releaseStepOneConfirmed,
            isSubmitting = haltState.isSubmitting,
            errorMessage = haltState.errorMessage,
            onEngageHalt = haltViewModel::engageGlobalHalt,
            onConfirmReleaseStepOne = haltViewModel::confirmReleaseStepOne,
            onRequestBiometricRelease = {
                onRequestBiometric(
                    "전역 정지 해제 (2단계)",
                    "로컬 생체 인증 후 전역 정지 해제를 요청합니다",
                ) { verified ->
                    haltViewModel.completeBiometricRelease(verified)
                }
            },
            onDismiss = { showHaltSheet = false },
        )
    }
}
