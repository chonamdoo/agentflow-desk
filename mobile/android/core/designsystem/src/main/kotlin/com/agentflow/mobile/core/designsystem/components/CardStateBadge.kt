package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.CardGlyph
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.WaitingKind

/** card_state badge: the glyph carries the state without colour. */
@Composable
fun CardStateBadge(
    state: CardState,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val toneColor = tokens.toneColor(state.tone)
    val textColor = if (state.tone == StatusTone.IDLE || (!tokens.isDark && state.tone == StatusTone.NEEDS)) {
        tokens.fg2
    } else {
        toneColor
    }
    Row(
        modifier = modifier
            .background(toneColor.copy(alpha = 0.15f), RoundedCornerShape(999.dp))
            .border(1.dp, toneColor.copy(alpha = 0.30f), RoundedCornerShape(999.dp))
            .padding(start = 8.dp, end = 10.dp, top = 4.dp, bottom = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StatusGlyphIcon(glyph = state.glyph, color = toneColor, size = 14.dp)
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
    WaitingKind.NONE -> null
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
    val textColor = if (kind.tone == StatusTone.IDLE || (!tokens.isDark && kind.tone == StatusTone.NEEDS)) tokens.fg2 else tone
    Row(
        modifier = modifier
            .background(tone.copy(alpha = 0.12f), RoundedCornerShape(999.dp))
            .border(1.dp, tone.copy(alpha = 0.32f), RoundedCornerShape(999.dp))
            .padding(start = 8.dp, end = 10.dp, top = 4.dp, bottom = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        waitingKindIcon(kind)?.let { Icon(it, contentDescription = null, tint = tone, modifier = Modifier.size(14.dp)) }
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
    Text(
        text = text,
        style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
        color = tokens.fg2,
        modifier = modifier
            .background(tokens.s3, RoundedCornerShape(6.dp))
            .border(1.dp, tokens.line, RoundedCornerShape(6.dp))
            .padding(horizontal = 7.dp, vertical = 3.dp),
        maxLines = 1,
    )
}

/** Filter chip: selected = filled with the action colour. Hit area is 48dp tall; the visible pill is 36dp. */
@Composable
fun FilterPill(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
) {
    val tokens = AgentFlowTokens.colors
    Box(
        modifier = modifier
            .heightIn(min = 48.dp)
            .semantics(mergeDescendants = true) { contentDescription = label }
            .clickable(role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            modifier = Modifier
                .heightIn(min = 32.dp)
                .background(if (selected) tokens.action else tokens.s1, RoundedCornerShape(999.dp))
                .border(1.5.dp, if (selected) tokens.action else tokens.line2, RoundedCornerShape(999.dp))
                .padding(horizontal = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icon != null) {
                Icon(icon, null, tint = if (selected) tokens.actionInk else tokens.fg2, modifier = Modifier.size(14.dp))
            }
            Text(
                label,
                style = MaterialTheme.typography.labelMedium,
                color = if (selected) tokens.actionInk else tokens.fg,
                maxLines = 1,
            )
        }
    }
}
