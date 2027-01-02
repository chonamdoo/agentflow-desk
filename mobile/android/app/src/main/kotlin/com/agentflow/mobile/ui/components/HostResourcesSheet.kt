package com.agentflow.mobile.ui.components

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import com.agentflow.mobile.core.designsystem.components.nara.NaraFlow
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionAgentsPage
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.SessionOverviewFormatter
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.HostLocalServerDto

@Immutable
data class SessionOverviewBindings(
    val sessionStatusLabel: String? = null,
    val data: SessionOverviewData = SessionOverviewData(),
    val workItems: List<SessionWorkItem> = emptyList(),
    val runningAgentsCount: Int = 0,
    val totalAgentsCount: Int = 0,
    val failedAgentsCount: Int = 0,
    val sessionAgentsAvailable: Boolean = false,
    val sessionAgentsPage: SessionAgentsPage? = null,
    val sessionAgentsLoadedCount: Int = 0,
    val sessionAgentsLoading: Boolean = false,
    val sessionAgentsError: String? = null,
    val backgroundWorkSummary: String? = null,
    val liveSurfaceDeviceName: String? = null,
    val onSwitchHost: (() -> Unit)? = null,
    val onOpenServerUrl: ((String) -> Unit)? = null,
    val onOpenFlowDetail: (() -> Unit)? = null,
    val onOpenSchedules: (() -> Unit)? = null,
    val onOpenAgents: (() -> Unit)? = null,
    val onOpenArtifacts: (() -> Unit)? = null,
    val onOpenWorkItems: (() -> Unit)? = null,
    val onOpenDiff: (() -> Unit)? = null,
    val onOpenGithub: (() -> Unit)? = null,
    val onOpenLiveSurface: (() -> Unit)? = null,
)

internal fun executionHostLabel(host: HostProfile): String {
    val place = if (host.transportKind == TailscaleTransportKind.LAN_FALLBACK) "로컬" else "원격"
    return "$place · ${host.displayName}"
}

@Composable
fun HostResourcesSheet(
    state: HostResourcesUiState,
    currentProjectId: String?,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    onHidePressure: ((HostPressureHideMode) -> Unit)? = null,
    onShowPressure: () -> Unit = {},
    executionHost: String? = null,
    overview: SessionOverviewBindings? = null,
) {
    if (!state.sheetOpen) return
    NaraSheet(
        title = if (overview != null) "스레드" else "한눈에 보기",
        sheetId = "host-resources-sheet",
        onDismiss = onDismiss,
        modifier = modifier,
    ) {
        HostResourcesSheetBody(
            state = state,
            currentProjectId = currentProjectId,
            onHidePressure = onHidePressure,
            onShowPressure = onShowPressure,
            executionHost = executionHost,
            overview = overview,
        )
    }
}

@Composable
fun HostResourcesSheetBody(
    state: HostResourcesUiState,
    currentProjectId: String?,
    modifier: Modifier = Modifier,
    onHidePressure: ((HostPressureHideMode) -> Unit)? = null,
    onShowPressure: () -> Unit = {},
    executionHost: String? = null,
    overview: SessionOverviewBindings? = null,
) {
    val alert = HostResourcesFormatter.formatPressureAlert(state.visiblePressure, compact = false)
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .fillMaxWidth()
            .verticalScroll(rememberScrollState())
            .padding(bottom = AgentFlowSpacing.s2u)
            .testTag("host-resources-sheet"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (!overview?.sessionStatusLabel.isNullOrBlank()) {
            NaraRow(
                title = "상태",
                trailing = overview?.sessionStatusLabel,
                modifier = Modifier.testTag("overview-session-status"),
            )
        }
        if (!executionHost.isNullOrBlank()) {
            NaraRow(
                title = executionHost,
                trailing = if (overview?.onSwitchHost != null) "전환" else null,
                leading = {
                    Icon(
                        imageVector = DsIcons.Device,
                        contentDescription = "실행 기기",
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                },
                onClick = overview?.onSwitchHost,
                modifier = Modifier.testTag("host-execution-host"),
            )
        }
        if (alert != null) {
            val detailReason = listOfNotNull(
                alert.reason?.takeIf { it.isNotBlank() },
                alert.metrics.takeIf { it.isNotBlank() },
            ).joinToString("\n").ifBlank { null }
            NaraNote(
                title = alert.title,
                reason = detailReason,
                isError = false,
                modifier = Modifier.testTag("host-resource-detail-note"),
            )
        }
        if (state.isPressureHidden) {
            NaraRow(
                title = "숨긴 알림 다시 보기",
                onClick = onShowPressure,
                modifier = Modifier.testTag("host-pressure-show"),
            )
        } else if (onHidePressure != null && HostPressureHidePolicy.canHide(alert?.kind)) {
            HostPressureHideRows(onHide = onHidePressure)
        }
        HostServersSection(
            servers = state.servers,
            currentProjectId = currentProjectId,
            onOpenServerUrl = overview?.onOpenServerUrl,
        )
        if (overview != null) {
            SessionOverviewSection(overview = overview)
        }
    }
}

@Composable
private fun SessionOverviewSection(overview: SessionOverviewBindings) {
    val tokens = AgentFlowTokens.colors
    val data = overview.data
    val schedulesSummary = if (data.schedulesLoadError != null && data.schedules.totalCount == 0) {
        "불러오기 실패"
    } else {
        SessionOverviewFormatter.formatSchedulesSummary(data.schedules)
    }
    val agentsTrailing = when {
        overview.totalAgentsCount > 0 -> "${overview.runningAgentsCount}/${overview.totalAgentsCount}"
        else -> "없음"
    }
    val agentsSubtitle = if (overview.failedAgentsCount > 0) "실패 ${overview.failedAgentsCount}건" else null
    val workItemsCount = SessionOverviewFormatter.formatWorkItemsCount(overview.workItems)
    val diffText = SessionOverviewFormatter.formatDiffSummary(data.diff)
    val artifactsCount = SessionOverviewFormatter.formatArtifactsCount(data.artifacts)
    val githubCount = SessionOverviewFormatter.formatGithubCount(data.github)
    val liveSurfaceName = SessionOverviewFormatter.formatLiveSurfaceLabel(overview.liveSurfaceDeviceName)

    if (data.flow.shouldRender) {
        Column(
            modifier = Modifier.fillMaxWidth().testTag("overview-flow-section"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = AgentFlowSpacing.s2u),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "진행",
                    style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.fg2,
                )
                if (overview.onOpenFlowDetail != null) {
                    Box(
                        modifier = Modifier
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .clip(RoundedCornerShape(AgentFlowRadius.md))
                            .clickable(role = Role.Button, onClick = overview.onOpenFlowDetail)
                            .padding(horizontal = AgentFlowSpacing.s2u)
                            .testTag("overview-flow-detail"),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = "자세히",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                        )
                    }
                }
            }
            NaraFlow(
                steps = data.flow.steps.toNaraFlowSteps(),
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u),
            )
        }
    }

    if (overview.onOpenSchedules != null) {
        NaraRow(
            title = "스레드 자동화",
            trailing = schedulesSummary,
            leading = {
                Icon(
                    imageVector = DsIcons.Schedule,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            onClick = overview.onOpenSchedules,
            modifier = Modifier.testTag("overview-schedules-row"),
        )
    }

    if (overview.sessionAgentsAvailable) {
        val summaryTrailing = when {
            overview.sessionAgentsPage != null -> SessionOverviewFormatter.formatAgentsSummary(
                page = overview.sessionAgentsPage,
                loadedItemsCount = overview.sessionAgentsLoadedCount,
            )
            !overview.sessionAgentsError.isNullOrBlank() -> "확인할 수 없음"
            overview.sessionAgentsLoading -> "확인 중…"
            else -> "확인할 수 없음"
        }
        NaraRow(
            title = "에이전트",
            subtitle = overview.sessionAgentsPage?.formatSummarySubtitle(overview.sessionAgentsLoadedCount),
            trailing = summaryTrailing,
            leading = {
                Icon(
                    imageVector = DsIcons.Agents,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            onClick = overview.onOpenAgents,
            modifier = Modifier.testTag("overview-agents-row"),
        )
    }

    if (artifactsCount != null) {
        NaraRow(
            title = "결과",
            trailing = artifactsCount,
            leading = {
                Icon(
                    imageVector = DsIcons.TabEvidence,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            onClick = overview.onOpenArtifacts,
            modifier = Modifier.testTag("overview-artifacts-row"),
        )
    }

    if (workItemsCount != null) {
        NaraRow(
            title = "할 일",
            trailing = workItemsCount,
            leading = {
                Icon(
                    imageVector = DsIcons.Checklist,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            onClick = overview.onOpenWorkItems,
            modifier = Modifier.testTag("overview-work-items-row"),
        )
    }

    if (diffText != null) {
        NaraRow(
            title = "변경 파일",
            trailing = diffText,
            leading = {
                Icon(
                    imageVector = DsIcons.Changes,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            onClick = overview.onOpenDiff,
            modifier = Modifier.testTag("overview-diff-row"),
        )
    }

    if (githubCount != null) {
        NaraRow(
            title = "이슈 · PR",
            trailing = githubCount,
            leading = {
                Icon(
                    imageVector = DsIcons.GlyphPrOpen,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            onClick = overview.onOpenGithub,
            modifier = Modifier.testTag("overview-github-row"),
        )
    }

    if (liveSurfaceName != null) {
        NaraRow(
            title = "실행 화면",
            trailing = liveSurfaceName,
            leading = {
                Icon(
                    imageVector = DsIcons.Device,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            onClick = overview.onOpenLiveSurface,
            modifier = Modifier.testTag("overview-live-surface-row"),
        )
    }

    val backgroundWork = overview.backgroundWorkSummary?.takeIf { it.isNotBlank() }
    if (backgroundWork != null) {
        NaraRow(
            title = "백그라운드 작업",
            trailing = backgroundWork,
            leading = {
                Icon(
                    imageVector = DsIcons.Operations,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            modifier = Modifier.testTag("overview-background-work-row"),
        )
    }

    if (overview.onSwitchHost != null) {
        NaraRow(
            title = "다른 기기에서 이어보기",
            leading = {
                Icon(
                    imageVector = DsIcons.Device,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            onClick = overview.onSwitchHost,
            modifier = Modifier.testTag("overview-continue-host-row"),
        )
    }
}

@Composable
private fun HostPressureHideRows(onHide: (HostPressureHideMode) -> Unit) {
    Column(modifier = Modifier.fillMaxWidth().testTag("host-pressure-hide")) {
        Text(
            text = "이 기기에서 알림 숨기기",
            style = MaterialTheme.typography.labelMedium,
            color = AgentFlowTokens.colors.fg3,
            modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
        )
        HostPressureHideMode.entries.forEach { mode ->
            NaraRow(
                title = mode.label,
                onClick = { onHide(mode) },
                modifier = Modifier.testTag("host-pressure-hide-${mode.name}"),
            )
        }
    }
}

@Composable
fun HostServersSection(
    servers: List<HostLocalServerDto>,
    currentProjectId: String?,
    modifier: Modifier = Modifier,
    onOpenServerUrl: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val visibleServers = HostResourcesFormatter.sortAndFilterServers(
        servers = servers,
        currentProjectId = currentProjectId,
        mobileOnly = true,
    )
    val hasCurrentProjectServer = !currentProjectId.isNullOrBlank() &&
        visibleServers.any {
            HostServerSource.fromWire(it.source) == HostServerSource.PROJECT &&
                it.projectId == currentProjectId
        }
    var userExpanded by rememberSaveable { mutableStateOf<Boolean?>(null) }
    var showAll by rememberSaveable { mutableStateOf(false) }
    val expanded = userExpanded ?: hasCurrentProjectServer

    if (visibleServers.isEmpty()) {
        Column(modifier = modifier.fillMaxWidth().testTag("host-servers-section")) {
            NaraRow(
                title = "실행 중인 서버",
                trailing = "없음",
                leading = {
                    Icon(
                        imageVector = DsIcons.Channels,
                        contentDescription = null,
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                },
            )
        }
        return
    }

    val initialCount = HostResourcesFormatter.INITIAL_SERVER_COUNT
    val hiddenCount = (visibleServers.size - initialCount).coerceAtLeast(0)
    val initialSlice = visibleServers.take(initialCount)
    val overflowSlice = if (showAll) visibleServers.drop(initialCount) else emptyList()

    Column(
        modifier = modifier.fillMaxWidth().testTag("host-servers-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
    ) {
        NaraRow(
            title = "실행 중인 서버",
            trailing = visibleServers.size.toString(),
            leading = {
                Icon(
                    imageVector = DsIcons.Channels,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            onClick = { userExpanded = !expanded },
            modifier = Modifier.testTag("host-servers-toggle"),
        )
        if (expanded) {
            initialSlice.forEach { server ->
                HostServerRow(server = server, onOpenServerUrl = onOpenServerUrl)
            }
            if (hiddenCount > 0) {
                NaraRow(
                    title = if (showAll) "접기" else "더 보기 $hiddenCount",
                    leading = {
                        Icon(
                            imageVector = if (showAll) DsIcons.ChevronUp else DsIcons.ChevronDown,
                            contentDescription = null,
                            tint = tokens.fg3,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    },
                    onClick = { showAll = !showAll },
                    modifier = Modifier.testTag("host-servers-more"),
                )
            }
            overflowSlice.forEach { server ->
                HostServerRow(server = server, onOpenServerUrl = onOpenServerUrl)
            }
        }
    }
}

@Composable
private fun HostServerRow(
    server: HostLocalServerDto,
    onOpenServerUrl: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val uriHandler = LocalUriHandler.current
    val source = HostServerSource.fromWire(server.source)
    val icon = when (source) {
        HostServerSource.PROJECT -> DsIcons.Folder
        HostServerSource.AGENT -> DsIcons.Terminal
        HostServerSource.HOST -> DsIcons.Device
    }
    val safeUrl = SessionOverviewFormatter.safeExternalUri(server.url)
    val clickAction: (() -> Unit)? = safeUrl?.let { url ->
        when {
            onOpenServerUrl != null -> { { onOpenServerUrl(url) } }
            !SessionOverviewFormatter.isLoopbackHost(url) -> { { runCatching { uriHandler.openUri(url) } } }
            else -> null
        }
    }
    NaraRow(
        title = HostResourcesFormatter.formatServerAddress(server),
        subtitle = HostResourcesFormatter.formatServerSubtitle(server),
        leading = {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = tokens.fg3,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
        },
        onClick = clickAction,
        modifier = Modifier.testTag("host-server-row"),
    )
}
