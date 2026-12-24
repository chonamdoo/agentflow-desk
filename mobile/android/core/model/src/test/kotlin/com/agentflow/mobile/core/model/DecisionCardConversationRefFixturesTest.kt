package com.agentflow.mobile.core.model

import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DecisionCardConversationRefFixturesTest {
    @Test
    fun invisibleOnlyQuotesAreInvalidAndControlCharsAreStrippedFromChip() {
        for (q in listOf("\u200B", "\uFEFF", "\u0007", "\u202E")) {
            assertEquals(false, DecisionEvidenceSanitizer.isValidStoredEvidenceItem(DecisionEvidenceItem(kind = "conversation_ref", quote = q)))
        }
        val item = DecisionEvidenceItem(kind = "conversation_ref", quote = "a\u202Eb")
        assertTrue(DecisionEvidenceSanitizer.isValidStoredEvidenceItem(item))
        assertEquals("“ab”", DecisionEvidenceSanitizer.formatEvidencePrimaryLine(item))
    }

    @Test
    fun normalizeStoredDecisionKeepsCleanedConversationRefAndMovesInvalidToUnverified() {
        val claims = DecisionOptionClaims(
            impact = persistentListOf(
                DecisionEvidenceClaim(
                    "유효",
                    persistentListOf(DecisionEvidenceItem(kind = "conversation_ref", quote = "a\u202Eb", messageId = "  u2\u200B ", note = "메모")),
                ),
                DecisionEvidenceClaim(
                    "빈 id",
                    persistentListOf(DecisionEvidenceItem(kind = "conversation_ref", quote = "무중단", messageId = "\u200B ")),
                ),
                DecisionEvidenceClaim(
                    "무효",
                    persistentListOf(DecisionEvidenceItem(kind = "conversation_ref", quote = "\u200B\uFEFF")),
                ),
            ),
        )
        val n = DecisionEvidenceSanitizer.normalizeStoredDecision(emptyList(), claims, DecisionCardEvidence())
        val kept = n.blockClaims.impact
        assertEquals(listOf("유효", "빈 id"), kept.map { it.text })
        val first = kept[0].evidence.single()
        assertEquals("ab", first.quote)
        assertEquals("u2", first.messageId)
        assertEquals("메모", first.note)
        assertNull(kept[1].evidence.single().messageId)
        assertEquals("무중단", kept[1].evidence.single().quote)
        val moved = n.evidence.unverified.single()
        assertEquals("무효", moved.text)
        assertEquals("invalid_evidence", moved.code)
        assertEquals("host", moved.origin)
    }
}
