package com.agentflow.mobile.ui.components

import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
internal fun ComposerPickerChip(
    label: String,
    actionLabel: String,
    enabled: Boolean,
    background: Color,
    modifier: Modifier = Modifier,
    highlighted: Boolean = false,
    accessibleLabel: String = label,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    val interactions = remember { MutableInteractionSource() }
    val focused by interactions.collectIsFocusedAsState()
    val target = AgentFlowComponentSize.controlMd
    val stroke = if (focused && enabled) AgentFlowBorder.thick else AgentFlowBorder.hairline
    val edge = when {
        !enabled -> tokens.line
        focused -> tokens.ring
        else -> tokens.line2
    }
    Box(
        modifier = modifier
            .sizeIn(minWidth = target, minHeight = target)
            .semantics { contentDescription = "$actionLabel, $accessibleLabel" }
            .clip(shape)
            .clickable(
                enabled = enabled,
                interactionSource = interactions,
                indication = null,
                role = Role.Button,
                onClickLabel = actionLabel,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            modifier = Modifier
                .heightIn(min = AgentFlowComponentSize.controlSm)
                .border(stroke, if (focused || background != Color.Transparent) edge else Color.Transparent, shape)
                .clip(shape)
                .background(background)
                .indication(interactions, LocalIndication.current)
                .testTag("composer-picker-pill")
                .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s1_5u + AgentFlowBorder.hairline),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.labelLarge,
                color = when {
                    !enabled -> tokens.fg4
                    highlighted -> tokens.fg
                    else -> tokens.fg2
                },
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            Icon(
                imageVector = DsIcons.ChevronDown,
                contentDescription = null,
                tint = if (enabled) tokens.fg3 else tokens.fg4,
                modifier = Modifier.testTag("composer-picker-arrow").size(AgentFlowComponentSize.iconMd),
            )
        }
    }
}
