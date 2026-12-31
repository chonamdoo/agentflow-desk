package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
fun NaraUpdateNoticeDot(
    label: String,
    modifier: Modifier = Modifier,
    testTag: String = "update-notice-dot",
    asRowState: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    Box(
        modifier = modifier
            .size(AgentFlowSpacing.s1_5u)
            .clip(CircleShape)
            .background(tokens.amb, CircleShape)
            .testTag(testTag)
            .semantics {
                if (asRowState) stateDescription = label else contentDescription = label
            },
    )
}
