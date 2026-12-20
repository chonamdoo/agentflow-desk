package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.res.imageResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.R
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSilhouette

private const val LOGO_TILE_SQUIRCLE_PATH =
    "M512 0C204.8 0 102.4 0 51.2 51.2 0 102.4 0 204.8 0 512s0 409.6 51.2 460.8C102.4 1024 204.8 1024 512 1024s409.6 0 460.8-51.2C1024 921.6 1024 819.2 1024 512s0-409.6-51.2-460.8C921.6 0 819.2 0 512 0Z"

private const val LOGO_A_PATH =
    "M478 190h68a44 44 0 0 1 41 28l196 520a40 40 0 0 1-37 54h-40a44 44 0 0 1-41-28L512 400 359 764a44 44 0 0 1-41 28h-40a40 40 0 0 1-37-54l196-520a44 44 0 0 1 41-28Z"

@Composable
fun BrandLogo(
    modifier: Modifier = Modifier,
    size: Dp = 28.dp,
    withTileBackground: Boolean = true,
    tint: Color? = null,
) {
    val tokens = AgentFlowTokens.colors
    if (withTileBackground && tint == null) {
        Image(painterResource(R.drawable.af_brand_mark), contentDescription = null, modifier = modifier.size(size))
        return
    }
    val markColor = tint ?: tokens.tileFg
    val tileBg = tokens.tileBg
    val opticalSmall = !withTileBackground && size <= 22.dp
    val tilePath = remember { PathParser().parsePathString(LOGO_TILE_SQUIRCLE_PATH).toPath() }
    val monogramPath = remember { PathParser().parsePathString(LOGO_A_PATH).toPath() }
    Canvas(modifier = modifier.size(size)) {
        val scale = this.size.minDimension / 1024f
        withTransform({ scale(scale, scale, pivot = Offset.Zero) }) {
            if (withTileBackground) {
                drawPath(path = tilePath, color = tileBg)
            }
            drawPath(path = monogramPath, color = markColor)
            if (opticalSmall) {
                drawPath(
                    path = monogramPath,
                    color = markColor,
                    style = Stroke(width = 36f, join = StrokeJoin.Round),
                )
                drawRoundRect(
                    color = markColor,
                    topLeft = Offset(358f, 574f),
                    size = Size(308f, 118f),
                    cornerRadius = CornerRadius(59f, 59f),
                )
            } else {
                drawRoundRect(
                    color = markColor,
                    topLeft = Offset(372f, 588f),
                    size = Size(280f, 90f),
                    cornerRadius = CornerRadius(45f, 45f),
                )
            }
        }
    }
}

private val silhouettePaths: Map<BotSilhouette, String> = mapOf(
    BotSilhouette.CIRCLE to "M50 6a44 44 0 1 1 0 88 44 44 0 0 1 0-88z",
    BotSilhouette.HEX to "M50 5l36 20.5v49L50 95 14 74.5v-49z",
    BotSilhouette.DROP to "M50 5c22 16 38 32 38 50a38 38 0 0 1-76 0C12 37 28 21 50 5z",
    BotSilhouette.TRI to "M50 7c5 0 8 2 11 7l29 50c5 9 1 18-9 20H19c-10-2-14-11-9-20l29-50c3-5 6-7 11-7z",
    BotSilhouette.CLOUD to "M31 25a21 21 0 0 1 38-6 19 19 0 0 1 19 25 20 20 0 0 1-9 36 23 23 0 0 1-33 7 22 22 0 0 1-33-14 21 21 0 0 1 4-31 20 20 0 0 1 14-17z",
    BotSilhouette.SHIELD to "M50 5l36 13v33c0 24-15 38-36 44C29 89 14 75 14 51V18z",
    BotSilhouette.EGG to "M50 5c21 0 36 24 36 48a36 36 0 0 1-72 0C14 29 29 5 50 5z",
)

private const val SMALL_MASTER_HEAD = "M50 5a43 43 0 1 1 0 86 43 43 0 0 1 0-86z"

/**
 * Bot avatar: silhouette and hue identify the bot, the eyes carry the state, the pip repeats it in colour.
 * Eyes are knocked out in [groundColor], the surface the avatar sits on.
 */
@Composable
fun BotCharacter(
    state: BotCharacterState,
    silhouette: BotSilhouette,
    hueSlot: AgentHueSlot,
    groundColor: Color,
    modifier: Modifier = Modifier,
    size: Dp = 40.dp,
    showStatusPip: Boolean = true,
    preset: Int? = null,
) {
    val tokens = AgentFlowTokens.colors
    val headColor = tokens.agentHue(hueSlot)
    val pipColor = tokens.toneColor(state.tone)
    val compact = size <= 20.dp
    val tile = preset?.takeIf { it in 0..15 }
    val profiles = if (tile != null) {
        ImageBitmap.imageResource(if (tokens.isDark) R.drawable.af_bot_profiles_dark else R.drawable.af_bot_profiles)
    } else null
    val headPath = remember(silhouette, compact) {
        PathParser().parsePathString(if (compact) SMALL_MASTER_HEAD else silhouettePaths.getValue(silhouette)).toPath()
    }

    Canvas(modifier = modifier.size(size)) {
        val u = this.size.minDimension / 100f
        withTransform({ scale(u, u, pivot = Offset.Zero) }) {
            if (tile != null && profiles != null) {
                val side = profiles.width / 4
                drawImage(
                    image = profiles,
                    srcOffset = IntOffset(tile % 4 * side, tile / 4 * side),
                    srcSize = IntSize(side, side),
                    dstSize = IntSize(100, 100),
                )
            } else {
                drawPath(headPath, color = headColor)
                fun eye(x: Float, y: Float, w: Float, h: Float, r: Float) = drawRoundRect(
                    color = groundColor,
                    topLeft = Offset(x, y),
                    size = Size(w, h),
                    cornerRadius = CornerRadius(r, r),
                )
                fun arc(sx: Float, sy: Float, c1x: Float, c1y: Float, c2x: Float, c2y: Float, ex: Float, ey: Float, w: Float) =
                    drawPath(
                        Path().apply { moveTo(sx, sy); cubicTo(c1x, c1y, c2x, c2y, ex, ey) },
                        color = groundColor,
                        style = Stroke(width = w, cap = StrokeCap.Round),
                    )
                fun ring(cx: Float, cy: Float, r: Float, w: Float) =
                    drawCircle(color = groundColor, radius = r, center = Offset(cx, cy), style = Stroke(width = w))
                if (compact) {
                    when (state) {
                        BotCharacterState.WORKING -> { eye(21f, 31f, 22f, 28f, 11f); eye(55f, 25f, 20f, 26f, 10f) }
                        BotCharacterState.NEEDS_YOU -> { eye(23f, 24f, 18f, 31f, 9f); eye(57f, 18f, 17f, 29f, 8.5f) }
                        BotCharacterState.BLOCKED -> { eye(18f, 41f, 27f, 9f, 4.5f); eye(53f, 37f, 25f, 9f, 4.5f) }
                        BotCharacterState.HUMAN_CONTROL -> eye(14f, 35f, 64f, 19f, 9.5f)
                        BotCharacterState.PAUSED -> { eye(26f, 29f, 10f, 32f, 5f); eye(58f, 29f, 10f, 32f, 5f) }
                        BotCharacterState.READY_TO_MERGE -> {
                            arc(20f, 48f, 24f, 38f, 38f, 38f, 42f, 48f, 9f)
                            arc(54f, 43f, 57.6f, 33.5f, 70.4f, 33.5f, 74f, 43f, 9f)
                        }
                        BotCharacterState.CANCELLED -> { drawCircle(groundColor, 7.5f, Offset(32f, 46f)); drawCircle(groundColor, 7f, Offset(64f, 41f)) }
                        BotCharacterState.ESTOPPED -> { ring(32f, 46f, 12.5f, 8f); ring(64f, 41f, 11.5f, 8f) }
                        BotCharacterState.IDLE -> { eye(21f, 39f, 22f, 14f, 7f); eye(55f, 34f, 20f, 13f, 6.5f) }
                    }
                } else {
                    when (state) {
                        BotCharacterState.WORKING -> { eye(30f, 34f, 17f, 21.5f, 8.5f); eye(54f, 28f, 15.5f, 19.5f, 7.75f) }
                        BotCharacterState.NEEDS_YOU -> { eye(30f, 27f, 13.5f, 24f, 6.75f); eye(55.5f, 22f, 12.5f, 22f, 6.25f) }
                        BotCharacterState.BLOCKED -> { eye(28f, 41f, 20f, 6.5f, 3.25f); eye(54f, 38f, 18f, 6.5f, 3.25f) }
                        BotCharacterState.HUMAN_CONTROL -> eye(24f, 35f, 52f, 15f, 7.5f)
                        BotCharacterState.PAUSED -> { eye(33f, 31f, 7.5f, 25f, 3.75f); eye(57f, 31f, 7.5f, 25f, 3.75f) }
                        BotCharacterState.READY_TO_MERGE -> {
                            arc(29f, 46f, 32f, 38f, 43f, 38f, 46f, 46f, 6.5f)
                            arc(54f, 41f, 56.8f, 33.5f, 67f, 33.5f, 69.6f, 41f, 6.5f)
                        }
                        BotCharacterState.CANCELLED -> { drawCircle(groundColor, 5.5f, Offset(38f, 45f)); drawCircle(groundColor, 5f, Offset(62f, 40f)) }
                        BotCharacterState.ESTOPPED -> { ring(38f, 45f, 10f, 6f); ring(62f, 40f, 9f, 6f) }
                        BotCharacterState.IDLE -> { eye(30f, 40f, 17f, 11f, 5.5f); eye(54f, 35f, 15.5f, 10f, 5f) }
                    }
                }
            }
            if (showStatusPip) {
                drawCircle(groundColor, if (compact) 23f else 20f, Offset(78f, 78f))
                drawCircle(pipColor, if (compact) 16f else 13f, Offset(78f, 78f))
            }
        }
    }
}
