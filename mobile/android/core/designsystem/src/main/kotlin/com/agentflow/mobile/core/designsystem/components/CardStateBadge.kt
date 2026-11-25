package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.CardGlyph
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.StatusTone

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
            .padding(start = 7.dp, end = 9.dp, top = 3.dp, bottom = 3.dp),
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StatusGlyphIcon(glyph = state.glyph, color = toneColor)
        Text(
            text = state.labelKo,
            style = MaterialTheme.typography.labelMedium,
            color = textColor,
            maxLines = 1,
        )
    }
}

@Composable
fun StatusGlyphIcon(
    glyph: CardGlyph,
    color: Color,
    modifier: Modifier = Modifier,
) {
    Canvas(modifier = modifier.size(13.dp)) {
        val u = size.minDimension / 16f
        val stroke = Stroke(width = 1.6f * u, cap = StrokeCap.Round)
        when (glyph) {
            CardGlyph.DOUBLE_SQUARE -> {
                drawRoundRect(
                    color = color,
                    topLeft = Offset(2f * u, 4f * u),
                    size = Size(8.5f * u, 8.5f * u),
                    cornerRadius = CornerRadius(1.5f * u),
                    style = stroke,
                )
                drawRoundRect(
                    color = color,
                    topLeft = Offset(5.5f * u, 2f * u),
                    size = Size(8.5f * u, 8.5f * u),
                    cornerRadius = CornerRadius(1.5f * u),
                    style = stroke,
                )
            }
            CardGlyph.OPEN_ARC -> {
                drawArc(
                    color = color,
                    startAngle = -55f,
                    sweepAngle = 260f,
                    useCenter = false,
                    topLeft = Offset(2f * u, 2f * u),
                    size = Size(12f * u, 12f * u),
                    style = stroke,
                )
            }
            CardGlyph.EXCLAMATION_CIRCLE -> {
                drawCircle(color = color, radius = 6f * u, center = Offset(8f * u, 8f * u), style = stroke)
                drawLine(color = color, start = Offset(8f * u, 4.6f * u), end = Offset(8f * u, 8.8f * u), strokeWidth = 1.7f * u, cap = StrokeCap.Round)
                drawCircle(color = color, radius = 1f * u, center = Offset(8f * u, 11.2f * u))
            }
            CardGlyph.HORIZONTAL_BAR_CIRCLE -> {
                drawCircle(color = color, radius = 6f * u, center = Offset(8f * u, 8f * u), style = stroke)
                drawLine(color = color, start = Offset(4.8f * u, 8f * u), end = Offset(11.2f * u, 8f * u), strokeWidth = 1.8f * u, cap = StrokeCap.Round)
            }
            CardGlyph.DOUBLE_VERTICAL_BAR -> {
                drawLine(color = color, start = Offset(5.6f * u, 3.5f * u), end = Offset(5.6f * u, 12.5f * u), strokeWidth = 2f * u, cap = StrokeCap.Round)
                drawLine(color = color, start = Offset(10.4f * u, 3.5f * u), end = Offset(10.4f * u, 12.5f * u), strokeWidth = 2f * u, cap = StrokeCap.Round)
            }
            CardGlyph.CHECK_CIRCLE -> {
                drawCircle(color = color, radius = 6f * u, center = Offset(8f * u, 8f * u), style = stroke)
                val check = Path().apply {
                    moveTo(5.2f * u, 8.2f * u)
                    lineTo(7.3f * u, 10.3f * u)
                    lineTo(11f * u, 5.8f * u)
                }
                drawPath(check, color = color, style = stroke)
            }
            CardGlyph.BRANCH_LINE -> {
                drawCircle(color = color, radius = 1.6f * u, center = Offset(5f * u, 4f * u), style = stroke)
                drawCircle(color = color, radius = 1.6f * u, center = Offset(5f * u, 12f * u), style = stroke)
                drawCircle(color = color, radius = 1.6f * u, center = Offset(11.5f * u, 6.5f * u), style = stroke)
                drawLine(color = color, start = Offset(5f * u, 5.8f * u), end = Offset(5f * u, 10.2f * u), strokeWidth = 1.5f * u)
                drawLine(color = color, start = Offset(6.5f * u, 11f * u), end = Offset(10.2f * u, 7.5f * u), strokeWidth = 1.5f * u)
            }
            CardGlyph.MERGE_ARROW -> {
                drawLine(color = color, start = Offset(4f * u, 4f * u), end = Offset(8f * u, 8.5f * u), strokeWidth = 1.6f * u, cap = StrokeCap.Round)
                drawLine(color = color, start = Offset(12f * u, 4f * u), end = Offset(8f * u, 8.5f * u), strokeWidth = 1.6f * u, cap = StrokeCap.Round)
                drawLine(color = color, start = Offset(8f * u, 8.5f * u), end = Offset(8f * u, 13f * u), strokeWidth = 1.6f * u, cap = StrokeCap.Round)
            }
            CardGlyph.DASHED_CIRCLE -> {
                drawCircle(
                    color = color,
                    radius = 6f * u,
                    center = Offset(8f * u, 8f * u),
                    style = Stroke(
                        width = 1.6f * u,
                        pathEffect = PathEffect.dashPathEffect(floatArrayOf(3f * u, 2.5f * u), 0f),
                    ),
                )
            }
            CardGlyph.CROSS_CIRCLE -> {
                drawCircle(color = color, radius = 6f * u, center = Offset(8f * u, 8f * u), style = stroke)
                drawLine(color = color, start = Offset(5.5f * u, 5.5f * u), end = Offset(10.5f * u, 10.5f * u), strokeWidth = 1.5f * u, cap = StrokeCap.Round)
                drawLine(color = color, start = Offset(10.5f * u, 5.5f * u), end = Offset(5.5f * u, 10.5f * u), strokeWidth = 1.5f * u, cap = StrokeCap.Round)
            }
            CardGlyph.SOLID_DOT -> {
                drawCircle(color = color, radius = 3.5f * u, center = Offset(8f * u, 8f * u))
            }
        }
    }
}
