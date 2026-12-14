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
    val xs = 6.dp
    val sm = 8.dp
    val md = 12.dp
    val lg = 15.dp
    val xl = 20.dp
    val xxl = 24.dp
    val sheetTop = 28.dp
    val dock = 35.dp
    val dockTab = 29.dp
    val pill = 999.dp
}

object AgentFlowBorder {
    val hairline = 1.dp
}

object AgentFlowDockMetrics {
    val horizontalInset = 14.dp
    val bottomInsetMin = 14.dp
    val capsulePadding = 6.dp
}

object AgentFlowDuration {
    const val dur1Ms = 120
    const val dur2Ms = 180
    const val dur3Ms = 260
    const val dur4Ms = 420
}

object AgentFlowMotion {
    const val SPRING_DAMPING_RATIO = 0.75f
    const val SPRING_STIFFNESS = 420f
    const val PRESS_SCALE = 0.985f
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
    bg = Color(0xFF1B1A21),
    sunk = Color(0xFF14131A),
    s1 = Color(0xFF27262F),
    s2 = Color(0xFF2B2A35),
    s3 = Color(0xFF302E39),
    fg = Color(0xFFF6F5FA),
    fg2 = Color(0xFFDDD8EE),
    fg3 = Color(0xFFB1ADBF),
    fg4 = Color(0xFF9793A6),
    hl = Color(0x0DFFFFFF),
    hl2 = Color(0x14FFFFFF),
    line = Color(0xFF393741),
    line2 = Color(0xFF41404E),
    ember = Color(0xFFEFBC86),
    emberInk = Color(0xFF261938),
    running = Color(0xFF70CFE8),
    needs = Color(0xFFEFBC86),
    done = Color(0xFF62D99B),
    failed = Color(0xFFFF7B82),
    idle = Color(0xFF9793A6),
    refusal = Color(0xFFA6CAFD),
    sealed = Color(0xFFC9AFFF),
    human = Color(0xFF65CCDF),
    merged = Color(0xFFBB9AF9),
    taint = Color(0xFFF29CE4),
    diffAdd = Color(0xFF62D99B),
    diffDel = Color(0xFFFF7B82),
    ring = Color(0xFFC9AFFF),
    agent1 = Color(0xFF9AB7F5),
    agent2 = Color(0xFF65CCDF),
    agent3 = Color(0xFFF495A6),
    agent4 = Color(0xFFC5A2FF),
    agent5 = Color(0xFFF2C598),
    agent6 = Color(0xFF91C892),
    agent7 = Color(0xFFA6CAFD),
    tileBg = Color(0xFF413656),
    tileFg = Color(0xFFC9AFFF),
    action = Color(0xFFBB9AF9),
    actionInk = Color(0xFF261938),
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
    bg = Color(0xFFF5F4FA),
    sunk = Color(0xFFEDEAF6),
    s1 = Color(0xFFFFFFFF),
    s2 = Color(0xFFFFFFFF),
    s3 = Color(0xFFFFFFFF),
    fg = Color(0xFF231E30),
    fg2 = Color(0xFF353044),
    fg3 = Color(0xFF5F5A70),
    fg4 = Color(0xFF737083),
    hl = Color(0xE6FFFFFF),
    hl2 = Color(0xFFFFFFFF),
    line = Color(0xFFDEDBE9),
    line2 = Color(0xFFCDC8DC),
    ember = Color(0xFF814712),
    emberInk = Color(0xFFFFFFFF),
    running = Color(0xFF006DBD),
    needs = Color(0xFF9A5300),
    done = Color(0xFF007F43),
    failed = Color(0xFFC61D25),
    idle = Color(0xFF5F5A70),
    refusal = Color(0xFF3F5A78),
    sealed = Color(0xFF5834A7),
    human = Color(0xFF007190),
    merged = Color(0xFF6745BF),
    taint = Color(0xFF9E206F),
    diffAdd = Color(0xFF007736),
    diffDel = Color(0xFFC61D25),
    ring = Color(0xFF6945AA),
    agent1 = Color(0xFF4F6EB7),
    agent2 = Color(0xFF00829D),
    agent3 = Color(0xFF985593),
    agent4 = Color(0xFF6945AA),
    agent5 = Color(0xFFAC5154),
    agent6 = Color(0xFF3E8343),
    agent7 = Color(0xFF814712),
    tileBg = Color(0xFFEDEAF6),
    tileFg = Color(0xFF533D85),
    action = Color(0xFF6745BF),
    actionInk = Color(0xFFFFFFFF),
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
    displayLarge = TextStyle(fontSize = 36.sp, lineHeight = 42.sp, fontWeight = FontWeight.Bold, letterSpacing = (-1.0).sp),
    displaySmall = TextStyle(fontSize = 25.sp, lineHeight = 31.sp, fontWeight = FontWeight.Bold, letterSpacing = (-0.875).sp),
    headlineSmall = TextStyle(fontSize = 19.sp, lineHeight = 26.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.57).sp),
    titleMedium = TextStyle(fontSize = 15.sp, lineHeight = 21.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.35).sp),
    bodyLarge = TextStyle(fontSize = 16.sp, lineHeight = 25.sp, fontWeight = FontWeight.Normal, letterSpacing = (-0.32).sp),
    bodyMedium = TextStyle(fontSize = 15.sp, lineHeight = 23.sp, fontWeight = FontWeight.Normal, letterSpacing = (-0.3).sp),
    labelLarge = TextStyle(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.28).sp),
    labelMedium = TextStyle(fontSize = 12.sp, lineHeight = 17.sp, fontWeight = FontWeight.Medium),
    labelSmall = TextStyle(
        fontSize = 11.sp,
        lineHeight = 15.sp,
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
