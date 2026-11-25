package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState

@Composable
fun BrandLogo(
    modifier: Modifier = Modifier,
    size: Dp = 28.dp,
    withTileBackground: Boolean = true,
) {
    val ember = Color(0xFFF5A93C)
    val tileBg = Color(0xFF0B0D12)
    Canvas(modifier = modifier.size(size)) {
        val scale = this.size.minDimension / 1024f
        if (withTileBackground) {
            drawRoundRect(
                color = tileBg,
                cornerRadius = CornerRadius(220f * scale, 220f * scale),
                size = this.size,
            )
        }
        val aPath = Path().apply {
            moveTo(478f * scale, 190f * scale)
            lineTo(546f * scale, 190f * scale)
            lineTo(587f * scale, 218f * scale)
            lineTo(783f * scale, 738f * scale)
            lineTo(746f * scale, 792f * scale)
            lineTo(706f * scale, 792f * scale)
            lineTo(665f * scale, 764f * scale)
            lineTo(512f * scale, 400f * scale)
            lineTo(359f * scale, 764f * scale)
            lineTo(318f * scale, 792f * scale)
            lineTo(278f * scale, 792f * scale)
            lineTo(241f * scale, 738f * scale)
            lineTo(437f * scale, 218f * scale)
            close()
        }
        drawPath(path = aPath, color = ember)
        drawRoundRect(
            color = ember,
            topLeft = Offset(372f * scale, 588f * scale),
            size = Size(280f * scale, 90f * scale),
            cornerRadius = CornerRadius(45f * scale, 45f * scale),
        )
    }
}

@Composable
fun BotCharacter(
    state: BotCharacterState,
    hueSlot: AgentHueSlot,
    groundColor: Color,
    modifier: Modifier = Modifier,
    size: Dp = 40.dp,
    showStatusPip: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val headColor = tokens.agentHue(hueSlot)
    val pipColor = tokens.toneColor(state.tone)
    val isSmallMaster = size < 28.dp

    Canvas(modifier = modifier.size(size)) {
        val u = this.size.minDimension / 100f
        drawCircle(
            color = headColor,
            radius = 44f * u,
            center = Offset(50f * u, 50f * u),
        )

        val eyeScale = if (isSmallMaster) 1.12f else 1.0f
        fun drawEyeRect(x: Float, y: Float, w: Float, h: Float, rx: Float) {
            val scaledW = w * eyeScale
            val scaledH = h * eyeScale
            val dx = (scaledW - w) / 2f
            val dy = (scaledH - h) / 2f
            drawRoundRect(
                color = groundColor,
                topLeft = Offset((x - dx) * u, (y - dy) * u),
                size = Size(scaledW * u, scaledH * u),
                cornerRadius = CornerRadius(rx * eyeScale * u, rx * eyeScale * u),
            )
        }

        when (state) {
            BotCharacterState.WORKING -> {
                drawEyeRect(30f, 34f, 17f, 21.5f, 8.5f)
                drawEyeRect(54f, 28f, 15.5f, 19.5f, 7.75f)
            }
            BotCharacterState.NEEDS_YOU -> {
                drawEyeRect(30f, 27f, 13.5f, 24f, 6.75f)
                drawEyeRect(55.5f, 22f, 12.5f, 22f, 6.25f)
            }
            BotCharacterState.BLOCKED -> {
                drawEyeRect(28f, 41f, 20f, 6.5f, 3.25f)
                drawEyeRect(54f, 38f, 18f, 6.5f, 3.25f)
            }
            BotCharacterState.HUMAN_CONTROL -> {
                drawEyeRect(24f, 35f, 52f, 15f, 7.5f)
            }
            BotCharacterState.PAUSED -> {
                drawEyeRect(33f, 31f, 7.5f, 25f, 3.75f)
                drawEyeRect(57f, 31f, 7.5f, 25f, 3.75f)
            }
            BotCharacterState.DONE -> {
                val stroke = Stroke(width = 6.5f * eyeScale * u, cap = StrokeCap.Round)
                val leftArc = Path().apply {
                    moveTo(29f * u, 46f * u)
                    cubicTo(32f * u, 38f * u, 43f * u, 38f * u, 46f * u, 46f * u)
                }
                val rightArc = Path().apply {
                    moveTo(54f * u, 41f * u)
                    cubicTo(56.8f * u, 33.5f * u, 67f * u, 33.5f * u, 69.6f * u, 41f * u)
                }
                drawPath(leftArc, color = groundColor, style = stroke)
                drawPath(rightArc, color = groundColor, style = stroke)
            }
            BotCharacterState.QUEUED -> {
                drawCircle(color = groundColor, radius = 5.5f * eyeScale * u, center = Offset(38f * u, 45f * u))
                drawCircle(color = groundColor, radius = 5f * eyeScale * u, center = Offset(62f * u, 40f * u))
            }
            BotCharacterState.ERROR -> {
                val stroke = Stroke(width = 6f * eyeScale * u)
                drawCircle(color = groundColor, radius = 10f * u, center = Offset(38f * u, 45f * u), style = stroke)
                drawCircle(color = groundColor, radius = 9f * u, center = Offset(62f * u, 40f * u), style = stroke)
            }
            BotCharacterState.IDLE -> {
                drawEyeRect(30f, 40f, 17f, 11f, 5.5f)
                drawEyeRect(54f, 35f, 15.5f, 10f, 5f)
            }
        }

        if (showStatusPip && !isSmallMaster) {
            drawCircle(
                color = groundColor,
                radius = 20f * u,
                center = Offset(78f * u, 78f * u),
            )
            drawCircle(
                color = pipColor,
                radius = 13f * u,
                center = Offset(78f * u, 78f * u),
            )
        }
    }
}
