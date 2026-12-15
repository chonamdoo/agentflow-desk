package com.agentflow.mobile.core.designsystem

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.backHeaderMinHeight
import com.agentflow.mobile.core.designsystem.components.bottomSheetDragHandleColor
import com.agentflow.mobile.core.designsystem.components.dockBottomPadding
import com.agentflow.mobile.core.designsystem.components.inferSnackbarTone
import com.agentflow.mobile.core.designsystem.components.primaryDisabledContainerColor
import com.agentflow.mobile.core.designsystem.components.primaryDisabledContentColor
import com.agentflow.mobile.core.designsystem.components.secondaryActionContainerColor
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
    fun enforcesE810PurplePrimaryAccentAndDistinctRefusalVsFailedTokens() {
        assertEquals(Color(0xFFBB9AF9), AgentFlowDarkColors.action)
        assertEquals(Color(0xFF261938), AgentFlowDarkColors.actionInk)
        assertEquals(Color(0xFFC9AFFF), AgentFlowDarkColors.accent)
        assertEquals(Color(0xFF403359), AgentFlowDarkColors.accentTint)
        assertEquals(Color(0xFFC9AFFF), AgentFlowDarkColors.accentTintInk)
        assertEquals(Color(0xFF483665), AgentFlowDarkColors.userBubble)

        assertEquals(Color(0xFF6745BF), AgentFlowLightColors.action)
        assertEquals(Color(0xFFFFFFFF), AgentFlowLightColors.actionInk)
        assertEquals(Color(0xFF6945AA), AgentFlowLightColors.accent)
        assertEquals(Color(0xFFE2D6FC), AgentFlowLightColors.accentTint)
        assertEquals(Color(0xFF4C2E86), AgentFlowLightColors.accentTintInk)
        assertEquals(Color(0xFF483665), AgentFlowLightColors.userBubble)

        for (palette in listOf(AgentFlowDarkColors, AgentFlowLightColors)) {
            assertNotEquals(palette.refusal, palette.failed)
            assertTrue(
                "Expected >= 4.5:1 primary button contrast (isDark=${palette.isDark})",
                wcagContrast(palette.actionInk, palette.action) >= 4.5,
            )
            assertTrue(
                "Expected >= 4.5:1 selected dock tab contrast (isDark=${palette.isDark})",
                wcagContrast(palette.accentTintInk, palette.accentTint) >= 4.5,
            )
            assertTrue(
                "Expected >= 4.5:1 user bubble contrast (isDark=${palette.isDark})",
                wcagContrast(palette.userBubbleInk, palette.userBubble) >= 4.5,
            )
        }
    }

    @Test
    fun matchesE810MobileHtmlDarkAndLightHexTokens() {
        assertEquals(Color(0xFF1B1A21), AgentFlowDarkColors.bg)
        assertEquals(Color(0xFF14131A), AgentFlowDarkColors.sunk)
        assertEquals(Color(0xFF27262F), AgentFlowDarkColors.s1)
        assertEquals(Color(0xFF2B2A35), AgentFlowDarkColors.s2)
        assertEquals(Color(0xFF302E39), AgentFlowDarkColors.s3)
        assertEquals(Color(0xFF25242D), AgentFlowDarkColors.sheetBg)
        assertEquals(Color(0xFFF6F5FA), AgentFlowDarkColors.fg)
        assertEquals(Color(0xFFDDD8EE), AgentFlowDarkColors.fg2)
        assertEquals(Color(0xFFB1ADBF), AgentFlowDarkColors.fg3)
        assertEquals(Color(0xFF9793A6), AgentFlowDarkColors.fg4)
        assertEquals(Color(0xFF393741), AgentFlowDarkColors.line)
        assertEquals(Color(0xFF41404E), AgentFlowDarkColors.line2)
        assertEquals(Color(0xFFEFBC86), AgentFlowDarkColors.ember)
        assertEquals(Color(0xFF70CFE8), AgentFlowDarkColors.running)
        assertEquals(Color(0xFFEFBC86), AgentFlowDarkColors.needs)
        assertEquals(Color(0xFF62D99B), AgentFlowDarkColors.done)
        assertEquals(Color(0xFFFF7B82), AgentFlowDarkColors.failed)
        assertEquals(Color(0xFF9793A6), AgentFlowDarkColors.idle)
        assertEquals(Color(0xFFA6CAFD), AgentFlowDarkColors.refusal)
        assertEquals(Color(0xFFC9AFFF), AgentFlowDarkColors.sealed)
        assertEquals(Color(0xFF65CCDF), AgentFlowDarkColors.human)
        assertEquals(Color(0xFFBB9AF9), AgentFlowDarkColors.merged)
        assertEquals(Color(0xFFF29CE4), AgentFlowDarkColors.taint)
        assertEquals(Color(0xFF413656), AgentFlowDarkColors.tileBg)
        assertEquals(Color(0xFFC9AFFF), AgentFlowDarkColors.tileFg)

        assertEquals(Color(0xFFF5F4FA), AgentFlowLightColors.bg)
        assertEquals(Color(0xFFEDEAF6), AgentFlowLightColors.sunk)
        assertEquals(Color(0xFFFFFFFF), AgentFlowLightColors.s1)
        assertEquals(Color(0xFFFFFFFF), AgentFlowLightColors.s2)
        assertEquals(Color(0xFFFFFFFF), AgentFlowLightColors.s3)
        assertEquals(Color(0xFFFFFFFF), AgentFlowLightColors.sheetBg)
        assertEquals(Color(0xFF231E30), AgentFlowLightColors.fg)
        assertEquals(Color(0xFF353044), AgentFlowLightColors.fg2)
        assertEquals(Color(0xFF5F5A70), AgentFlowLightColors.fg3)
        assertEquals(Color(0xFF737083), AgentFlowLightColors.fg4)
        assertEquals(Color(0xFFDEDBE9), AgentFlowLightColors.line)
        assertEquals(Color(0xFFCDC8DC), AgentFlowLightColors.line2)
        assertEquals(Color(0xFF814712), AgentFlowLightColors.ember)
        assertEquals(Color(0xFF006DBD), AgentFlowLightColors.running)
        assertEquals(Color(0xFF9A5300), AgentFlowLightColors.needs)
        assertEquals(Color(0xFF007F43), AgentFlowLightColors.done)
        assertEquals(Color(0xFFC61D25), AgentFlowLightColors.failed)
        assertEquals(Color(0xFF5F5A70), AgentFlowLightColors.idle)
        assertEquals(Color(0xFF3F5A78), AgentFlowLightColors.refusal)
        assertEquals(Color(0xFF5834A7), AgentFlowLightColors.sealed)
        assertEquals(Color(0xFF007190), AgentFlowLightColors.human)
        assertEquals(Color(0xFF6745BF), AgentFlowLightColors.merged)
        assertEquals(Color(0xFF9E206F), AgentFlowLightColors.taint)
        assertEquals(Color(0xFFEDEAF6), AgentFlowLightColors.tileBg)
        assertEquals(Color(0xFF533D85), AgentFlowLightColors.tileFg)

        assertEquals(120, AgentFlowDuration.dur1Ms)
        assertEquals(180, AgentFlowDuration.dur2Ms)
        assertEquals(260, AgentFlowDuration.dur3Ms)
        assertEquals(420, AgentFlowDuration.dur4Ms)
        assertEquals(StatusTone.RUNNING, WaitingKind.CI.tone)
        assertEquals(StatusTone.REFUSAL, WaitingKind.CONTROLLER.tone)
    }

    @Test
    fun guaranteesDisabledPrimaryButtonAndSheetHandleContrastInDarkAndLight() {
        assertEquals(AgentFlowLightColors.sunk, primaryDisabledContainerColor(AgentFlowLightColors))
        assertEquals(AgentFlowLightColors.fg3, primaryDisabledContentColor(AgentFlowLightColors))
        assertNotEquals(AgentFlowLightColors.s1, primaryDisabledContainerColor(AgentFlowLightColors))

        assertEquals(AgentFlowDarkColors.s2, primaryDisabledContainerColor(AgentFlowDarkColors))
        assertEquals(AgentFlowDarkColors.fg4, primaryDisabledContentColor(AgentFlowDarkColors))

        for (palette in listOf(AgentFlowDarkColors, AgentFlowLightColors)) {
            val disabledRatio = wcagContrast(
                primaryDisabledContentColor(palette),
                primaryDisabledContainerColor(palette),
            )
            assertTrue(
                "Expected >= 4.5:1 disabled primary contrast (isDark=${palette.isDark}), got $disabledRatio",
                disabledRatio >= 4.5,
            )
            val handleRatio = wcagContrast(
                bottomSheetDragHandleColor(palette),
                palette.sheetBg,
            )
            assertTrue(
                "Expected >= 3.0:1 drag handle contrast (isDark=${palette.isDark}), got $handleRatio",
                handleRatio >= 3.0,
            )
        }
    }

    @Test
    fun enforcesSecondaryActionTokenAndResponsiveShellMetrics() {
        assertEquals(Color(0xFF34323F), AgentFlowDarkColors.secondaryAction)
        assertEquals(Color(0xFFFFFFFF), AgentFlowLightColors.secondaryAction)
        assertEquals(Color(0xFF34323F), secondaryActionContainerColor(AgentFlowDarkColors))
        assertEquals(Color(0xFFFFFFFF), secondaryActionContainerColor(AgentFlowLightColors))

        for (palette in listOf(AgentFlowDarkColors, AgentFlowLightColors)) {
            val secondaryRatio = wcagContrast(palette.fg, secondaryActionContainerColor(palette))
            assertTrue(
                "Expected >= 4.5:1 secondary button contrast (isDark=${palette.isDark}), got $secondaryRatio",
                secondaryRatio >= 4.5,
            )
        }

        assertEquals(62.dp, backHeaderMinHeight(screenWidthDp = 360, screenHeightDp = 740))
        assertEquals(62.dp, backHeaderMinHeight(screenWidthDp = 390, screenHeightDp = 740))
        assertEquals(74.dp, backHeaderMinHeight(screenWidthDp = 390, screenHeightDp = 844))
        assertEquals(74.dp, backHeaderMinHeight(screenWidthDp = 800, screenHeightDp = 740))
        assertEquals(14.dp, dockBottomPadding(0.dp))
        assertEquals(14.dp, dockBottomPadding(10.dp))
        assertEquals(24.dp, dockBottomPadding(24.dp))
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
    fun enforcesE810RadiusSpacingMotionAndSnackbarToneInference() {
        assertEquals(6.dp, AgentFlowRadius.xs)
        assertEquals(8.dp, AgentFlowRadius.sm)
        assertEquals(12.dp, AgentFlowRadius.md)
        assertEquals(15.dp, AgentFlowRadius.lg)
        assertEquals(20.dp, AgentFlowRadius.xl)
        assertEquals(24.dp, AgentFlowRadius.xxl)
        assertEquals(28.dp, AgentFlowRadius.sheetTop)
        assertEquals(35.dp, AgentFlowRadius.dock)
        assertEquals(29.dp, AgentFlowRadius.dockTab)
        assertEquals(4.dp, AgentFlowSpacing.s1u)
        assertEquals(8.dp, AgentFlowSpacing.s2u)
        assertEquals(12.dp, AgentFlowSpacing.s3u)
        assertEquals(16.dp, AgentFlowSpacing.s4u)
        assertEquals(20.dp, AgentFlowSpacing.s5u)
        assertEquals(24.dp, AgentFlowSpacing.s6u)
        assertEquals(32.dp, AgentFlowSpacing.s7u)
        assertEquals(48.dp, AgentFlowSpacing.s8u)
        assertEquals(72.dp, AgentFlowSpacing.s9u)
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
