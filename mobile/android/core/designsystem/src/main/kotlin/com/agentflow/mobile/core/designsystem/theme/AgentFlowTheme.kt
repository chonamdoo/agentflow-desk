package com.agentflow.mobile.core.designsystem.theme

import androidx.compose.animation.core.SpringSpec
import androidx.compose.animation.core.spring
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.StatusTone

object AgentFlowSpacing {
    val s0_5u = GeneratedAgentFlowSpacing.s0_5u
    val s1u = GeneratedAgentFlowSpacing.s1u
    val s1_5u = GeneratedAgentFlowSpacing.s1_5u
    val s2u = GeneratedAgentFlowSpacing.s2u
    val s2_5u = GeneratedAgentFlowSpacing.s2_5u
    val s3u = GeneratedAgentFlowSpacing.s3u
    val s3_5u = GeneratedAgentFlowSpacing.s3_5u
    val s4u = GeneratedAgentFlowSpacing.s4u
    val s5u = GeneratedAgentFlowSpacing.s5u
    val s6u = GeneratedAgentFlowSpacing.s6u
    val s7u = GeneratedAgentFlowSpacing.s7u
    val s8u = GeneratedAgentFlowSpacing.s8u
    val s9u = GeneratedAgentFlowSpacing.s9u
}

object AgentFlowRadius {
    val xs = GeneratedAgentFlowRadius.xs
    val sm = GeneratedAgentFlowRadius.sm
    val md = GeneratedAgentFlowRadius.md
    val lg = GeneratedAgentFlowRadius.lg
    val xl = GeneratedAgentFlowRadius.xl
    val xxl = GeneratedAgentFlowRadius.xxl
    val sheetTop = 28.dp
    val dock = 35.dp
    val dockTab = 29.dp
    val pill = GeneratedAgentFlowRadius.pill
}

object AgentFlowBorder {
    val hairline = GeneratedAgentFlowBorder.hairline
    val focus = 1.5.dp
    val thick = GeneratedAgentFlowBorder.thick
}

object AgentFlowOpacity {
    const val TINT_BG = GeneratedAgentFlowOpacity.TINT_BG
    const val TINT_BORDER = GeneratedAgentFlowOpacity.TINT_BORDER
    const val DISABLED = GeneratedAgentFlowOpacity.DISABLED
    const val MUTED = GeneratedAgentFlowOpacity.MUTED
    const val SCRIM = GeneratedAgentFlowOpacity.SCRIM
}

object AgentFlowComponentSize {
    val iconSm = GeneratedAgentFlowComponentSize.iconSm
    val iconMd = GeneratedAgentFlowComponentSize.iconMd
    val iconLg = GeneratedAgentFlowComponentSize.iconLg
    val controlSm = GeneratedAgentFlowComponentSize.controlSm
    val controlMd = GeneratedAgentFlowComponentSize.controlMd
    val controlLg = GeneratedAgentFlowComponentSize.controlLg
    val avatarSm = GeneratedAgentFlowComponentSize.avatarSm
    val avatarMd = GeneratedAgentFlowComponentSize.avatarMd
}

object AgentFlowDockMetrics {
    val horizontalInset = 14.dp
    val bottomInsetMin = 14.dp
    val capsulePadding = 6.dp
}

object AgentFlowWorkingCardMetrics {
    val horizontalInset = 15.dp
    val compactVerticalInset = 11.dp
    val detailVerticalInset = 13.dp
    val headerGap = 11.dp
}

object AgentFlowDuration {
    const val dur1Ms = GeneratedAgentFlowDuration.dur1Ms
    const val dur2Ms = GeneratedAgentFlowDuration.dur2Ms
    const val dur3Ms = GeneratedAgentFlowDuration.dur3Ms
    const val dur4Ms = GeneratedAgentFlowDuration.dur4Ms
}

object AgentFlowMotion {
    const val SPRING_DAMPING_RATIO = 0.75f
    const val SPRING_STIFFNESS = 420f
    const val PRESS_SCALE = GeneratedAgentFlowMotion.PRESS_SCALE
    const val CHIP_PRESS_SCALE = 0.96f

    fun <T> springSpec(): SpringSpec<T> = spring(
        dampingRatio = SPRING_DAMPING_RATIO,
        stiffness = SPRING_STIFFNESS,
    )
}

@Immutable
data class AgentFlowColors(
    val isDark: Boolean,
    val bg: Color,
    val sunk: Color,
    val s1: Color,
    val s2: Color,
    val s3: Color,
    val fg: Color,
    val fg2: Color,
    val fg3: Color,
    val fg4: Color,
    val hl: Color,
    val hl2: Color,
    val line: Color,
    val line2: Color,
    val ember: Color,
    val emberInk: Color,
    val running: Color,
    val needs: Color,
    val done: Color,
    val failed: Color,
    val idle: Color,
    val refusal: Color,
    val sealed: Color,
    val human: Color,
    val merged: Color,
    val taint: Color,
    val diffAdd: Color,
    val diffDel: Color,
    val ring: Color,
    val agent1: Color,
    val agent2: Color,
    val agent3: Color,
    val agent4: Color,
    val agent5: Color,
    val agent6: Color,
    val agent7: Color,
    val tileBg: Color = Color(0xFF27262F),
    val tileFg: Color = Color(0xFFC9AFFF),
    val action: Color = fg,
    val actionInk: Color = bg,
    val secondaryAction: Color = s2,
    val accent: Color = Color(0xFFC9AFFF),
    val accentTint: Color = Color(0xFF403359),
    val accentTintInk: Color = Color(0xFFC9AFFF),
    val sheetBg: Color = s3,
    val userBubble: Color = Color(0xFF483665),
    val userBubbleInk: Color = Color(0xFFF9F5FF),
) {
    fun accessibleToneTextColor(tone: StatusTone): Color = when {
        tone == StatusTone.IDLE -> fg2
        !isDark && tone in setOf(
            StatusTone.RUNNING,
            StatusTone.NEEDS,
            StatusTone.DONE,
            StatusTone.FAILED,
            StatusTone.HUMAN,
        ) -> fg2
        else -> toneColor(tone)
    }

    fun toneColor(tone: StatusTone): Color = when (tone) {
        StatusTone.IDLE -> idle
        StatusTone.RUNNING -> running
        StatusTone.NEEDS -> needs
        StatusTone.FAILED -> failed
        StatusTone.DONE -> done
        StatusTone.HUMAN -> human
        StatusTone.MERGED -> merged
        StatusTone.REFUSAL -> refusal
        StatusTone.SEALED -> sealed
        StatusTone.TAINT -> taint
    }

    fun agentHue(slot: AgentHueSlot): Color = when (slot) {
        AgentHueSlot.SLOT_1 -> agent1
        AgentHueSlot.SLOT_2 -> agent2
        AgentHueSlot.SLOT_3 -> agent3
        AgentHueSlot.SLOT_4 -> agent4
        AgentHueSlot.SLOT_5 -> agent5
        AgentHueSlot.SLOT_6 -> agent6
        AgentHueSlot.SLOT_7 -> agent7
    }
}

val AgentFlowDarkColors = AgentFlowColors(
    isDark = true,
    bg = GeneratedAgentFlowDarkColors.bg,
    sunk = GeneratedAgentFlowDarkColors.sunk,
    s1 = GeneratedAgentFlowDarkColors.s1,
    s2 = GeneratedAgentFlowDarkColors.s2,
    s3 = GeneratedAgentFlowDarkColors.s3,
    fg = GeneratedAgentFlowDarkColors.fg,
    fg2 = GeneratedAgentFlowDarkColors.fg2,
    fg3 = GeneratedAgentFlowDarkColors.fg3,
    fg4 = GeneratedAgentFlowDarkColors.fg4,
    hl = GeneratedAgentFlowDarkColors.hl,
    hl2 = GeneratedAgentFlowDarkColors.hl2,
    line = GeneratedAgentFlowDarkColors.line,
    line2 = GeneratedAgentFlowDarkColors.line2,
    ember = GeneratedAgentFlowDarkColors.ember,
    emberInk = GeneratedAgentFlowDarkColors.emberInk,
    running = GeneratedAgentFlowDarkColors.running,
    needs = GeneratedAgentFlowDarkColors.needs,
    done = GeneratedAgentFlowDarkColors.done,
    failed = GeneratedAgentFlowDarkColors.failed,
    idle = GeneratedAgentFlowDarkColors.idle,
    refusal = GeneratedAgentFlowDarkColors.refusal,
    sealed = GeneratedAgentFlowDarkColors.sealed,
    human = GeneratedAgentFlowDarkColors.human,
    merged = GeneratedAgentFlowDarkColors.merged,
    taint = GeneratedAgentFlowDarkColors.taint,
    diffAdd = GeneratedAgentFlowDarkColors.diffAdd,
    diffDel = GeneratedAgentFlowDarkColors.diffDel,
    ring = GeneratedAgentFlowDarkColors.ring,
    agent1 = GeneratedAgentFlowDarkColors.agent1,
    agent2 = GeneratedAgentFlowDarkColors.agent2,
    agent3 = GeneratedAgentFlowDarkColors.agent3,
    agent4 = GeneratedAgentFlowDarkColors.agent4,
    agent5 = GeneratedAgentFlowDarkColors.agent5,
    agent6 = GeneratedAgentFlowDarkColors.agent6,
    agent7 = GeneratedAgentFlowDarkColors.agent7,
    tileBg = GeneratedAgentFlowDarkColors.tileBg,
    tileFg = GeneratedAgentFlowDarkColors.tileFg,
    action = GeneratedAgentFlowDarkColors.action,
    actionInk = GeneratedAgentFlowDarkColors.actionInk,
    secondaryAction = Color(0xFF34323F),
    accent = Color(0xFFC9AFFF),
    accentTint = Color(0xFF403359),
    accentTintInk = Color(0xFFC9AFFF),
    sheetBg = Color(0xFF25242D),
    userBubble = Color(0xFF483665),
    userBubbleInk = Color(0xFFF9F5FF),
)

val AgentFlowLightColors = AgentFlowColors(
    isDark = false,
    bg = GeneratedAgentFlowLightColors.bg,
    sunk = GeneratedAgentFlowLightColors.sunk,
    s1 = GeneratedAgentFlowLightColors.s1,
    s2 = GeneratedAgentFlowLightColors.s2,
    s3 = GeneratedAgentFlowLightColors.s3,
    fg = GeneratedAgentFlowLightColors.fg,
    fg2 = GeneratedAgentFlowLightColors.fg2,
    fg3 = GeneratedAgentFlowLightColors.fg3,
    fg4 = GeneratedAgentFlowLightColors.fg4,
    hl = GeneratedAgentFlowLightColors.hl,
    hl2 = GeneratedAgentFlowLightColors.hl2,
    line = GeneratedAgentFlowLightColors.line,
    line2 = GeneratedAgentFlowLightColors.line2,
    ember = GeneratedAgentFlowLightColors.ember,
    emberInk = GeneratedAgentFlowLightColors.emberInk,
    running = GeneratedAgentFlowLightColors.running,
    needs = GeneratedAgentFlowLightColors.needs,
    done = GeneratedAgentFlowLightColors.done,
    failed = GeneratedAgentFlowLightColors.failed,
    idle = GeneratedAgentFlowLightColors.idle,
    refusal = GeneratedAgentFlowLightColors.refusal,
    sealed = GeneratedAgentFlowLightColors.sealed,
    human = GeneratedAgentFlowLightColors.human,
    merged = GeneratedAgentFlowLightColors.merged,
    taint = GeneratedAgentFlowLightColors.taint,
    diffAdd = GeneratedAgentFlowLightColors.diffAdd,
    diffDel = GeneratedAgentFlowLightColors.diffDel,
    ring = GeneratedAgentFlowLightColors.ring,
    agent1 = GeneratedAgentFlowLightColors.agent1,
    agent2 = GeneratedAgentFlowLightColors.agent2,
    agent3 = GeneratedAgentFlowLightColors.agent3,
    agent4 = GeneratedAgentFlowLightColors.agent4,
    agent5 = GeneratedAgentFlowLightColors.agent5,
    agent6 = GeneratedAgentFlowLightColors.agent6,
    agent7 = GeneratedAgentFlowLightColors.agent7,
    tileBg = GeneratedAgentFlowLightColors.tileBg,
    tileFg = GeneratedAgentFlowLightColors.tileFg,
    action = GeneratedAgentFlowLightColors.action,
    actionInk = GeneratedAgentFlowLightColors.actionInk,
    secondaryAction = Color(0xFFFFFFFF),
    accent = Color(0xFF6945AA),
    accentTint = Color(0xFFE2D6FC),
    accentTintInk = Color(0xFF4C2E86),
    sheetBg = Color(0xFFFFFFFF),
    userBubble = Color(0xFF483665),
    userBubbleInk = Color(0xFFFFFFFF),
)

val LocalAgentFlowColors = staticCompositionLocalOf { AgentFlowDarkColors }

private val AgentFlowTypography = Typography(
    displayLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.heroSize, lineHeight = GeneratedAgentFlowTypeScale.heroLineHeight, fontWeight = FontWeight.Bold, letterSpacing = (-1.0).sp),
    displaySmall = TextStyle(fontSize = GeneratedAgentFlowTypeScale.displaySize, lineHeight = GeneratedAgentFlowTypeScale.displayLineHeight, fontWeight = FontWeight.Bold, letterSpacing = (-0.875).sp),
    headlineSmall = TextStyle(fontSize = GeneratedAgentFlowTypeScale.h2Size, lineHeight = GeneratedAgentFlowTypeScale.h2LineHeight, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.57).sp),
    titleMedium = TextStyle(fontSize = GeneratedAgentFlowTypeScale.titleSize, lineHeight = GeneratedAgentFlowTypeScale.titleLineHeight, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.35).sp),
    bodyLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.bodySize, lineHeight = GeneratedAgentFlowTypeScale.bodyLineHeight, fontWeight = FontWeight.Normal, letterSpacing = (-0.32).sp),
    bodyMedium = TextStyle(fontSize = 15.sp, lineHeight = 23.sp, fontWeight = FontWeight.Normal, letterSpacing = (-0.3).sp),
    labelLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.uiSize, lineHeight = GeneratedAgentFlowTypeScale.uiLineHeight, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.28).sp),
    labelMedium = TextStyle(fontSize = GeneratedAgentFlowTypeScale.xs2Size, lineHeight = GeneratedAgentFlowTypeScale.xs2LineHeight, fontWeight = FontWeight.Medium),
    labelSmall = TextStyle(
        fontSize = GeneratedAgentFlowTypeScale.xs3Size,
        lineHeight = GeneratedAgentFlowTypeScale.xs3LineHeight,
        fontWeight = FontWeight.SemiBold,
        fontFamily = FontFamily.Monospace,
        letterSpacing = 0.2.sp,
    ),
)

object AgentFlowTokens {
    val colors: AgentFlowColors
        @Composable
        get() = LocalAgentFlowColors.current
}

@Composable
fun AgentFlowTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    val tokens = if (darkTheme) AgentFlowDarkColors else AgentFlowLightColors
    val m3Scheme = if (darkTheme) {
        darkColorScheme(
            primary = tokens.action,
            onPrimary = tokens.actionInk,
            primaryContainer = tokens.accentTint,
            onPrimaryContainer = tokens.accentTintInk,
            secondary = tokens.accent,
            onSecondary = tokens.actionInk,
            tertiary = tokens.sealed,
            background = tokens.bg,
            onBackground = tokens.fg,
            surface = tokens.s1,
            onSurface = tokens.fg,
            surfaceVariant = tokens.s2,
            onSurfaceVariant = tokens.fg2,
            surfaceContainerLowest = tokens.sunk,
            surfaceContainerLow = tokens.s1,
            surfaceContainer = tokens.s2,
            surfaceContainerHigh = tokens.s3,
            surfaceContainerHighest = tokens.s3,
            outline = tokens.line2,
            outlineVariant = tokens.line,
            error = tokens.failed,
            onError = tokens.bg,
        )
    } else {
        lightColorScheme(
            primary = tokens.action,
            onPrimary = tokens.actionInk,
            primaryContainer = tokens.accentTint,
            onPrimaryContainer = tokens.accentTintInk,
            secondary = tokens.accent,
            onSecondary = tokens.actionInk,
            tertiary = tokens.sealed,
            background = tokens.bg,
            onBackground = tokens.fg,
            surface = tokens.s1,
            onSurface = tokens.fg,
            surfaceVariant = tokens.s2,
            onSurfaceVariant = tokens.fg2,
            surfaceContainerLowest = tokens.sunk,
            surfaceContainerLow = tokens.s1,
            surfaceContainer = tokens.s2,
            surfaceContainerHigh = tokens.s3,
            surfaceContainerHighest = tokens.s3,
            outline = tokens.line2,
            outlineVariant = tokens.line,
            error = tokens.failed,
            onError = tokens.actionInk,
        )
    }

    CompositionLocalProvider(LocalAgentFlowColors provides tokens) {
        MaterialTheme(
            colorScheme = m3Scheme,
            typography = AgentFlowTypography,
            content = content,
        )
    }
}
