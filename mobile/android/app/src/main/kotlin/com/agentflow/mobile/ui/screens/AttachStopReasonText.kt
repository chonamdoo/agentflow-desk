package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AttachStopReason

@Composable
fun AttachStopReasonText(reason: AttachStopReason, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
    ) {
        Text("멈춘 까닭: ${reason.summary}", style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
        Text("다음에 할 일: ${reason.nextStep}", style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
    }
}
