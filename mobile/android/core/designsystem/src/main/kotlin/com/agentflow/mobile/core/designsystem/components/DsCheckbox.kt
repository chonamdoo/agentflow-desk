package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowOpacity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
fun DsCheckbox(checked: Boolean, modifier: Modifier = Modifier, enabled: Boolean = true) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.checkbox)
    val look = if (checked) Modifier.background(tokens.action, shape) else Modifier.border(CHECKBOX_BORDER, tokens.fg3, shape)
    Box(
        modifier.alpha(if (enabled) 1f else AgentFlowOpacity.DISABLED).size(CHECKBOX_SIZE).then(look),
        contentAlignment = Alignment.Center,
    ) {
        if (checked) Icon(DsIcons.Check, contentDescription = null, modifier = Modifier.size(CHECKBOX_MARK), tint = tokens.actionInk)
    }
}

private val CHECKBOX_SIZE = 20.dp
private val CHECKBOX_MARK = 14.dp
private val CHECKBOX_BORDER = 1.5.dp
