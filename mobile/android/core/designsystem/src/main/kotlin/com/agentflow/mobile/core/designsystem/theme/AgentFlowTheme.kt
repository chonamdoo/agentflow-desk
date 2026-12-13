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
    val xs = 5.dp
    val sm = 7.dp
    val md = 9.dp
    val lg = 12.dp
    val xl = 16.dp
    val xxl = 22.dp
    val sheetTop = 28.dp
    val pill = 999.dp
}

object AgentFlowBorder {
    val hairline = 1.dp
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
    val tileBg: Color = Color(0xFF0B0D12),
    val tileFg: Color = Color(0xFFF5A93C),
) {
    val action: Color get() = fg
    val actionInk: Color get() = bg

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
    bg = Color(0xFF07090F),
    sunk = Color(0xFF040509),
    s1 = Color(0xFF0E1117),
    s2 = Color(0xFF151920),
    s3 = Color(0xFF1E2129),
    fg = Color(0xFFF1F2F5),
    fg2 = Color(0xFFBABEC5),
    fg3 = Color(0xFF8D919A),
    fg4 = Color(0xFF656971),
    hl = Color(0x12FFFFFF),
    hl2 = Color(0x1AFFFFFF),
    line = Color(0x0FFFFFFF),
    line2 = Color(0x1CFFFFFF),
    ember = Color(0xFFFFAA3D),
    emberInk = Color(0xFF261102),
    running = Color(0xFF3CB2F9),
    needs = Color(0xFFFBAD35),
    done = Color(0xFF43CC87),
    failed = Color(0xFFFD595F),
    idle = Color(0xFF71747D),
    refusal = Color(0xFF89A3BF),
    sealed = Color(0xFF8E96FF),
    human = Color(0xFF00C0DE),
    merged = Color(0xFFBD96F6),
    taint = Color(0xFFE273D4),
    diffAdd = Color(0xFF55CB7D),
    diffDel = Color(0xFFFE6765),
    ring = Color(0xFFD8DEEC),
    agent1 = Color(0xFF9AB7F5),
    agent2 = Color(0xFF68C7DD),
    agent3 = Color(0xFFDAA1D4),
    agent4 = Color(0xFFC0AAEC),
    agent5 = Color(0xFFEE9F9E),
    agent6 = Color(0xFF91C892),
    agent7 = Color(0xFFD3B36E),
)

val AgentFlowLightColors = AgentFlowColors(
    isDark = false,
    bg = Color(0xFFFAFBFC),
    sunk = Color(0xFFF0F1F4),
    s1 = Color(0xFFFFFFFF),
    s2 = Color(0xFFF6F7F9),
    s3 = Color(0xFFFFFFFF),
    fg = Color(0xFF12151B),
    fg2 = Color(0xFF3D4149),
    fg3 = Color(0xFF636870),
    fg4 = Color(0xFF848890),
    hl = Color(0xE6FFFFFF),
    hl2 = Color(0xFFFFFFFF),
    line = Color(0x1713161D),
    line2 = Color(0x2B13161D),
    ember = Color(0xFFDA7000),
    emberInk = Color(0xFFFFFBF3),
    running = Color(0xFF006DBD),
    needs = Color(0xFFB26200),
    done = Color(0xFF007F43),
    failed = Color(0xFFD01D21),
    idle = Color(0xFF70757D),
    refusal = Color(0xFF4D667F),
    sealed = Color(0xFF4D47CD),
    human = Color(0xFF00779A),
    merged = Color(0xFF7444B4),
    taint = Color(0xFFB0267C),
    diffAdd = Color(0xFF007736),
    diffDel = Color(0xFFC22630),
    ring = Color(0xFF262E3D),
    agent1 = Color(0xFF4F6EB7),
    agent2 = Color(0xFF00829D),
    agent3 = Color(0xFF985593),
    agent4 = Color(0xFF7D5FAD),
    agent5 = Color(0xFFAC5154),
    agent6 = Color(0xFF3E8343),
    agent7 = Color(0xFF916A00),
)

val LocalAgentFlowColors = staticCompositionLocalOf { AgentFlowDarkColors }

private val AgentFlowTypography = Typography(
    displayLarge = TextStyle(fontSize = 40.sp, lineHeight = 44.sp, fontWeight = FontWeight.Bold, letterSpacing = (-1.2).sp),
    displaySmall = TextStyle(fontSize = 27.sp, lineHeight = 34.sp, fontWeight = FontWeight.Bold, letterSpacing = (-0.6).sp),
    headlineSmall = TextStyle(fontSize = 19.sp, lineHeight = 26.sp, fontWeight = FontWeight.SemiBold, letterSpacing = (-0.3).sp),
    titleMedium = TextStyle(fontSize = 15.5.sp, lineHeight = 22.sp, fontWeight = FontWeight.SemiBold),
    bodyMedium = TextStyle(fontSize = 14.sp, lineHeight = 22.sp, fontWeight = FontWeight.Normal),
    labelLarge = TextStyle(fontSize = 12.5.sp, lineHeight = 18.sp, fontWeight = FontWeight.SemiBold),
    labelMedium = TextStyle(fontSize = 11.sp, lineHeight = 15.sp, fontWeight = FontWeight.SemiBold),
    labelSmall = TextStyle(
        fontSize = 10.sp,
        lineHeight = 13.sp,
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
            secondary = tokens.running,
            onSecondary = tokens.bg,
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
            secondary = tokens.running,
            onSecondary = tokens.bg,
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
    }

    CompositionLocalProvider(LocalAgentFlowColors provides tokens) {
        MaterialTheme(
            colorScheme = m3Scheme,
            typography = AgentFlowTypography,
            content = content,
        )
    }
}
