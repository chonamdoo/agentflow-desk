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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.svg.SvgDecoder
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowOpacity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

enum class ButtonPhase { IDLE, SUBMITTING, WAITING_SNAPSHOT }

private val ButtonShape = RoundedCornerShape(AgentFlowRadius.lg)
private val ButtonPadding = PaddingValues(horizontal = AgentFlowLegacySpacing.dp15, vertical = AgentFlowSpacing.s2u)

@Composable
private fun ButtonLabel(label: String, icon: ImageVector?, tint: Color, wrapLabel: Boolean = false) {
    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u), verticalAlignment = Alignment.CenterVertically) {
        if (icon != null) Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(18.dp))
        Text(
            text = label,
            style = MaterialTheme.typography.titleMedium.let { if (wrapLabel) it.breakingAtWords() else it },
            textAlign = TextAlign.Center,
            maxLines = if (wrapLabel) Int.MAX_VALUE else 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

internal fun primaryDisabledContainerColor(tokens: AgentFlowColors): Color =
    if (tokens.isDark) tokens.s2 else tokens.sunk

internal fun primaryDisabledContentColor(tokens: AgentFlowColors): Color =
    if (tokens.isDark) tokens.fg4 else tokens.fg3

@Composable
fun PrimaryActionButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    icon: ImageVector? = null,
    wrapLabel: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val disabledContainer = primaryDisabledContainerColor(tokens)
    val disabledContent = primaryDisabledContentColor(tokens)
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
            disabledContainerColor = disabledContainer,
            disabledContentColor = disabledContent,
        ),
        contentPadding = ButtonPadding,
    ) { ButtonLabel(label, icon, if (enabled) tokens.actionInk else disabledContent, wrapLabel) }
}

internal fun secondaryActionContainerColor(tokens: AgentFlowColors): Color =
    tokens.secondaryAction

@Composable
fun SecondaryActionButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    icon: ImageVector? = null,
    wrapLabel: Boolean = false,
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
            .heightIn(min = AgentFlowComponentSize.controlLg)
            .innerTopHighlight(highlightColor = tokens.hl, shape = ButtonShape),
        shape = ButtonShape,
        border = BorderStroke(AgentFlowBorder.hairline, tokens.line),
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = secondaryActionContainerColor(tokens),
            contentColor = tokens.fg,
            disabledContentColor = tokens.fg4,
        ),
        contentPadding = ButtonPadding,
    ) { ButtonLabel(label, icon, if (enabled) tokens.fg else tokens.fg4, wrapLabel) }
}

@Composable
fun DangerActionButton(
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
        label = "danger-btn-scale",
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
        border = BorderStroke(AgentFlowBorder.hairline, tokens.failed.copy(alpha = if (enabled) 0.38f else 0.18f)),
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = tokens.failed.copy(alpha = 0.14f),
            contentColor = tokens.failed,
            disabledContentColor = tokens.failed.copy(alpha = AgentFlowOpacity.MUTED),
        ),
        contentPadding = ButtonPadding,
    ) { ButtonLabel(label, icon, if (enabled) tokens.failed else tokens.failed.copy(alpha = AgentFlowOpacity.MUTED)) }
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
            border = BorderStroke(AgentFlowBorder.hairline, tokens.line),
            colors = ButtonDefaults.outlinedButtonColors(containerColor = tokens.s1, disabledContentColor = tokens.fg3),
            contentPadding = ButtonPadding,
        ) { ButtonLabel("다음 스냅샷 대기", DsIcons.Hourglass, tokens.fg3) }
    }
}

@Composable
fun RemoteAttachmentImage(
    url: String,
    contentDescription: String?,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    AsyncImage(
        model = ImageRequest.Builder(context)
            .data(url)
            .decoderFactory(SvgDecoder.Factory())
            .build(),
        contentDescription = contentDescription,
        contentScale = ContentScale.Crop,
        modifier = modifier.clip(RoundedCornerShape(AgentFlowLegacyRadius.dp10)),
    )
}
