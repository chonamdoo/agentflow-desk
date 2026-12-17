package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.ui.components.AgentFlowTopBar

internal enum class ProjectDrawer { MENU, RECENT }

@Composable
internal fun ProjectListHeader(onOpenDrawer: (ProjectDrawer) -> Unit) {
    val colors = AgentFlowTokens.colors
    AgentFlowTopBar(
        title = "프로젝트 목록",
        leading = {
            FloatingDrawerButton(onClick = { onOpenDrawer(ProjectDrawer.MENU) }, modifier = Modifier.testTag("project-drawer-button"))
        },
        trailing = {
            IconButton(onClick = { onOpenDrawer(ProjectDrawer.RECENT) }) {
                Box(
                    Modifier.size(AgentFlowComponentSize.controlMd)
                        .background(colors.s1, CircleShape)
                        .border(AgentFlowBorder.hairline, colors.line, CircleShape),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(DsIcons.Recent, "최근 대화", tint = colors.fg2)
                }
            }
        },
    )
}

@Composable
internal fun ProjectDetailHeader(
    onBack: (() -> Unit)?,
    onSearch: () -> Unit,
    onAllWork: () -> Unit,
) {
    val colors = AgentFlowTokens.colors
    var expanded by remember { mutableStateOf(false) }
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Text(
            "프로젝트",
            style = MaterialTheme.typography.titleMedium,
            color = colors.fg,
            modifier = Modifier.semantics { heading() },
        )
        if (onBack != null) {
            IconButton(onClick = onBack, modifier = Modifier.align(Alignment.CenterStart)) {
                Icon(DsIcons.Chevron, "프로젝트 목록", Modifier.rotate(180f), tint = colors.fg)
            }
        }
        Box(Modifier.align(Alignment.CenterEnd)) {
            IconButton(onClick = { expanded = true }) {
                Icon(DsIcons.ChevronDown, "프로젝트 도구", tint = colors.fg2)
            }
            DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
                DropdownMenuItem(text = { Text("전체 대화 검색") }, onClick = { expanded = false; onSearch() })
                DropdownMenuItem(text = { Text("전체 작업 · PR") }, onClick = { expanded = false; onAllWork() })
            }
        }
    }
}
