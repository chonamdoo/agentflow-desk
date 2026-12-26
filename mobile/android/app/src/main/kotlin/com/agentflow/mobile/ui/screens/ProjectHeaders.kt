package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Box
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraHeadAction
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

internal enum class ProjectDrawer { MENU, RECENT }

@Composable
internal fun ProjectListHeader(onOpenDrawer: (ProjectDrawer) -> Unit) {
    NaraHead(
        title = "프로젝트 목록",
        actions = listOf(
            NaraHeadAction(
                contentDescription = "빠른 메뉴 열기",
                icon = DsIcons.DrawerMenu,
                onClick = { onOpenDrawer(ProjectDrawer.MENU) },
            ),
            NaraHeadAction(
                contentDescription = "최근 대화",
                icon = DsIcons.Recent,
                onClick = { onOpenDrawer(ProjectDrawer.RECENT) },
            ),
        ),
        modifier = Modifier.testTag("project-drawer-button"),
    )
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
    Box {
        NaraHead(
            title = title,
            onBack = onBack,
            actions = listOfNotNull(
                if (onBack != null && backLabel != null && backLabel != "뒤로") {
                    NaraHeadAction(
                        contentDescription = backLabel,
                        icon = DsIcons.Folder,
                        onClick = onBack,
                    )
                } else {
                    null
                },
                NaraHeadAction(
                    contentDescription = "프로젝트 도구",
                    icon = DsIcons.Dots,
                    onClick = { expanded = true },
                ),
            ),
        )
        DropdownMenu(
            expanded = expanded,
            onDismissRequest = { expanded = false },
            containerColor = tokens.s1,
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
