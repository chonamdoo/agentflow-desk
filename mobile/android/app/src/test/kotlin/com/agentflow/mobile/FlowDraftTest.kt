package com.agentflow.mobile.ui.screens

import org.junit.Assert.assertEquals
import org.junit.Test

class FlowDraftTest {
    @Test
    fun draftOrderRespectsBoundsAndEscapesYamlText() {
        val source = FlowDraft("Plan: #2", listOf("Review", "Write"))
        assertEquals(source, source.move(0, -1))
        assertEquals(source, source.move(1, 2))
        val result = source.move(1, 0)
        assertEquals("name: \"Plan: #2\"\nsteps:\n  - \"Write\"\n  - \"Review\"", result.yaml())
        assertEquals(listOf("Review", "Write"), source.steps)
    }
}
