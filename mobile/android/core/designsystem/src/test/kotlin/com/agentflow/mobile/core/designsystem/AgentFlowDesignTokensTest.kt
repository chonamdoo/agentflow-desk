package com.agentflow.mobile.core.designsystem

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
    fun guaranteesUniqueGlyphAndLabelForAllElevenCardStates() {
        assertEquals(11, CardState.entries.size)
        assertEquals(11, CardState.entries.map { it.glyph }.toSet().size)
        assertEquals(11, CardState.entries.map { it.labelKo }.toSet().size)
    }
}
