package com.agentflow.mobile.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.NavigationRailItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import com.agentflow.mobile.core.designsystem.components.AgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabIcon
import com.agentflow.mobile.core.designsystem.components.TabSpec
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.LocalAgentFlowColors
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
    BoxWithConstraints(modifier.fillMaxSize()) {
        val rail = maxWidth >= 600.dp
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
                if (!rail) {
                    CompositionLocalProvider(LocalAgentFlowColors provides shellColors) {
                        ShellNavigation(state, onAction)
                    }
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
                    CompositionLocalProvider(LocalAgentFlowColors provides shellColors) {
                        ShellNavigation(state, onAction, rail = true)
                    }
                }
                Box(Modifier.weight(1f)) {
                    CompositionLocalProvider(LocalAgentFlowColors provides contentColors, content = content)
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
    rail: Boolean = false,
) {
    val current = state.tab ?: return
    val tabs = buildTopLevelTabSpecs(state.pendingConfirmCount)
    val select: (Int) -> Unit = { onAction(ShellAction.SelectTab(TopLevelTab.entries[it])) }
    if (!rail) {
        AgentFlowTabBar(tabs, current.ordinal, select, modifier)
        return
    }
    val tokens = AgentFlowTokens.colors
    NavigationRail(modifier = modifier, containerColor = tokens.bg) {
        tabs.forEachIndexed { index, tab ->
            NavigationRailItem(
                modifier = Modifier.semantics {
                    if (tab.badgeCount > 0) stateDescription = "대기 중 ${tab.badgeCount}건"
                },
                selected = current.ordinal == index,
                onClick = { select(index) },
                icon = { AgentFlowTabIcon(tab) },
                label = { Text(tab.label) },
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
