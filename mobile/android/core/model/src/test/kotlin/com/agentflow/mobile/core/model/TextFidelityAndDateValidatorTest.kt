package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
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

    @Test
    fun truncateUtf8BytesStopsCleanlyAtCodepointBoundary() {
        val text = "A🚀한"
        assertEquals("A", TextFidelity.truncateUtf8Bytes(text, 4))
        assertEquals("A🚀", TextFidelity.truncateUtf8Bytes(text, 5))
        assertEquals("A🚀", TextFidelity.truncateUtf8Bytes(text, 7))
        assertEquals("A🚀한", TextFidelity.truncateUtf8Bytes(text, 8))
    }

    @Test
    fun preserveTranscriptBlockKeepsLeadingIndentationAndTrailingNewline() {
        val transcript = "    fun hello() {\n        println(\"hi\")\n    }\n"
        val preserved = TextFidelity.preserveTranscriptBlock(transcript)
        assertEquals(transcript, preserved)
        assertTrue(preserved.startsWith("    "))
        assertTrue(preserved.endsWith("\n"))
    }

    @Test
    fun strictCalendarValidatorRejectsImpossibleDatesAndTimes() {
        assertTrue(StrictDateTimeValidator.isValidIsoDate("2024-02-29"))
        assertTrue(StrictDateTimeValidator.isValidIsoDate("2000-02-29"))
        assertFalse(StrictDateTimeValidator.isValidIsoDate("2025-02-29"))
        assertFalse(StrictDateTimeValidator.isValidIsoDate("1900-02-29"))
        assertFalse(StrictDateTimeValidator.isValidIsoDate("2026-02-30"))
        assertFalse(StrictDateTimeValidator.isValidIsoDate("2026-13-01"))
        assertFalse(StrictDateTimeValidator.isValidIsoDate("2026-00-10"))
        assertFalse(StrictDateTimeValidator.isValidIsoDate("2026-04-31"))
        assertFalse(StrictDateTimeValidator.isValidIsoDate("2026-01-00"))

        assertTrue(StrictDateTimeValidator.isValidTimeOfDay("00:00"))
        assertTrue(StrictDateTimeValidator.isValidTimeOfDay("23:59:59"))
        assertFalse(StrictDateTimeValidator.isValidTimeOfDay("24:00"))
        assertFalse(StrictDateTimeValidator.isValidTimeOfDay("25:10"))
        assertFalse(StrictDateTimeValidator.isValidTimeOfDay("12:60"))
        assertFalse(StrictDateTimeValidator.isValidTimeOfDay("12:00:60"))

        assertTrue(StrictDateTimeValidator.isValidIsoDateTime("2026-11-29T14:30:00Z"))
        assertTrue(StrictDateTimeValidator.isValidIsoDateTime("2026-11-29T14:30:00+09:00"))
        assertFalse(StrictDateTimeValidator.isValidIsoDateTime("2026-02-30T14:30:00Z"))
        assertFalse(StrictDateTimeValidator.isValidIsoDateTime("2026-11-29T25:00:00+09:00"))
        assertFalse(StrictDateTimeValidator.isValidIsoDateTime("2026-11-29T14:30:00+25:00"))

        assertTrue(StrictDateTimeValidator.validateDateRange("2026-11-01", "2026-11-29") is DateTimeValidationResult.Valid)
        assertTrue(StrictDateTimeValidator.validateDateRange("2026-11-29", "2026-11-01") is DateTimeValidationResult.Invalid)
    }

    @Test
    fun boundedPagingClampsLimitsAndPages() {
        assertEquals(100, BoundedPaging.MAX_LIMIT)
        assertEquals(100, BoundedPaging.DEFAULT_MESSAGE_LIMIT)
        assertEquals(50, BoundedPaging.clampLimit(null))
        assertEquals(1, BoundedPaging.clampLimit(0))
        assertEquals(1, BoundedPaging.clampLimit(-10))
        assertEquals(100, BoundedPaging.clampLimit(101))
        assertEquals(100, BoundedPaging.clampLimit(500))
        assertEquals(40, BoundedPaging.clampLimit(40))

        assertEquals(1, BoundedPaging.clampPage(null))
        assertEquals(1, BoundedPaging.clampPage(0))
        assertEquals(1, BoundedPaging.clampPage(-3))
        assertEquals(4, BoundedPaging.clampPage(4))
    }
}
