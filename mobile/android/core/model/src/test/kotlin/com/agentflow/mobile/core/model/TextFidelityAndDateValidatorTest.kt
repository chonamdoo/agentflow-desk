package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class TextFidelityAndDateValidatorTest {
    @Test
    fun truncateCodepointsNeverSplitsSurrogatePairsOrMultibyteBoundaries() {
        val mixed = "a🚀b🎉c"
        val two = TextFidelity.truncateCodepoints(mixed, 2)
        assertEquals("a🚀", two)
        assertFalse(Character.isHighSurrogate(two.last()))

        val withEllipsis = TextFidelity.truncateCodepoints(mixed, 3, ellipsis = "…")
        assertEquals("a🚀b…", withEllipsis)

        val korean = "안녕하세요"
        assertEquals("안녕", TextFidelity.truncateCodepoints(korean, 2))
        assertEquals(korean, TextFidelity.truncateCodepoints(korean, 10))
    }
}
