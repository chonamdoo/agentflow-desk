package com.agentflow.mobile.core.designsystem.components

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

enum class ButtonPhase { IDLE, SUBMITTING, WAITING_SNAPSHOT }

private val ButtonShape = RoundedCornerShape(AgentFlowRadius.md)
private val ButtonPadding = PaddingValues(horizontal = AgentFlowLegacySpacing.dp15, vertical = AgentFlowSpacing.s2u)

@Composable
private fun ButtonLabel(label: String, icon: ImageVector?, tint: Color) {
    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u), verticalAlignment = Alignment.CenterVertically) {
        if (icon != null) Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(18.dp))
        Text(
            text = label,
            style = MaterialTheme.typography.titleMedium,
            textAlign = TextAlign.Center,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
fun PrimaryActionButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    icon: ImageVector? = null,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scaleState = animateFloatAsState(
        targetValue = if (enabled && pressed) AgentFlowMotion.PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "primary-btn-scale",
    )
    Button(
        onClick = onClick,
        enabled = enabled,
        interactionSource = interactionSource,
        modifier = modifier
            .graphicsLayer {
                val scale = scaleState.value
                scaleX = scale
                scaleY = scale
            }
            .heightIn(min = AgentFlowComponentSize.controlLg),
        shape = ButtonShape,
        colors = ButtonDefaults.buttonColors(
            containerColor = tokens.action,
            contentColor = tokens.actionInk,
            disabledContainerColor = tokens.s2,
            disabledContentColor = tokens.fg4,
        ),
        contentPadding = ButtonPadding,
    ) { ButtonLabel(label, icon, if (enabled) tokens.actionInk else tokens.fg4) }
}

@Composable
fun SecondaryActionButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    icon: ImageVector? = null,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scaleState = animateFloatAsState(
        targetValue = if (enabled && pressed) AgentFlowMotion.PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "secondary-btn-scale",
    )
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        interactionSource = interactionSource,
        modifier = modifier
            .graphicsLayer {
                val scale = scaleState.value
                scaleX = scale
                scaleY = scale
            }
            .heightIn(min = AgentFlowComponentSize.controlLg),
        shape = ButtonShape,
        border = if (enabled) BorderStroke(AgentFlowBorder.hairline, tokens.line) else null,
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = tokens.secondaryAction,
            contentColor = tokens.fg,
            disabledContainerColor = tokens.s2,
            disabledContentColor = tokens.fg4,
        ),
        contentPadding = ButtonPadding,
    ) { ButtonLabel(label, icon, if (enabled) tokens.fg else tokens.fg4) }
}

@Composable
fun PhasedActionButton(
    label: String,
    phase: ButtonPhase,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
) {
    val tokens = AgentFlowTokens.colors
    when (phase) {
        ButtonPhase.IDLE -> PrimaryActionButton(label, onClick, modifier, icon = icon)
        ButtonPhase.SUBMITTING -> PrimaryActionButton("보내는 중", {}, modifier, enabled = false)
        ButtonPhase.WAITING_SNAPSHOT -> OutlinedButton(
            onClick = {},
            enabled = false,
            modifier = modifier.heightIn(min = AgentFlowComponentSize.controlLg),
            shape = ButtonShape,
            border = null,
            colors = ButtonDefaults.outlinedButtonColors(disabledContainerColor = tokens.s2, disabledContentColor = tokens.fg4),
            contentPadding = ButtonPadding,
        ) { ButtonLabel("다음 스냅샷 대기", DsIcons.Hourglass, tokens.fg4) }
    }
}
