package com.agentflow.mobile.ui.components

import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.components.ProviderBrandBadge
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale

@Composable
internal fun ComposerPickerChip(
    label: String,
    actionLabel: String,
    enabled: Boolean,
    background: Color,
    modifier: Modifier = Modifier,
    highlighted: Boolean = false,
    accessibleLabel: String = label,
    showShieldWarning: Boolean = false,
    providerId: String? = null,
    providerName: String? = null,
    metaLabel: String? = null,
    showChevron: Boolean = false,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    val interactions = remember { MutableInteractionSource() }
    val focused by interactions.collectIsFocusedAsState()
    val target = AgentFlowComponentSize.controlMd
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
                .clip(shape)
                .background(if (focused && enabled) tokens.liftControl else background)
                .indication(interactions, LocalIndication.current)
                .testTag("composer-picker-pill")
                .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s1_5u),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (!providerId.isNullOrBlank()) {
                ProviderBrandBadge(
                    providerId = providerId,
                    displayName = providerName ?: providerId,
                    size = 16.dp,
                    showTile = false,
                )
            }
            Text(
                text = label,
                style = MaterialTheme.typography.labelLarge.copy(
                    fontSize = AgentFlowTypeScale.xs2Size,
                    fontWeight = FontWeight.Medium,
                ),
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
            if (!metaLabel.isNullOrBlank()) {
                Text(
                    text = metaLabel,
                    style = MaterialTheme.typography.labelMedium.copy(
                        fontSize = AgentFlowTypeScale.xs2Size,
                        fontWeight = FontWeight.Normal,
                    ),
                    color = if (enabled) tokens.fg3 else tokens.fg4,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (showChevron) {
                Icon(
                    imageVector = DsIcons.ChevronDown,
                    contentDescription = null,
                    tint = if (enabled) tokens.fg3 else tokens.fg4,
                    modifier = Modifier.testTag("composer-picker-arrow").size(AgentFlowComponentSize.iconMd),
                )
            }
            if (showShieldWarning) {
                Icon(
                    imageVector = DsIcons.Shield,
                    contentDescription = "전체 허용 경고",
                    tint = if (enabled) tokens.fg else tokens.fg4,
                    modifier = Modifier.testTag("composer-model-shield").size(AgentFlowComponentSize.iconMd),
                )
            }
        }
    }
}
