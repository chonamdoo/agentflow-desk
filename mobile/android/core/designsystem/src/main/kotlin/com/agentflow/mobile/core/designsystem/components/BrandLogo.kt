package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.Matrix
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.res.imageResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.R
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.BotSilhouette

private const val LOGO_TILE_SQUIRCLE_PATH =
    "M512 0C204.8 0 102.4 0 51.2 51.2 0 102.4 0 204.8 0 512s0 409.6 51.2 460.8C102.4 1024 204.8 1024 512 1024s409.6 0 460.8-51.2C1024 921.6 1024 819.2 1024 512s0-409.6-51.2-460.8C921.6 0 819.2 0 512 0Z"

private const val LOGO_MARK_PATH =
    "M3.0 6.5 C2.7 4.7 2.9 2.7 3.7 2.4 C4.5 2.0 5.9 3.3 6.7 4.1 C7.5 3.9 8.5 3.9 9.3 4.1 C10.1 3.3 11.5 2.0 12.3 2.4 C13.1 2.7 13.3 4.7 13.0 6.5 C14.3 7.9 14.8 9.6 14.2 11.3 C13.4 13.5 11.0 14.5 8.0 14.5 C5.0 14.5 2.6 13.5 1.8 11.3 C1.2 9.6 1.7 7.9 3.0 6.5 Z M4.7 7.6 A0.9 0.9 0 0 1 6.5 7.6 L6.5 9.4 A0.9 0.9 0 0 1 4.7 9.4 Z M9.5 7.6 A0.9 0.9 0 0 1 11.3 7.6 L11.3 9.4 A0.9 0.9 0 0 1 9.5 9.4 Z M6.6 10.6 C7.1 11.3 7.6 11.3 8.0 10.8 C8.4 11.3 8.9 11.3 9.4 10.6 L9.9 11.0 C9.2 12.0 8.5 12.0 8.0 11.5 C7.5 12.0 6.8 12.0 6.1 11.0 Z"

private const val LOGO_MARK_VIEWBOX = 16f
private const val LOGO_TILE_INSET_RATIO = 0.12f
private const val NARA_SQUIRCLE_VIEWBOX = 128f
private const val NARA_SQUIRCLE_RING_PATH =
    "M64 2 C92 2 104 2 114 9 C125 17 126 29 126 64 C126 99 125 111 114 119 C104 126 92 126 64 126 C36 126 24 126 14 119 C3 111 2 99 2 64 C2 29 3 17 14 9 C24 2 36 2 64 2 Z"

@Composable
fun BrandLogo(
    modifier: Modifier = Modifier,
    size: Dp = 28.dp,
    withTileBackground: Boolean = true,
    tint: Color? = null,
) {
    val tokens = AgentFlowTokens.colors
    if (tint == null) {
        val squirclePath = remember { PathParser().parsePathString(NARA_SQUIRCLE_RING_PATH).toPath() }
        val ringColor = tokens.mkl
        Box(modifier = modifier.size(size)) {
            Image(
                painter = painterResource(R.drawable.af_brand_mark),
                contentDescription = null,
                modifier = Modifier.matchParentSize(),
            )
            if (ringColor.alpha > 0f) {
                Canvas(modifier = Modifier.matchParentSize()) {
                    val side = this.size.minDimension
                    val scale = side / NARA_SQUIRCLE_VIEWBOX
                    val scaledPath = Path().apply {
                        addPath(squirclePath)
                        transform(Matrix().apply { scale(scale, scale) })
                    }
                    val strokeWidthPx = 1.dp.toPx() * 2f
                    clipPath(scaledPath) {
                        drawPath(
                            path = scaledPath,
                            color = ringColor,
                            style = Stroke(width = strokeWidthPx),
                        )
                    }
                }
            }
        }
        return
    }
    val markColor = tint
    val tileBg = tokens.tileBg
    val tilePath = remember { PathParser().parsePathString(LOGO_TILE_SQUIRCLE_PATH).toPath() }
    val markPath = remember {
        PathParser().parsePathString(LOGO_MARK_PATH).toPath().apply { fillType = PathFillType.EvenOdd }
    }
    Canvas(modifier = modifier.size(size)) {
        val side = this.size.minDimension
        if (withTileBackground) {
            withTransform({ scale(side / 1024f, side / 1024f, pivot = Offset.Zero) }) {
                drawPath(path = tilePath, color = tileBg)
            }
        }
        val inset = if (withTileBackground) side * LOGO_TILE_INSET_RATIO else 0f
        val markScale = (side - inset * 2f) / LOGO_MARK_VIEWBOX
        withTransform({
            translate(inset, inset)
            scale(markScale, markScale, pivot = Offset.Zero)
        }) {
            drawPath(path = markPath, color = markColor)
        }
    }
}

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
    val pipColor = tokens.toneColor(state.tone)
    val compact = size <= 20.dp
    val tile = (preset ?: BotIdentity.resolvePreset(null, "")).coerceIn(0, BotIdentity.PRESET_COUNT - 1)
    val profiles = ImageBitmap.imageResource(if (tokens.isDark) R.drawable.af_bot_profiles_dark else R.drawable.af_bot_profiles)

    val face = modifier.size(size)
    Canvas(modifier = if (showStatusPip) face.semantics { stateDescription = state.labelKo } else face) {
        val u = this.size.minDimension / 100f
        withTransform({ scale(u, u, pivot = Offset.Zero) }) {
            val side = profiles.width / 4
            drawImage(
                image = profiles,
                srcOffset = IntOffset(tile % 4 * side, tile / 4 * side),
                srcSize = IntSize(side, side),
                dstSize = IntSize(100, 100),
            )
            if (showStatusPip) {
                drawCircle(groundColor, if (compact) 23f else 20f, Offset(78f, 78f))
                drawCircle(pipColor, if (compact) 16f else 13f, Offset(78f, 78f))
            }
        }
    }
}

@Composable
fun ProviderBrandBadge(
    providerId: String,
    displayName: String,
    modifier: Modifier = Modifier,
    size: Dp = 20.dp,
    showTile: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val context = LocalContext.current
    val slugCandidates = remember(providerId, displayName) {
        buildList {
            fun addSlug(raw: String) {
                val cleaned = raw.trim().lowercase().replace(Regex("[^a-z0-9]+"), "_").trim('_')
                if (cleaned.isNotEmpty() && cleaned !in this) add(cleaned)
                val first = cleaned.substringBefore('_')
                if (first.isNotEmpty() && first !in this) add(first)
            }
            addSlug(providerId)
            addSlug(displayName)
        }
    }
    val resolved = remember(context, slugCandidates) {
        var found: Pair<Int, Boolean>? = null
        for (slug in slugCandidates) {
            val colorId = context.resources.getIdentifier("af_provider_color_$slug", "drawable", context.packageName)
            if (colorId != 0) {
                found = colorId to false
                break
            }
            val monoId = context.resources.getIdentifier("af_provider_mono_$slug", "drawable", context.packageName)
            if (monoId != 0) {
                found = monoId to true
                break
            }
        }
        found
    }
    val shape = RoundedCornerShape(AgentFlowRadius.sm)
    val tileModifier = if (showTile) {
        modifier
            .size(size)
            .clip(shape)
            .background(if (tokens.isDark) tokens.s3 else tokens.bg, shape)
            .then(
                if (tokens.mkl.alpha > 0f) {
                    Modifier.border(AgentFlowBorder.hairline, tokens.mkl, shape)
                } else {
                    Modifier
                },
            )
    } else {
        modifier.size(size)
    }
    Box(modifier = tileModifier, contentAlignment = Alignment.Center) {
        if (resolved != null) {
            val (resId, monochrome) = resolved
            val iconModifier = if (showTile) Modifier.size(size * 0.72f) else Modifier.size(size)
            Image(
                painter = painterResource(resId),
                contentDescription = null,
                modifier = iconModifier,
                colorFilter = if (monochrome) ColorFilter.tint(tokens.fg) else null,
            )
        } else {
            val initial = displayName.trim().firstOrNull()?.uppercaseChar()?.toString()
                ?: providerId.trim().firstOrNull()?.uppercaseChar()?.toString()
                ?: "?"
            Text(
                text = initial,
                style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.fg,
                maxLines = 1,
            )
        }
    }
}

@Composable
fun ProviderAccountBadge(
    providerId: String,
    displayName: String,
    accountBadge: String? = null,
    isUnknownAccount: Boolean = false,
    modifier: Modifier = Modifier,
    size: Dp = 20.dp,
    showTile: Boolean = false,
    ringColor: Color = AgentFlowTokens.colors.s1,
    badgeTestTag: String? = null,
) {
    val badgeText = if (isUnknownAccount) "?" else accountBadge?.trim().orEmpty()
    if (badgeText.isEmpty()) {
        ProviderBrandBadge(
            providerId = providerId,
            displayName = displayName,
            modifier = modifier,
            size = size,
            showTile = showTile,
        )
        return
    }
    val tokens = AgentFlowTokens.colors
    val badgeShape = RoundedCornerShape(AgentFlowRadius.sm)
    val badgeBg = if (isUnknownAccount) tokens.ambs else tokens.s3
    val badgeFg = if (isUnknownAccount) tokens.amb else tokens.fg
    Box(
        modifier = modifier
            .padding(end = AgentFlowSpacing.s1_5u, bottom = AgentFlowSpacing.s0_5u),
        contentAlignment = Alignment.Center,
    ) {
        ProviderBrandBadge(
            providerId = providerId,
            displayName = displayName,
            size = size,
            showTile = showTile,
            modifier = Modifier.clearAndSetSemantics {},
        )
        Box(
            modifier = Modifier
                .align(Alignment.BottomEnd)
                .offset(x = AgentFlowSpacing.s1_5u, y = AgentFlowSpacing.s0_5u)
                .widthIn(min = 15.dp)
                .clip(badgeShape)
                .background(badgeBg, badgeShape)
                .border(AgentFlowBorder.focus, ringColor, badgeShape)
                .padding(horizontal = AgentFlowSpacing.s1u)
                .then(if (badgeTestTag != null) Modifier.testTag(badgeTestTag) else Modifier),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = badgeText,
                style = MaterialTheme.typography.labelSmall.copy(
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = 0.sp,
                ),
                color = badgeFg,
                textAlign = TextAlign.Center,
                maxLines = 1,
                softWrap = false,
                modifier = Modifier.clearAndSetSemantics {},
            )
        }
    }
}
