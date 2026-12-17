package com.agentflow.mobile.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Scaffold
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
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.TabSpec
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDockMetrics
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
                TopLevelTab.HOME -> DsIcons.TabHome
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
    content: @Composable () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shellColors = remember(tokens) { tokens.mobileShell() }
    val contentColors = if (state.tab == TopLevelTab.HOME) shellColors else tokens
    Scaffold(
        modifier = modifier.fillMaxSize().background(contentColors.bg).onPreviewKeyEvent { event ->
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
                ShellNavigation(state, onAction)
            }
        },
    ) { innerPadding ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .consumeWindowInsets(innerPadding)
                .imePadding(),
        ) {
            CompositionLocalProvider(LocalAgentFlowColors provides contentColors, content = content)
        }
    }
}

@Composable
internal fun ShellNavigation(
    state: ShellUiState,
    onAction: (ShellAction) -> Unit,
    modifier: Modifier = Modifier,
) {
    val configuration = LocalConfiguration.current
    val tablet = minOf(configuration.smallestScreenWidthDp, configuration.screenWidthDp).dp >= AgentFlowDockMetrics.tabletMinWidth
    val base = buildTopLevelTabSpecs(state.pendingConfirmCount)
    val current = state.tab?.ordinal ?: if (tablet && state.showingBots) base.size else return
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
