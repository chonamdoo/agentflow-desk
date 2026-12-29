package com.agentflow.mobile.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ScaffoldDefaults
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.TabSpec
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraLayoutFoldState
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraQuestionDockExpanded
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraLayoutFoldState
import com.agentflow.mobile.core.designsystem.components.nara.NaraLayoutTier
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDockMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowProjectMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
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
    questionDockExpanded: Boolean = false,
    conversationKey: String? = null,
    navPane: (@Composable (onCloseDrawer: () -> Unit) -> Unit)? = null,
    rightPane: (@Composable () -> Unit)? = null,
    rightPaneTitle: String = "한눈에 보기",
    layoutFoldState: NaraLayoutFoldState? = null,
    onLayoutFoldStateChange: ((NaraLayoutFoldState) -> Unit)? = null,
    content: @Composable (splitProjects: Boolean) -> Unit,
) {
    BoxWithConstraints(modifier.fillMaxSize()) {
        val insets = ScaffoldDefaults.contentWindowInsets.asPaddingValues()
        val direction = LocalLayoutDirection.current
        val width = (maxWidth - insets.calculateLeftPadding(direction) - insets.calculateRightPadding(direction)).coerceAtLeast(AgentFlowSpacing.zero)
        val height = (maxHeight - insets.calculateTopPadding() - insets.calculateBottomPadding()).coerceAtLeast(AgentFlowSpacing.zero)
        val widthDp = width.value.toInt()
        val heightDp = height.value.toInt()
        val density = LocalDensity.current
        val isImeVisible = WindowInsets.ime.getBottom(density) > 0

        var internalFoldState by remember {
            mutableStateOf(NaraLayoutFoldState.initial(widthDp, heightDp))
        }
        var lastConversationKey by remember { mutableStateOf<String?>(null) }
        val activeFold = layoutFoldState ?: internalFoldState
        val updateFold: (NaraLayoutFoldState) -> Unit = { next ->
            if (onLayoutFoldStateChange != null) {
                onLayoutFoldStateChange(next)
            } else {
                internalFoldState = next
            }
        }
        val isImeHeightShrink = isImeVisible &&
            widthDp == activeFold.viewport.widthDp &&
            heightDp < activeFold.viewport.heightDp
        LaunchedEffect(widthDp, heightDp, isImeHeightShrink) {
            if (!isImeHeightShrink) {
                val resized = activeFold.onResize(widthDp, heightDp)
                if (resized != activeFold) updateFold(resized)
            }
        }
        LaunchedEffect(conversationKey) {
            val previous = lastConversationKey
            if (previous != null && conversationKey != null && conversationKey != previous) {
                val cleared = activeFold.onConversationChanged()
                if (cleared != activeFold) updateFold(cleared)
            }
            if (conversationKey != null) {
                lastConversationKey = conversationKey
            }
        }

        val sheetController = remember { NaraSheetController() }
        val hasAdaptiveChrome = navPane != null || rightPane != null
        val isAdaptiveActive = hasAdaptiveChrome && activeFold.tier != NaraLayoutTier.PHONE
        val leftSidebarWidth = if (isAdaptiveActive && activeFold.tier.showsPersistentLeftList && navPane != null) {
            activeFold.viewport.leftSidebarWidth + AgentFlowBorder.hairline
        } else {
            AgentFlowSpacing.zero
        }
        val dockedRightWidth = if (isAdaptiveActive && activeFold.showsDockedRightPanel && rightPane != null) {
            activeFold.viewport.rightPanelWidth() + AgentFlowBorder.hairline
        } else {
            AgentFlowSpacing.zero
        }
        val centerPaneWidth = (width - leftSidebarWidth - dockedRightWidth).coerceAtLeast(AgentFlowSpacing.zero)
        val splitProjects = centerPaneWidth >= AgentFlowProjectMetrics.splitMinWidth
        val hideBottomTabs = isImeVisible ||
            (hasAdaptiveChrome && activeFold.viewport.hidesBottomTabs(questionDockExpanded)) ||
            (!hasAdaptiveChrome && activeFold.viewport.isCompactLandscape && questionDockExpanded)

        CompositionLocalProvider(
            LocalNaraLayoutFoldState provides activeFold,
            LocalNaraQuestionDockExpanded provides questionDockExpanded,
        ) {
            ProvideNaraSheetHost(
                controller = sheetController,
                backHandler = { enabled, onBack -> BackHandler(enabled = enabled, onBack = onBack) },
            ) {
                if (isAdaptiveActive) {
                    AdaptiveShellFrame(
                        foldState = activeFold,
                        onFoldChange = updateFold,
                        onAction = onAction,
                        snackbarHostState = snackbarHostState,
                        topNotice = topNotice,
                        navPane = navPane,
                        rightPane = rightPane,
                        rightPaneTitle = rightPaneTitle,
                    ) { content(splitProjects) }
                } else {
                    ShellScaffold(
                        state = state,
                        onAction = onAction,
                        snackbarHostState = snackbarHostState,
                        splitProjects = splitProjects,
                        hideBottomTabs = hideBottomTabs,
                        topNotice = topNotice,
                    ) { content(splitProjects) }
                }
            }
        }
    }
}

private fun Modifier.shellShortcuts(onAction: (ShellAction) -> Unit): Modifier =
    onPreviewKeyEvent { event ->
        if (event.type != KeyEventType.KeyDown || event.isAltPressed || event.isShiftPressed) return@onPreviewKeyEvent false
        if (!event.isCtrlPressed && !event.isMetaPressed) return@onPreviewKeyEvent false
        val action = shellShortcut(event.key) ?: return@onPreviewKeyEvent false
        onAction(action)
        true
    }

@Composable
private fun AdaptiveShellFrame(
    foldState: NaraLayoutFoldState,
    onFoldChange: (NaraLayoutFoldState) -> Unit,
    onAction: (ShellAction) -> Unit,
    snackbarHostState: SnackbarHostState,
    topNotice: (@Composable () -> Unit)?,
    navPane: (@Composable (onCloseDrawer: () -> Unit) -> Unit)?,
    rightPane: (@Composable () -> Unit)?,
    rightPaneTitle: String,
    content: @Composable () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val tier = foldState.tier
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(tokens.bg)
            .statusBarsPadding()
            .navigationBarsPadding()
            .displayCutoutPadding()
            .onPreviewKeyEvent { event ->
                if (event.type == KeyEventType.KeyDown && event.key == Key.Escape) {
                    when {
                        foldState.navDrawerOpen -> {
                            onFoldChange(foldState.setNavDrawerOpen(false))
                            true
                        }
                        foldState.showsOverlayRightPanel -> {
                            onFoldChange(foldState.closeRightPanel())
                            true
                        }
                        else -> false
                    }
                } else {
                    false
                }
            }
            .shellShortcuts(onAction)
            .testTag("nara-adaptive-shell-${tier.name.lowercase()}"),
    ) {
        Row(modifier = Modifier.fillMaxSize()) {
            if (tier.showsPersistentLeftList && navPane != null) {
                Box(
                    modifier = Modifier
                        .width(foldState.viewport.leftSidebarWidth)
                        .fillMaxHeight()
                        .background(tokens.s1)
                        .testTag("nara-persistent-sidebar"),
                ) {
                    navPane {}
                }
                VerticalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
            }
            Column(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxHeight()
                    .imePadding(),
            ) {
                if (tier.showsNavToggle || (tier.showsRightPanelToggle && rightPane != null)) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(tokens.bg)
                            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s0_5u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (tier.showsNavToggle && navPane != null) {
                            IconButton(
                                onClick = { onFoldChange(foldState.setNavDrawerOpen(!foldState.navDrawerOpen)) },
                                modifier = Modifier
                                    .size(NaraTouchMetrics.touchTarget)
                                    .testTag("nara-nav-toggle"),
                            ) {
                                Icon(
                                    imageVector = DsIcons.DrawerMenu,
                                    contentDescription = "대화 목록",
                                    tint = tokens.fg2,
                                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                )
                            }
                        }
                        Spacer(Modifier.weight(1f))
                        if (tier.showsRightPanelToggle && rightPane != null) {
                            IconButton(
                                onClick = { onFoldChange(foldState.toggleRightPanel()) },
                                modifier = Modifier
                                    .size(NaraTouchMetrics.touchTarget)
                                    .testTag("nara-right-panel-toggle"),
                            ) {
                                Icon(
                                    imageVector = DsIcons.TabBoard,
                                    contentDescription = "오른쪽 목록",
                                    tint = if (foldState.isRightPanelOpen) tokens.fg else tokens.fg3,
                                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                )
                            }
                        }
                    }
                    HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                }
                topNotice?.invoke()
                Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
                    content()
                }
            }
            if (foldState.showsDockedRightPanel && rightPane != null) {
                VerticalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                Column(
                    modifier = Modifier
                        .width(foldState.viewport.rightPanelWidth())
                        .fillMaxHeight()
                        .background(tokens.s1)
                        .testTag("nara-docked-right-panel"),
                ) {
                    NaraHead(
                        title = rightPaneTitle,
                        actions = listOf(
                            com.agentflow.mobile.core.designsystem.components.nara.NaraHeadAction(
                                contentDescription = "닫기",
                                icon = DsIcons.Close,
                                onClick = { onFoldChange(foldState.closeRightPanel()) },
                            ),
                        ),
                    )
                    HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxWidth()
                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                    ) {
                        rightPane()
                    }
                }
            }
        }

        if (foldState.navDrawerOpen && tier.showsNavToggle && navPane != null) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(tokens.scrim)
                    .clickable { onFoldChange(foldState.setNavDrawerOpen(false)) }
                    .testTag("nara-nav-drawer-scrim"),
            )
            Box(
                modifier = Modifier
                    .width(foldState.viewport.drawerMaxWidth)
                    .fillMaxHeight()
                    .background(tokens.s1)
                    .pointerInput(Unit) { detectTapGestures {} }
                    .align(Alignment.CenterStart)
                    .testTag("nara-nav-drawer"),
            ) {
                navPane { onFoldChange(foldState.setNavDrawerOpen(false)) }
            }
        }

        if (foldState.showsOverlayRightPanel && rightPane != null) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(tokens.scrim)
                    .clickable { onFoldChange(foldState.closeRightPanel()) }
                    .testTag("nara-overlay-right-scrim"),
            )
            Column(
                modifier = Modifier
                    .width(foldState.viewport.rightPanelWidth())
                    .fillMaxHeight()
                    .background(tokens.s1)
                    .pointerInput(Unit) { detectTapGestures {} }
                    .align(Alignment.CenterEnd)
                    .testTag("nara-overlay-right-panel"),
            ) {
                NaraHead(
                    title = rightPaneTitle,
                    actions = listOf(
                        com.agentflow.mobile.core.designsystem.components.nara.NaraHeadAction(
                            contentDescription = "닫기",
                            icon = DsIcons.Close,
                            onClick = { onFoldChange(foldState.closeRightPanel()) },
                        ),
                    ),
                )
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                ) {
                    rightPane()
                }
            }
        }

        SnackbarHost(
            hostState = snackbarHostState,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .imePadding()
                .padding(AgentFlowSpacing.s3u),
        ) { AgentFlowSnackbar(it) }

        BackHandler(enabled = foldState.navDrawerOpen || foldState.showsOverlayRightPanel) {
            when {
                foldState.navDrawerOpen -> onFoldChange(foldState.setNavDrawerOpen(false))
                foldState.showsOverlayRightPanel -> onFoldChange(foldState.closeRightPanel())
            }
        }
    }
}

@Composable
private fun ShellScaffold(
    state: ShellUiState,
    onAction: (ShellAction) -> Unit,
    snackbarHostState: SnackbarHostState,
    splitProjects: Boolean,
    hideBottomTabs: Boolean,
    topNotice: (@Composable () -> Unit)?,
    content: @Composable () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shellColors = remember(tokens) { tokens.mobileShell() }
    val contentColors = if (state.tab == TopLevelTab.HOME) shellColors else tokens
    Scaffold(
        modifier = Modifier.fillMaxSize().background(contentColors.bg).shellShortcuts(onAction),
        containerColor = contentColors.bg,
        contentColor = contentColors.fg,
        snackbarHost = {
            CompositionLocalProvider(LocalAgentFlowColors provides contentColors) {
                SnackbarHost(hostState = snackbarHostState) { AgentFlowSnackbar(it) }
            }
        },
        bottomBar = {
            if (!hideBottomTabs) {
                CompositionLocalProvider(LocalAgentFlowColors provides shellColors) {
                    ShellNavigation(state, onAction, splitProjects = splitProjects)
                }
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
