package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraHeadAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.ui.components.tabTopBarMinHeight

internal enum class ProjectDrawer { MENU, RECENT }

@Composable
internal fun ProjectListHeader(
    onOpenDrawer: (ProjectDrawer) -> Unit,
    modifier: Modifier = Modifier,
) {
    val config = LocalConfiguration.current
    val minHeight = tabTopBarMinHeight(config.screenWidthDp, config.screenHeightDp)
    Row(
        modifier = modifier
            .testTag("agentflow-top-bar")
            .fillMaxWidth()
            .heightIn(min = minHeight)
            .padding(
                start = AgentFlowSpacing.s3u,
                top = AgentFlowSpacing.s1u,
                end = AgentFlowSpacing.s1u,
                bottom = AgentFlowSpacing.s1u,
            ),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FloatingDrawerButton(
            onClick = { onOpenDrawer(ProjectDrawer.MENU) },
            modifier = Modifier.testTag("project-drawer-button"),
        )
        NaraHead(
            title = "프로젝트 목록",
            actions = listOf(
                NaraHeadAction(
                    contentDescription = "최근 대화",
                    icon = DsIcons.Recent,
                    onClick = { onOpenDrawer(ProjectDrawer.RECENT) },
                ),
            ),
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
internal fun ProjectDetailHeader(
    title: String,
    backLabel: String?,
    onBack: (() -> Unit)?,
    onSearch: () -> Unit,
    onAllWork: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var expanded by remember { mutableStateOf(false) }
    val customBackDescription = backLabel?.takeIf { onBack != null && it != "뒤로" }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(end = AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (customBackDescription != null && onBack != null) {
            val backSource = remember { MutableInteractionSource() }
            val backFocused by backSource.collectIsFocusedAsState()
            IconButton(
                onClick = onBack,
                interactionSource = backSource,
                modifier = Modifier
                    .padding(start = AgentFlowSpacing.s2u)
                    .size(NaraTouchMetrics.touchTarget)
                    .naraFocusBorder(backFocused, RoundedCornerShape(AgentFlowRadius.md)),
            ) {
                Icon(
                    imageVector = DsIcons.Back,
                    contentDescription = customBackDescription,
                    tint = tokens.fg2,
                )
            }
        }
        NaraHead(
            title = title,
            onBack = if (customBackDescription == null) onBack else null,
            modifier = Modifier.weight(1f),
        )
        Box {
            val toolsSource = remember { MutableInteractionSource() }
            val toolsFocused by toolsSource.collectIsFocusedAsState()
            IconButton(
                onClick = { expanded = true },
                interactionSource = toolsSource,
                modifier = Modifier
                    .size(NaraTouchMetrics.touchTarget)
                    .naraFocusBorder(toolsFocused, RoundedCornerShape(AgentFlowRadius.md)),
            ) {
                Icon(
                    imageVector = DsIcons.Dots,
                    contentDescription = "프로젝트 도구",
                    tint = tokens.fg2,
                )
            }
            DropdownMenu(
                expanded = expanded,
                onDismissRequest = { expanded = false },
                containerColor = tokens.sheetBg,
            ) {
                DropdownMenuItem(
                    text = { Text("전체 대화 검색", color = tokens.fg) },
                    onClick = {
                        expanded = false
                        onSearch()
                    },
                )
                DropdownMenuItem(
                    text = { Text("전체 작업 · PR", color = tokens.fg) },
                    onClick = {
                        expanded = false
                        onAllWork()
                    },
                )
            }
        }
    }
}
