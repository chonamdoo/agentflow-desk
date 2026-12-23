package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
internal fun NewChatStartLine(text: String, modifier: Modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u)) {
    Text(
        text = text,
        modifier = modifier.fillMaxWidth().testTag("new-chat-start-line"),
        style = MaterialTheme.typography.labelSmall,
        color = AgentFlowTokens.colors.fg3,
    )
}
