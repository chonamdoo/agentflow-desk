package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NotificationAndEvidenceModelsTest {
    private fun entry(id: String, at: Long, open: Boolean = true, error: Boolean = false) = NotificationEntry(
        id = id, title = id, kindTag = "approval", createdAtEpochMs = at, isOpen = open, isError = error,
        cardState = CardState.NEEDS_YOU,
    )

    @Test
    fun unreadIsOpenAndNewerThanReadCursor() {
        assertTrue(NotificationProjection.isUnread(entry("a", 200), 100))
        assertFalse(NotificationProjection.isUnread(entry("a", 100), 100))
        assertFalse(NotificationProjection.isUnread(entry("a", 200, open = false), 100))
    }

    @Test
    fun pushBodyCarriesNoAmountsOrHashes() {
        assertEquals("Finance Recon: 결제 승인 필요", NotificationProjection.pushBody("Finance Recon", "결제"))
    }

    @Test
    fun briefingSummaryIsAnAppTallyOfTheSnapshot() {
        val cards = listOf(
            BoardCard("1", "t", "", CardState.NEEDS_YOU, WaitingKind.HUMAN),
            BoardCard("2", "t", "", CardState.READY_TO_MERGE, WaitingKind.CI),
            BoardCard("3", "t", "", CardState.WORKING, WaitingKind.PROVIDER_BACKOFF),
        )
        val lines = BriefingSummary.lines(cards, emptyList(), 0)
        assertTrue(lines.contains("확인 필요 1건이 기다립니다."))
        assertTrue(lines.contains("머지 준비 1건."))
        assertTrue(lines.any { it.contains("실패가 아닙니다") })
        assertEquals(listOf("지금 처리할 항목이 없습니다."), BriefingSummary.lines(emptyList(), emptyList(), 0))
    }

    @Test
    fun formPlacementKeepsShortFormsInlineAndMovesLongOnesToASheet() {
        assertEquals(GenUiFormPlacement.INLINE_WITH_KEYBOARD_BAR, GenUiLayout.formPlacement(3))
        assertEquals(GenUiFormPlacement.BOTTOM_SHEET, GenUiLayout.formPlacement(4))
        val fields = listOf(
            GenUiFormField("a", "A", required = true),
            GenUiFormField("b", "B", value = "x"),
        )
        assertEquals(1, GenUiLayout.filledCount(fields, emptyMap()))
        assertEquals(listOf("a"), GenUiLayout.missingRequired(fields, emptyMap()).map { it.id })
        assertTrue(GenUiLayout.missingRequired(fields, mapOf("a" to "v")).isEmpty())
    }

    @Test
    fun unifiedPatchParserNumbersLinesAndSplitsRows() {
        val patch = "@@ -41,3 +41,3 @@\n interface X {\n-  human?: boolean\n+  owner?: Proof\n }\n"
        val file = UnifiedPatchParser.parse("a.ts", patch, additions = 1, deletions = 1)
        assertEquals(
            listOf(DiffLineKind.CONTEXT, DiffLineKind.DELETE, DiffLineKind.ADD, DiffLineKind.CONTEXT),
            file.lines.map { it.kind },
        )
        assertEquals(42, file.lines[1].lineNumber)
        val rows = UnifiedPatchParser.toSplitRows(file.lines)
        assertEquals(3, rows.size)
        assertEquals(DiffLineKind.DELETE, rows[1].left?.kind)
        assertEquals(DiffLineKind.ADD, rows[1].right?.kind)
    }
}
