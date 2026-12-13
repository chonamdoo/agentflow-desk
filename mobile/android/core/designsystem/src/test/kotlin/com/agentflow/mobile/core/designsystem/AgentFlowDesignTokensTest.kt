package com.agentflow.mobile.core.designsystem

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.inferSnackbarTone
import com.agentflow.mobile.core.designsystem.theme.AgentFlowColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDuration
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.WaitingKind
import kotlin.math.pow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class AgentFlowDesignTokensTest {

    @Test
    fun enforcesAchromaticPrimaryButtonsAndDistinctRefusalVsFailedTokens() {
        for (palette in listOf(AgentFlowDarkColors, AgentFlowLightColors)) {
            assertEquals(palette.fg, palette.action)
            assertEquals(palette.bg, palette.actionInk)
            assertNotEquals(palette.ember, palette.action)
            assertNotEquals(palette.refusal, palette.failed)
        }
    }

    @Test
    fun matchesBrowserAuditedDarkAndLightHexTokens() {
        assertEquals(Color(0xFF07090F), AgentFlowDarkColors.bg)
        assertEquals(Color(0xFF040509), AgentFlowDarkColors.sunk)
        assertEquals(Color(0xFF0E1117), AgentFlowDarkColors.s1)
        assertEquals(Color(0xFF151920), AgentFlowDarkColors.s2)
        assertEquals(Color(0xFF1E2129), AgentFlowDarkColors.s3)
        assertEquals(Color(0xFFF1F2F5), AgentFlowDarkColors.fg)
        assertEquals(Color(0xFF07090F), AgentFlowDarkColors.actionInk)
        assertEquals(Color(0xFFF1F2F5), AgentFlowDarkColors.action)
        assertEquals(Color(0xFFFFAA3D), AgentFlowDarkColors.ember)
        assertEquals(Color(0xFF3CB2F9), AgentFlowDarkColors.running)
        assertEquals(Color(0xFFFBAD35), AgentFlowDarkColors.needs)
        assertEquals(Color(0xFF43CC87), AgentFlowDarkColors.done)
        assertEquals(Color(0xFFFD595F), AgentFlowDarkColors.failed)
        assertEquals(Color(0xFF71747D), AgentFlowDarkColors.idle)
        assertEquals(Color(0xFF89A3BF), AgentFlowDarkColors.refusal)
        assertEquals(Color(0xFF8E96FF), AgentFlowDarkColors.sealed)
        assertEquals(Color(0xFF00C0DE), AgentFlowDarkColors.human)
        assertEquals(Color(0xFFBD96F6), AgentFlowDarkColors.merged)
        assertEquals(Color(0xFFE273D4), AgentFlowDarkColors.taint)
        assertEquals(Color(0xFF55CB7D), AgentFlowDarkColors.diffAdd)
        assertEquals(Color(0xFFFE6765), AgentFlowDarkColors.diffDel)
        assertEquals(Color(0xFF9AB7F5), AgentFlowDarkColors.agent1)
        assertEquals(Color(0xFF68C7DD), AgentFlowDarkColors.agent2)
        assertEquals(Color(0xFFDAA1D4), AgentFlowDarkColors.agent3)
        assertEquals(Color(0xFFC0AAEC), AgentFlowDarkColors.agent4)
        assertEquals(Color(0xFFEE9F9E), AgentFlowDarkColors.agent5)
        assertEquals(Color(0xFF91C892), AgentFlowDarkColors.agent6)
        assertEquals(Color(0xFFD3B36E), AgentFlowDarkColors.agent7)

        assertEquals(Color(0xFFFAFBFC), AgentFlowLightColors.bg)
        assertEquals(Color(0xFFF0F1F4), AgentFlowLightColors.sunk)
        assertEquals(Color(0xFFFFFFFF), AgentFlowLightColors.s1)
        assertEquals(Color(0xFFF6F7F9), AgentFlowLightColors.s2)
        assertEquals(Color(0xFFFFFFFF), AgentFlowLightColors.s3)
        assertEquals(Color(0xFF12151B), AgentFlowLightColors.fg)
        assertEquals(Color(0xFFFAFBFC), AgentFlowLightColors.actionInk)
        assertEquals(Color(0xFF12151B), AgentFlowLightColors.action)
        assertEquals(Color(0xFFDA7000), AgentFlowLightColors.ember)
        assertEquals(Color(0xFF006DBD), AgentFlowLightColors.running)
        assertEquals(Color(0xFFB26200), AgentFlowLightColors.needs)
        assertEquals(Color(0xFF007F43), AgentFlowLightColors.done)
        assertEquals(Color(0xFFD01D21), AgentFlowLightColors.failed)
        assertEquals(Color(0xFF70757D), AgentFlowLightColors.idle)
        assertEquals(Color(0xFF4D667F), AgentFlowLightColors.refusal)
        assertEquals(Color(0xFF4D47CD), AgentFlowLightColors.sealed)
        assertEquals(Color(0xFF00779A), AgentFlowLightColors.human)
        assertEquals(Color(0xFF7444B4), AgentFlowLightColors.merged)
        assertEquals(Color(0xFFB0267C), AgentFlowLightColors.taint)
        assertEquals(Color(0xFF007736), AgentFlowLightColors.diffAdd)
        assertEquals(Color(0xFFC22630), AgentFlowLightColors.diffDel)
        assertEquals(Color(0xFF4F6EB7), AgentFlowLightColors.agent1)
        assertEquals(Color(0xFF00829D), AgentFlowLightColors.agent2)
        assertEquals(Color(0xFF985593), AgentFlowLightColors.agent3)
        assertEquals(Color(0xFF7D5FAD), AgentFlowLightColors.agent4)
        assertEquals(Color(0xFFAC5154), AgentFlowLightColors.agent5)
        assertEquals(Color(0xFF3E8343), AgentFlowLightColors.agent6)
        assertEquals(Color(0xFF916A00), AgentFlowLightColors.agent7)

        assertEquals(Color(0xFF0B0D12), AgentFlowDarkColors.tileBg)
        assertEquals(Color(0xFFF5A93C), AgentFlowDarkColors.tileFg)
        assertEquals(Color(0x1713161D), AgentFlowLightColors.line)
        assertEquals(Color(0x2B13161D), AgentFlowLightColors.line2)
        assertEquals(120, AgentFlowDuration.dur1Ms)
        assertEquals(180, AgentFlowDuration.dur2Ms)
        assertEquals(260, AgentFlowDuration.dur3Ms)
        assertEquals(420, AgentFlowDuration.dur4Ms)
        assertEquals(StatusTone.RUNNING, WaitingKind.CI.tone)
        assertEquals(StatusTone.REFUSAL, WaitingKind.CONTROLLER.tone)
    }

    @Test
    fun avoidsLowContrastStatusColorsOnBodyText() {
        assertEquals(AgentFlowDarkColors.fg2, AgentFlowDarkColors.accessibleToneTextColor(StatusTone.IDLE))
        assertEquals(AgentFlowDarkColors.needs, AgentFlowDarkColors.accessibleToneTextColor(StatusTone.NEEDS))
        assertEquals(AgentFlowLightColors.fg2, AgentFlowLightColors.accessibleToneTextColor(StatusTone.IDLE))
        assertEquals(AgentFlowLightColors.fg2, AgentFlowLightColors.accessibleToneTextColor(StatusTone.NEEDS))
        assertEquals(AgentFlowLightColors.fg2, AgentFlowLightColors.accessibleToneTextColor(StatusTone.DONE))

        for (palette in listOf(AgentFlowDarkColors, AgentFlowLightColors)) {
            for (tone in StatusTone.entries) {
                val pillBg = blendOver(palette.toneColor(tone), palette.s1, 0.15f)
                val ratio = wcagContrast(palette.accessibleToneTextColor(tone), pillBg)
                assertTrue("Expected >= 4.5:1 contrast for $tone (isDark=${palette.isDark}), got $ratio", ratio >= 4.5)
            }
        }
    }

    @Test
    fun guaranteesUniqueGlyphAndLabelForAllElevenCardStates() {
        assertEquals(11, CardState.entries.size)
        assertEquals(11, CardState.entries.map { it.glyph }.toSet().size)
        assertEquals(11, CardState.entries.map { it.labelKo }.toSet().size)
    }

    @Test
    fun enforcesMotionGeometryAndErrorSnackbarToneInference() {
        assertEquals(12.dp, AgentFlowRadius.lg)
        assertEquals(28.dp, AgentFlowRadius.sheetTop)
        assertEquals(0.75f, AgentFlowMotion.SPRING_DAMPING_RATIO)
        assertEquals(420f, AgentFlowMotion.SPRING_STIFFNESS)
        assertEquals(0.985f, AgentFlowMotion.PRESS_SCALE)

        assertEquals(SnackbarTone.ERROR, inferSnackbarTone("잘못된 URL 형식입니다"))
        assertEquals(SnackbarTone.ERROR, inferSnackbarTone("호스트 저장 실패"))
        assertEquals(SnackbarTone.ERROR, inferSnackbarTone("메시지를 보내지 못했습니다"))
        assertEquals(SnackbarTone.ERROR, inferSnackbarTone("거부 — 보기만 권한으로는 보낼 수 없습니다"))
        assertEquals(SnackbarTone.SUCCESS, inferSnackbarTone("접수했습니다"))
        assertEquals(SnackbarTone.SUCCESS, inferSnackbarTone("연결 저장됨"))
    }

    @Test
    fun locksNineStepSpacingScaleValues() {
        assertEquals(4.dp, AgentFlowSpacing.s1u)
        assertEquals(8.dp, AgentFlowSpacing.s2u)
        assertEquals(12.dp, AgentFlowSpacing.s3u)
        assertEquals(16.dp, AgentFlowSpacing.s4u)
        assertEquals(20.dp, AgentFlowSpacing.s5u)
        assertEquals(24.dp, AgentFlowSpacing.s6u)
        assertEquals(32.dp, AgentFlowSpacing.s7u)
        assertEquals(48.dp, AgentFlowSpacing.s8u)
        assertEquals(72.dp, AgentFlowSpacing.s9u)
    }

    private fun blendOver(fg: Color, bg: Color, alpha: Float): Color = Color(
        red = alpha * fg.red + (1f - alpha) * bg.red,
        green = alpha * fg.green + (1f - alpha) * bg.green,
        blue = alpha * fg.blue + (1f - alpha) * bg.blue,
        alpha = 1f,
    )

    private fun relativeLuminance(c: Color): Double {
        fun lin(v: Float): Double {
            val d = v.toDouble()
            return if (d <= 0.04045) d / 12.92 else ((d + 0.055) / 1.055).pow(2.4)
        }
        return 0.2126 * lin(c.red) + 0.7152 * lin(c.green) + 0.0722 * lin(c.blue)
    }

    private fun wcagContrast(a: Color, b: Color): Double {
        val la = relativeLuminance(a)
        val lb = relativeLuminance(b)
        val hi = maxOf(la, lb)
        val lo = minOf(la, lb)
        return (hi + 0.05) / (lo + 0.05)
    }
}
