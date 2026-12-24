package com.agentflow.mobile.core.designsystem

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.backHeaderMinHeight
import com.agentflow.mobile.core.designsystem.components.bottomSheetDragHandleColor
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDockMetrics
import com.agentflow.mobile.core.designsystem.components.inferSnackbarTone
import com.agentflow.mobile.core.designsystem.components.primaryDisabledContainerColor
import com.agentflow.mobile.core.designsystem.components.primaryDisabledContentColor
import com.agentflow.mobile.core.designsystem.components.secondaryActionContainerColor
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDrawerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDuration
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowTypeScale
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowLightColors
import com.agentflow.mobile.core.model.AgentHueSlot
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
    fun drawerUsesSharedSidebarColorsAndLeavesRoomForDismissalOnNarrowScreens() {
        assertEquals(Color(0xFFF6F8FB), AgentFlowLightColors.menuBackground)
        assertEquals(Color(0xFF161C26), AgentFlowDarkColors.menuBackground)
        assertEquals(320.dp, AgentFlowDrawerMetrics.widthFor(360.dp))
        assertEquals(336.dp, AgentFlowDrawerMetrics.widthFor(390.dp))
        assertEquals(336.dp, AgentFlowDrawerMetrics.widthFor(740.dp))
        assertEquals(280.dp, AgentFlowDrawerMetrics.widthFor(320.dp))
        assertEquals(0.dp, AgentFlowDrawerMetrics.widthFor(36.dp))
    }

    @Test
    fun enforcesNeutralPrimaryBlueAccentAndDistinctRefusalVsFailedTokens() {
        assertEquals(Color(0xFFECEEF2), AgentFlowDarkColors.action)
        assertEquals(Color(0xFF12151A), AgentFlowDarkColors.actionInk)
        assertEquals(Color(0xFF95BCFF), AgentFlowDarkColors.accent)
        assertEquals(Color(0xFF161B22), AgentFlowDarkColors.accentTint)
        assertEquals(Color(0xFFA4C8FF), AgentFlowDarkColors.accentTintInk)
        assertEquals(Color(0xFF171B22), AgentFlowDarkColors.userBubble)

        assertEquals(Color(0xFF21252B), AgentFlowLightColors.action)
        assertEquals(Color(0xFFFFFFFF), AgentFlowLightColors.actionInk)
        assertEquals(Color(0xFF2A58AE), AgentFlowLightColors.accent)
        assertEquals(Color(0xFFEDF0F5), AgentFlowLightColors.accentTint)
        assertEquals(Color(0xFF224B9B), AgentFlowLightColors.accentTintInk)
        assertEquals(Color(0xFFE9EBEF), AgentFlowLightColors.userBubble)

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
    fun menuScrimKeepsSystemIconsVisibleOverTheExposedActivity() {
        for (palette in listOf(AgentFlowDarkColors, AgentFlowLightColors)) {
            val scrim = palette.menuScrim
            val backdrop = blendOver(scrim, palette.bg, scrim.alpha)
            val navigationIcon = if (palette.isDark) Color.White else Color(0xFF666666)
            assertTrue(wcagContrast(navigationIcon, backdrop) >= 3.0)
        }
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
        assertEquals(Color(0xFF171B22), AgentFlowDarkColors.secondaryAction)
        assertEquals(Color(0xFFE9EBEF), AgentFlowLightColors.secondaryAction)
        assertEquals(Color(0xFF171B22), secondaryActionContainerColor(AgentFlowDarkColors))
        assertEquals(Color(0xFFE9EBEF), secondaryActionContainerColor(AgentFlowLightColors))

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
        assertEquals(12.dp, AgentFlowDockMetrics.bottomGap)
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
    fun enforcesSnackbarToneInference() {
        assertEquals(StatusTone.RUNNING, WaitingKind.CI.tone)
        assertEquals(StatusTone.REFUSAL, WaitingKind.CONTROLLER.tone)
        assertEquals(SnackbarTone.ERROR, inferSnackbarTone("잘못된 URL 형식입니다"))
        assertEquals(SnackbarTone.ERROR, inferSnackbarTone("호스트 저장 실패"))
        assertEquals(SnackbarTone.ERROR, inferSnackbarTone("메시지를 보내지 못했습니다"))
        assertEquals(SnackbarTone.ERROR, inferSnackbarTone("거부 — 보기만 권한으로는 보낼 수 없습니다"))
        assertEquals(SnackbarTone.SUCCESS, inferSnackbarTone("접수했습니다"))
        assertEquals(SnackbarTone.SUCCESS, inferSnackbarTone("연결 저장됨"))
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
