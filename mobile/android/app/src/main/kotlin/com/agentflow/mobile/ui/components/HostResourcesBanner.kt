package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.nara.NaraResourceBanner
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
fun HostResourcesBanner(
    state: HostResourcesUiState,
    currentProjectId: String?,
    onOpenSheet: () -> Unit,
    modifier: Modifier = Modifier,
) {
    if (state.offline || state.sheetOpen) return
    val alert = if (state.showBanner) {
        HostResourcesFormatter.formatPressureAlert(state.resources, compact = true)
    } else {
        null
    }
    if (alert != null) {
        Box(
            modifier = modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u)
                .testTag("host-resource-alert"),
        ) {
            NaraResourceBanner(
                title = alert.title,
                valueText = alert.metrics,
                onView = onOpenSheet,
                offline = state.offline,
            )
        }
        return
    }
    if (state.showServerTrigger(currentProjectId)) {
        val tokens = AgentFlowTokens.colors
        val count = state.visibleProjectServers(currentProjectId).size
        val shape = RoundedCornerShape(AgentFlowRadius.lg)
        Box(
            modifier = modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u)
                .clip(shape)
                .background(tokens.s1, shape)
                .border(AgentFlowBorder.hairline, tokens.line, shape)
                .testTag("host-resources-sheet-trigger"),
        ) {
            NaraRow(
                title = "실행 중인 서버",
                trailing = count.toString(),
                leading = {
                    Icon(
                        imageVector = DsIcons.Channels,
                        contentDescription = null,
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                },
                onClick = onOpenSheet,
            )
        }
    }
}
