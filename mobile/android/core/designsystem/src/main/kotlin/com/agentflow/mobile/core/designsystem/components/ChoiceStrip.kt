package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
fun <T> ChoiceStrip(
    items: List<T>,
    selected: T,
    label: (T) -> String,
    choose: (T) -> Unit,
    modifier: Modifier = Modifier,
    navigation: Boolean = false,
) {
    val colors = AgentFlowTokens.colors
    val strip = if (navigation) modifier.fillMaxWidth().drawBehind {
        drawLine(colors.line, Offset(0f, size.height), Offset(size.width, size.height), AgentFlowBorder.hairline.toPx())
    } else modifier
    Row(
        strip.horizontalScroll(rememberScrollState()).selectableGroup(),
        horizontalArrangement = if (navigation) Arrangement.SpaceBetween else Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        items.forEach { item ->
            val active = item == selected
            val indicator = if (navigation && active) Modifier.drawBehind {
                val stroke = AgentFlowBorder.focus.toPx()
                val y = size.height - stroke / 2
                drawLine(colors.accent, Offset(0f, y), Offset(size.width, y), stroke)
            } else Modifier
            Text(
                label(item),
                indicator.heightIn(min = if (navigation) AgentFlowComponentSize.controlMd else AgentFlowSpacing.s8u)
                    .selectable(active, role = Role.Tab, onClick = { choose(item) })
                    .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s3u),
                color = if (!active) colors.fg2 else if (navigation) colors.accent else colors.fg,
                style = if (navigation) MaterialTheme.typography.labelMedium else MaterialTheme.typography.labelLarge,
                textDecoration = if (active && !navigation) TextDecoration.Underline else TextDecoration.None,
            )
        }
    }
}

@Composable
fun <T> AgentFlowSegmentedTabs(
    items: List<T>,
    selected: T,
    label: (T) -> String,
    choose: (T) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = AgentFlowTokens.colors
    Row(
        modifier.fillMaxWidth().background(colors.s1, RoundedCornerShape(AgentFlowRadius.md))
            .padding(AgentFlowSpacing.s1u).selectableGroup(),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        items.forEach { item ->
            val active = item == selected
            Box(
                Modifier.weight(1f).clip(RoundedCornerShape(AgentFlowRadius.sm))
                    .background(if (active) colors.accentTint else colors.s1)
                    .selectable(active, role = Role.Tab, onClick = { choose(item) })
                    .heightIn(min = AgentFlowComponentSize.composerButton),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    label(item),
                    color = if (active) colors.accentTintInk else colors.fg2,
                    style = MaterialTheme.typography.labelLarge,
                    textAlign = TextAlign.Center,
                )
            }
        }
    }
}
