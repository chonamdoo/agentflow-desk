package com.agentflow.mobile.core.designsystem.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowOpacity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.CardGlyph
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.WaitingKind

/** card_state badge: the glyph carries the state without colour. */
@Composable
fun CardStateBadge(
    state: CardState,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val toneColor = tokens.toneColor(state.tone)
    val textColor = tokens.accessibleToneTextColor(state.tone)
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    Row(
        modifier = modifier
            .background(toneColor.copy(alpha = AgentFlowOpacity.TINT_BG), pillShape)
            .border(AgentFlowBorder.hairline, toneColor.copy(alpha = AgentFlowOpacity.TINT_BORDER), pillShape)
            .padding(start = AgentFlowLegacySpacing.dp7, end = AgentFlowLegacySpacing.dp9, top = AgentFlowLegacySpacing.dp3, bottom = AgentFlowLegacySpacing.dp3),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp5),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StatusGlyphIcon(glyph = state.glyph, color = toneColor, size = AgentFlowComponentSize.iconSm)
        Text(
            text = state.labelKo,
            style = MaterialTheme.typography.labelMedium,
            color = textColor,
            maxLines = 1,
        )
    }
}

internal fun glyphVector(glyph: CardGlyph): ImageVector? = when (glyph) {
    CardGlyph.DOUBLE_SQUARE -> DsIcons.GlyphQueued
    CardGlyph.OPEN_ARC -> DsIcons.Spinner
    CardGlyph.EXCLAMATION_CIRCLE -> DsIcons.GlyphNeeds
    CardGlyph.HORIZONTAL_BAR_CIRCLE -> DsIcons.GlyphBlocked
    CardGlyph.DOUBLE_VERTICAL_BAR -> DsIcons.GlyphPaused
    CardGlyph.CHECK_CIRCLE -> DsIcons.CheckCircle
    CardGlyph.BRANCH_LINE -> DsIcons.GlyphPrOpen
    CardGlyph.MERGE_ARROW -> DsIcons.GlyphMerged
    CardGlyph.DASHED_CIRCLE -> null
    CardGlyph.CROSS_CIRCLE -> DsIcons.GlyphCancelled
    CardGlyph.SOLID_DOT -> DsIcons.GlyphIdle
}

@Composable
fun StatusGlyphIcon(
    glyph: CardGlyph,
    color: Color,
    modifier: Modifier = Modifier,
    size: Dp = 14.dp,
) {
    val vector = glyphVector(glyph)
    if (vector != null) {
        Icon(imageVector = vector, contentDescription = null, tint = color, modifier = modifier.size(size))
    } else {
        Canvas(modifier = modifier.size(size)) {
            val u = this.size.minDimension / 24f
            drawCircle(
                color = color,
                radius = 9.2f * u,
                center = Offset(12f * u, 12f * u),
                style = Stroke(
                    width = 2.4f * u,
                    cap = StrokeCap.Round,
                    pathEffect = PathEffect.dashPathEffect(floatArrayOf(3.2f * u, 3.6f * u), 0f),
                ),
            )
        }
    }
}

fun waitingKindIcon(kind: WaitingKind): ImageVector? = when (kind) {
    WaitingKind.HUMAN -> DsIcons.Person
    WaitingKind.PROVIDER_BACKOFF -> DsIcons.Gauge
    WaitingKind.CI -> DsIcons.Hourglass
    WaitingKind.CONTROLLER -> DsIcons.Controller
    WaitingKind.NONE -> DsIcons.GlyphIdle
}

/** waiting.kind chip. [trailing] carries the resume clock for provider_backoff. */
@Composable
fun WaitingKindChip(
    kind: WaitingKind,
    modifier: Modifier = Modifier,
    trailing: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    val tone = tokens.toneColor(kind.tone)
    val textColor = tokens.accessibleToneTextColor(kind.tone)
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    Row(
        modifier = modifier
            .background(tone.copy(alpha = 0.13f), pillShape)
            .border(AgentFlowBorder.hairline, tone.copy(alpha = 0.26f), pillShape)
            .padding(start = AgentFlowLegacySpacing.dp7, end = AgentFlowLegacySpacing.dp9, top = AgentFlowLegacySpacing.dp3, bottom = AgentFlowLegacySpacing.dp3),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp5),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        waitingKindIcon(kind)?.let { Icon(it, contentDescription = null, tint = tone, modifier = Modifier.size(13.dp)) }
        Text(kind.labelKo, style = MaterialTheme.typography.labelMedium, color = textColor, maxLines = 1)
        if (trailing != null) {
            Text(
                trailing,
                style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                color = textColor,
            )
        }
    }
}

@Composable
fun MonoTag(text: String, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
        color = tokens.fg2,
        modifier = modifier
            .background(tokens.s2, pillShape)
            .innerTopHighlight(highlightColor = tokens.hl, shape = pillShape, borderColor = tokens.line)
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowLegacySpacing.dp3),
        maxLines = 1,
    )
}

@Composable
fun FilterPill(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    enabled: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scaleState = animateFloatAsState(
        targetValue = if (pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "filter-pill-scale",
    )
    val backgroundColorState = animateColorAsState(
        targetValue = if (selected && enabled) tokens.action else tokens.s2,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "filter-pill-bg",
    )
    val contentColor = when {
        !enabled -> tokens.fg4
        selected -> tokens.actionInk
        else -> tokens.fg2
    }
    Box(
        modifier = modifier
            .graphicsLayer {
                val scale = scaleState.value
                scaleX = scale
                scaleY = scale
            }
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .semantics(mergeDescendants = true) { contentDescription = label }
            .clickable(
                enabled = enabled,
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            modifier = Modifier
                .heightIn(min = 32.dp)
                .drawBehind {
                    val r = size.height / 2f
                    drawRoundRect(
                        color = backgroundColorState.value,
                        cornerRadius = CornerRadius(r, r),
                    )
                }
                .let { base ->
                    if (selected) base else base.innerTopHighlight(tokens.hl, pillShape, tokens.line)
                }
                .padding(horizontal = AgentFlowSpacing.s2_5u),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp5),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icon != null) {
                Icon(icon, null, tint = contentColor, modifier = Modifier.size(13.dp))
            }
            Text(
                label,
                style = MaterialTheme.typography.labelMedium,
                color = contentColor,
                maxLines = 1,
            )
        }
    }
}
