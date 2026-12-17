package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextDecoration
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
fun <T> ChoiceStrip(
    items: List<T>,
    selected: T,
    label: (T) -> String,
    choose: (T) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = AgentFlowTokens.colors
    Row(
        modifier.horizontalScroll(rememberScrollState()).selectableGroup(),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        items.forEach { item ->
            val active = item == selected
            Text(
                label(item),
                Modifier.heightIn(min = AgentFlowSpacing.s8u)
                    .selectable(active, role = Role.Tab, onClick = { choose(item) })
                    .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s3u),
                color = if (active) colors.fg else colors.fg2,
                style = MaterialTheme.typography.labelLarge,
                textDecoration = if (active) TextDecoration.Underline else TextDecoration.None,
            )
        }
    }
}
