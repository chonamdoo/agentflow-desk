package com.agentflow.mobile.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ScaffoldDefaults
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.TabSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDockMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowProjectMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.LocalAgentFlowColors
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.ShellAction
import com.agentflow.mobile.navigation.ShellUiState
import com.agentflow.mobile.navigation.TopLevelTab
import com.agentflow.mobile.navigation.shellShortcut

internal fun buildTopLevelTabSpecs(pendingConfirmCount: Int): List<TabSpec> =
    TopLevelTab.entries.map { tab ->
        TabSpec(
            label = tab.labelKo,
            icon = when (tab) {
                TopLevelTab.HOME -> DsIcons.TabBriefing
                TopLevelTab.APPROVALS -> DsIcons.TabApprovals
                TopLevelTab.PROJECTS -> DsIcons.TabProjects
            },
            badgeCount = if (tab == TopLevelTab.APPROVALS) pendingConfirmCount else 0,
            badgeDescription = if (tab == TopLevelTab.APPROVALS && pendingConfirmCount > 0) "대기 중 ${pendingConfirmCount}건" else null,
        )
    }

@Composable
internal fun ShellScreen(
    state: ShellUiState,
    onAction: (ShellAction) -> Unit,
    snackbarHostState: SnackbarHostState,
    modifier: Modifier = Modifier,
    topNotice: (@Composable () -> Unit)? = null,
    content: @Composable (splitProjects: Boolean) -> Unit,
) {
    BoxWithConstraints(modifier.fillMaxSize()) {
        val insets = ScaffoldDefaults.contentWindowInsets.asPaddingValues()
        val direction = LocalLayoutDirection.current
        val width = maxWidth - insets.calculateLeftPadding(direction) - insets.calculateRightPadding(direction)
        val splitProjects = width >= AgentFlowProjectMetrics.splitMinWidth
        val sheetController = remember { NaraSheetController() }
        BackHandler(
            enabled = sheetController.activeAlert != null ||
                sheetController.hasActiveSheet ||
                sheetController.hasActiveOverlay,
        ) {
            sheetController.handleBack()
        }
        ProvideNaraSheetHost(sheetController) {
            ShellScaffold(state, onAction, snackbarHostState, splitProjects, topNotice) { content(splitProjects) }
        }
    }
}

@Composable
private fun ShellScaffold(
    state: ShellUiState,
    onAction: (ShellAction) -> Unit,
    snackbarHostState: SnackbarHostState,
    splitProjects: Boolean,
    topNotice: (@Composable () -> Unit)?,
    content: @Composable () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shellColors = remember(tokens) { tokens.mobileShell() }
    val contentColors = if (state.tab == TopLevelTab.HOME) shellColors else tokens
    Scaffold(
        modifier = Modifier.fillMaxSize().background(contentColors.bg).onPreviewKeyEvent { event ->
            if (event.type != KeyEventType.KeyDown || event.isAltPressed || event.isShiftPressed) return@onPreviewKeyEvent false
            if (!event.isCtrlPressed && !event.isMetaPressed) return@onPreviewKeyEvent false
            val action = shellShortcut(event.key) ?: return@onPreviewKeyEvent false
            onAction(action)
            true
        },
        containerColor = contentColors.bg,
        contentColor = contentColors.fg,
        snackbarHost = {
            CompositionLocalProvider(LocalAgentFlowColors provides contentColors) {
                SnackbarHost(hostState = snackbarHostState) { AgentFlowSnackbar(it) }
            }
        },
        bottomBar = {
            CompositionLocalProvider(LocalAgentFlowColors provides shellColors) {
                ShellNavigation(state, onAction, splitProjects = splitProjects)
            }
        },
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .consumeWindowInsets(innerPadding)
                .imePadding(),
        ) {
            CompositionLocalProvider(LocalAgentFlowColors provides contentColors) {
                topNotice?.invoke()
                Box(modifier = Modifier.weight(1f).fillMaxSize()) {
                    content()
                }
            }
        }
    }
}

@Composable
internal fun ShellNavigation(
    state: ShellUiState,
    onAction: (ShellAction) -> Unit,
    modifier: Modifier = Modifier,
    splitProjects: Boolean = false,
) {
    val configuration = LocalConfiguration.current
    val tablet = minOf(configuration.smallestScreenWidthDp, configuration.screenWidthDp).dp >= AgentFlowDockMetrics.tabletMinWidth
    if (!state.showsTabs(tablet, splitProjects)) return
    val base = buildTopLevelTabSpecs(state.pendingConfirmCount)
    val current = state.selectedTab?.ordinal ?: base.size
    AgentFlowTabBar(
        tabs = if (tablet) base + TabSpec("봇", DsIcons.TabBots) else base,
        selectedIndex = current,
        onSelect = { index ->
            val tab = TopLevelTab.entries.getOrNull(index)
            if (tab != null) onAction(ShellAction.SelectTab(tab))
            else if (tablet && index == base.size) onAction(ShellAction.Open(AppDestination.Bots))
        },
        modifier = modifier,
    )
}
