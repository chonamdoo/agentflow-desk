package com.agentflow.mobile.core.designsystem

import androidx.compose.ui.graphics.Color
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.model.CardState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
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
        assertEquals(Color(0xFFFBAD36), AgentFlowDarkColors.needs)
        assertEquals(Color(0xFF43CC87), AgentFlowDarkColors.done)
        assertEquals(Color(0xFFFD595F), AgentFlowDarkColors.failed)
        assertEquals(Color(0xFF70747D), AgentFlowDarkColors.idle)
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
    }

    @Test
    fun avoidsLowContrastStatusColorsOnBodyText() {
        assertEquals(AgentFlowDarkColors.fg2, AgentFlowDarkColors.accessibleToneTextColor(AgentFlowDarkColors.idle))
        assertEquals(AgentFlowDarkColors.needs, AgentFlowDarkColors.accessibleToneTextColor(AgentFlowDarkColors.needs))
        assertEquals(AgentFlowLightColors.fg2, AgentFlowLightColors.accessibleToneTextColor(AgentFlowLightColors.idle))
        assertEquals(AgentFlowLightColors.fg2, AgentFlowLightColors.accessibleToneTextColor(AgentFlowLightColors.needs))
    }

    @Test
    fun guaranteesUniqueGlyphAndLabelForAllElevenCardStates() {
        assertEquals(11, CardState.entries.size)
        assertEquals(11, CardState.entries.map { it.glyph }.toSet().size)
        assertEquals(11, CardState.entries.map { it.labelKo }.toSet().size)
    }
}
