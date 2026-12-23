package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.ui.components.ConversationHeader

@Composable
internal fun ChatWithoutProjects(
    onOpenDrawer: () -> Unit,
    onOpenProjects: () -> Unit,
    status: @Composable () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier.fillMaxSize().background(AgentFlowTokens.colors.bg)) {
        ConversationHeader(
            title = "AgentFlow",
            subtitle = null,
            leading = { FloatingDrawerButton(onClick = onOpenDrawer, modifier = Modifier.testTag("home-drawer-button")) },
            trailing = status,
        )
        Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            EmptyStateCard(
                title = "아직 프로젝트가 없어요",
                body = "프로젝트를 추가하면 대화를 시작할 수 있어요.",
                modifier = Modifier
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = AgentFlowSpacing.s4u)
                    .testTag("chat-without-projects"),
                actionLabel = "프로젝트 추가하러 가기",
                onAction = onOpenProjects,
            )
        }
    }
}
