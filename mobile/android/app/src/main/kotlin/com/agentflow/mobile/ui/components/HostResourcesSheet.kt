package com.agentflow.mobile.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.network.dto.HostLocalServerDto

@Composable
fun HostResourcesSheet(
    state: HostResourcesUiState,
    currentProjectId: String?,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    onOpenProjectServer: ((HostLocalServerDto) -> Unit)? = null,
) {
    if (!state.sheetOpen) return
    val alert = if (state.offline) {
        null
    } else {
        HostResourcesFormatter.formatPressureAlert(state.resources, compact = false)
    }
    NaraSheet(
        title = "호스트 상태",
        sheetId = "host-resources-sheet",
        onDismiss = onDismiss,
        modifier = modifier,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(bottom = AgentFlowSpacing.s2u)
                .testTag("host-resources-sheet"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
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
            HostServersSection(
                servers = state.servers,
                currentProjectId = currentProjectId,
                onOpenProjectServer = if (onOpenProjectServer != null) {
                    { server ->
                        onDismiss()
                        onOpenProjectServer(server)
                    }
                } else {
                    null
                },
            )
        }
    }
}

@Composable
fun HostServersSection(
    servers: List<HostLocalServerDto>,
    currentProjectId: String?,
    modifier: Modifier = Modifier,
    onOpenProjectServer: ((HostLocalServerDto) -> Unit)? = null,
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
                HostServerRow(
                    server = server,
                    currentProjectId = currentProjectId,
                    onOpenProjectServer = onOpenProjectServer,
                )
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
                HostServerRow(
                    server = server,
                    currentProjectId = currentProjectId,
                    onOpenProjectServer = onOpenProjectServer,
                )
            }
        }
    }
}

@Composable
private fun HostServerRow(
    server: HostLocalServerDto,
    currentProjectId: String?,
    onOpenProjectServer: ((HostLocalServerDto) -> Unit)?,
) {
    val tokens = AgentFlowTokens.colors
    val source = HostServerSource.fromWire(server.source)
    val icon = when (source) {
        HostServerSource.PROJECT -> DsIcons.Folder
        HostServerSource.AGENT -> DsIcons.Terminal
        HostServerSource.HOST -> DsIcons.Device
    }
    val canOpen = onOpenProjectServer != null &&
        HostResourcesFormatter.canOpenServerOnMobile(server, currentProjectId)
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
        onClick = if (canOpen) ({ onOpenProjectServer?.invoke(server) }) else null,
        modifier = Modifier.testTag("host-server-row"),
    )
}
