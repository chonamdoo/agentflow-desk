package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Test

class InlineA2UiFencesTest {

    @Test
    fun countsGenuiAndA2uiFencesTogetherInTextOrder() {
        val text = "앞\n```genui\n{\"a\":1}\n```\n중간\n```A2UI\n{\"b\":2}\n```\n뒤"

        assertEquals("앞\n중간\n```A2UI\n{\"b\":2}\n```\n뒤", InlineA2UiFences.strip(text, listOf(0)))
        assertEquals("앞\n```genui\n{\"a\":1}\n```\n중간\n뒤", InlineA2UiFences.strip(text, listOf(1)))
        assertEquals("앞\n중간\n뒤", InlineA2UiFences.strip(text, listOf(0, 1)))
    }
}
