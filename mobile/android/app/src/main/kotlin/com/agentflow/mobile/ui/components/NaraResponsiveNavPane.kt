package com.agentflow.mobile.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.components.nara.NaraPinnedSectionHeader
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraStraightDivider
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.NaraUpdateNoticeDot
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFooterIndicator
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFooterKind
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFooterState
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.navigation.TopLevelTab
import com.agentflow.mobile.ui.screens.PINNED_COLLAPSE_THRESHOLD
import com.agentflow.mobile.ui.screens.PinnedSessionListRow
import com.agentflow.mobile.ui.screens.SessionOverflowSheet
import com.agentflow.mobile.ui.screens.collectPinnedSessions
import com.agentflow.mobile.viewmodel.isPinEligible

@Composable
internal fun NaraResponsiveNavPane(
    activeKey: Any,
    pendingConfirmCount: Int,
    unreadCount: Int,
    projects: List<RegisteredProject>,
    onSelectTab: (TopLevelTab) -> Unit,
    onOpenDestination: (AppDestination) -> Unit,
    onOpenSession: (sessionId: String, projectName: String) -> Unit,
    onOpenUsage: () -> Unit,
    onCloseDrawer: () -> Unit,
    modifier: Modifier = Modifier,
    projectlessSessions: List<ProjectSessionSummary> = emptyList(),
    onNewChat: (() -> Unit)? = null,
    onAddProject: (() -> Unit)? = null,
    onToggleSessionPin: ((ProjectSessionSummary, Boolean) -> Unit)? = null,
    pinEnabled: Boolean = true,
    updateNoticeLabel: String? = null,
    usageFooterState: NaraUsageFooterState = NaraUsageFooterState(NaraUsageFooterKind.NORMAL, null),
) {
    val tokens = AgentFlowTokens.colors
    var pinnedExpanded by rememberSaveable { mutableStateOf(true) }
    var overflowSession by remember { mutableStateOf<ProjectSessionSummary?>(null) }
    val pinnedEntries = remember(projects, projectlessSessions) {
        collectPinnedSessions(projects, projectlessSessions)
    }
    val pinnedIds = remember(pinnedEntries) { pinnedEntries.mapTo(mutableSetOf()) { it.session.sessionId } }
    var previousPinnedIds by remember { mutableStateOf(pinnedIds) }
    LaunchedEffect(pinnedIds) {
        if ((pinnedIds - previousPinnedIds).isNotEmpty()) {
            pinnedExpanded = true
        }
        previousPinnedIds = pinnedIds
    }
    Column(
        modifier = modifier
            .fillMaxSize()
            .testTag("nara-responsive-nav-pane"),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s3u)
                .testTag("nav-pane-fixed-header"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            BrandLogo(size = NaraTouchMetrics.brandIconSize)
            Text(
                text = "Nara",
                style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.fg,
                modifier = Modifier.weight(1f),
            )
        }
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = AgentFlowSpacing.s2u)
                .testTag("nav-pane-scroll-content"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        ) {
            val isNewChatActive = (activeKey as? AppDestination.Projects)?.start == ProjectStart.NEW_CHAT
            NaraRow(
                title = TopLevelTab.HOME.labelKo,
                selected = activeKey == AppDestination.Home,
                onClick = {
                    onSelectTab(TopLevelTab.HOME)
                    onCloseDrawer()
                },
            )
            NaraRow(
                title = "새 대화",
                selected = isNewChatActive,
                onClick = {
                    if (onNewChat != null) {
                        onNewChat()
                    } else {
                        onOpenDestination(AppDestination.Projects(ProjectStart.NEW_CHAT))
                    }
                    onCloseDrawer()
                },
            )
            NaraRow(
                title = "검색",
                selected = activeKey is AppDestination.Search,
                onClick = {
                    onOpenDestination(AppDestination.Search())
                    onCloseDrawer()
                },
            )
            NaraRow(
                title = "확인",
                selected = activeKey == AppDestination.Approvals,
                trailing = pendingConfirmCount.takeIf { it > 0 }?.toString(),
                trailingIsWaitingCount = pendingConfirmCount > 0,
                onClick = {
                    onSelectTab(TopLevelTab.APPROVALS)
                    onCloseDrawer()
                },
            )
            NaraRow(
                title = "봇",
                selected = activeKey == AppDestination.Bots,
                onClick = {
                    onOpenDestination(AppDestination.Bots)
                    onCloseDrawer()
                },
            )
            NaraRow(
                title = "프로젝트",
                selected = activeKey is AppDestination.Projects && !isNewChatActive,
                trailingContent = if (projects.isEmpty() && onAddProject != null) {
                    {
                        IconButton(
                            onClick = {
                                onAddProject()
                                onCloseDrawer()
                            },
                            modifier = Modifier
                                .size(NaraTouchMetrics.touchTarget)
                                .testTag("nav-pane-add-project-btn"),
                        ) {
                            Icon(
                                imageVector = DsIcons.Plus,
                                contentDescription = "프로젝트 추가",
                                tint = tokens.fg2,
                                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                            )
                        }
                    }
                } else {
                    null
                },
                onClick = {
                    onSelectTab(TopLevelTab.PROJECTS)
                    onCloseDrawer()
                },
                modifier = Modifier.testTag("nav-pane-projects-row"),
            )
            val activeSessionId = (activeKey as? AppDestination.ProjectSession)?.sessionId
            if (pinnedEntries.isNotEmpty()) {
                val collapsible = pinnedEntries.size >= PINNED_COLLAPSE_THRESHOLD
                val showPinnedItems = !collapsible || pinnedExpanded
                Spacer(Modifier.padding(top = AgentFlowSpacing.s2u))
                NaraPinnedSectionHeader(
                    count = pinnedEntries.size,
                    expanded = showPinnedItems,
                    collapsible = collapsible,
                    onToggle = { pinnedExpanded = !pinnedExpanded },
                    modifier = Modifier.testTag("nav-pane-pinned-section-header"),
                )
                if (showPinnedItems) {
                    pinnedEntries.forEach { entry ->
                        val hasOverflow = onToggleSessionPin != null && isPinEligible(entry.session)
                        PinnedSessionListRow(
                            title = entry.session.displayTitle.ifBlank { entry.openProjectName },
                            subtitle = entry.projectName,
                            pinned = true,
                            selected = activeSessionId == entry.session.sessionId,
                            pinEnabled = pinEnabled && onToggleSessionPin != null,
                            showPinButton = false,
                            onOpen = {
                                onOpenSession(entry.session.sessionId, entry.openProjectName)
                                onCloseDrawer()
                            },
                            onTogglePin = { onToggleSessionPin?.invoke(entry.session, false) },
                            onOverflow = if (hasOverflow) { { overflowSession = entry.session } } else null,
                            modifier = Modifier.testTag("nav-pane-pinned-row-${entry.session.sessionId}"),
                        )
                    }
                }
            }
            val fromProjects = projects.flatMap { project ->
                project.sessions
                    .filter { !it.isArchived && !it.isSideChat && it.sessionId !in pinnedIds }
                    .map { session -> project.name to session }
            }
            val seenIds = fromProjects.mapTo(mutableSetOf()) { it.second.sessionId }
            val fromProjectless = projectlessSessions
                .filter { !it.isArchived && !it.isSideChat && it.sessionId !in seenIds && it.sessionId !in pinnedIds }
                .map { session ->
                    val label = if (session.role.equals("orchestrator", ignoreCase = true)) "총괄" else "일반"
                    label to session
                }
            val recent = (fromProjects + fromProjectless)
                .sortedByDescending { it.second.updatedAtEpochMs }
                .take(8)
            if (recent.isNotEmpty()) {
                Spacer(Modifier.padding(top = AgentFlowSpacing.s2u))
                Text(
                    text = "대화",
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
                )
                recent.forEach { (projectLabel, session) ->
                    if (onToggleSessionPin != null) {
                        val eligible = isPinEligible(session)
                        PinnedSessionListRow(
                            title = session.displayTitle.ifBlank { projectLabel },
                            subtitle = if (session.projectId.isNotBlank()) projectLabel else null,
                            pinned = session.isPinned,
                            selected = activeSessionId == session.sessionId,
                            pinEnabled = pinEnabled && eligible,
                            showPinButton = false,
                            onOpen = {
                                onOpenSession(session.sessionId, projectLabel)
                                onCloseDrawer()
                            },
                            onTogglePin = {
                                val nextPinned = !session.isPinned
                                if (nextPinned) pinnedExpanded = true
                                onToggleSessionPin(session, nextPinned)
                            },
                            onOverflow = if (eligible) { { overflowSession = session } } else null,
                            modifier = Modifier.testTag("nav-pane-recent-row-${session.sessionId}"),
                        )
                    } else {
                        NaraRow(
                            title = session.displayTitle.ifBlank { projectLabel },
                            subtitle = projectLabel,
                            selected = activeSessionId == session.sessionId,
                            onClick = {
                                onOpenSession(session.sessionId, projectLabel)
                                onCloseDrawer()
                            },
                        )
                    }
                }
            }
            Spacer(Modifier.padding(top = AgentFlowSpacing.s2u))
            NaraStraightDivider()
            NaraRow(
                title = "알림",
                trailing = unreadCount.takeIf { it > 0 }?.toString(),
                trailingIsWaitingCount = unreadCount > 0,
                onClick = {
                    onOpenDestination(AppDestination.Notifications)
                    onCloseDrawer()
                },
            )
            Spacer(Modifier.padding(bottom = AgentFlowSpacing.s2u))
        }
        NaraStraightDivider(testTag = "nav-pane-footer-divider")
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2u)
                .testTag("nav-pane-fixed-settings-footer"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        ) {
            NaraRow(
                title = "사용량",
                trailingContent = if (usageFooterState.isVisible) {
                    { NaraUsageFooterIndicator(state = usageFooterState) }
                } else {
                    null
                },
                onClick = {
                    onOpenUsage()
                    onCloseDrawer()
                },
                modifier = Modifier.testTag("nav-pane-usage-row"),
            )
            val settingsNotice = updateNoticeLabel?.takeIf {
                it.isNotBlank() && activeKey !is AppDestination.Settings && activeKey != AppDestination.AppUpdates
            }
            val cliBadgeLabel = settingsNotice?.takeIf { it.contains("CLI", ignoreCase = true) }?.let { "CLI" }
            NaraRow(
                title = "설정",
                selected = activeKey is AppDestination.Settings,
                trailingContent = settingsNotice?.let { notice ->
                    {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        ) {
                            if (cliBadgeLabel != null) {
                                Text(
                                    text = cliBadgeLabel,
                                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold),
                                    color = tokens.amb,
                                    modifier = Modifier.testTag("nav-pane-settings-cli-label"),
                                )
                            }
                            NaraUpdateNoticeDot(
                                label = notice,
                                testTag = "nav-pane-settings-update-dot",
                            )
                        }
                    }
                },
                onClick = {
                    onOpenDestination(AppDestination.Settings())
                    onCloseDrawer()
                },
                modifier = Modifier
                    .testTag("nav-pane-settings-row")
                    .semantics { if (settingsNotice != null) stateDescription = settingsNotice },
            )
        }
    }
    overflowSession?.let { target ->
        SessionOverflowSheet(
            session = target,
            onDismiss = { overflowSession = null },
            pinEnabled = pinEnabled && onToggleSessionPin != null,
            onTogglePin = {
                val nextPinned = !target.isPinned
                if (nextPinned) pinnedExpanded = true
                onToggleSessionPin?.invoke(target, nextPinned)
            },
        )
    }
}
