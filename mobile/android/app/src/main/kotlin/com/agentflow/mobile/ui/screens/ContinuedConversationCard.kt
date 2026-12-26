package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
internal fun ContinuedConversationCard(onOpen: () -> Unit) {
    DsCard(modifier = Modifier.testTag("continued-conversation")) {
        SectionLabel("이어진 대화")
        Text(
            "새 대화에서 이어졌어요",
            style = MaterialTheme.typography.titleSmall,
            color = AgentFlowTokens.colors.fg,
        )
        Text(
            "마지막에 보낸 말은 새 대화로 이어졌어요. 여기 있던 대화와 쓰던 글은 그대로 남아 있어요.",
            style = MaterialTheme.typography.bodyMedium,
            color = AgentFlowTokens.colors.fg2,
        )
        PrimaryActionButton(
            label = "열기",
            onClick = onOpen,
            modifier = Modifier.fillMaxWidth().semantics { contentDescription = "새 대화 열기" },
        )
    }
}
