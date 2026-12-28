package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BoardProjectionTest {
    private fun card(
        id: String,
        state: CardState,
        kind: WaitingKind,
        kindTag: String? = null,
        approvalId: String? = null,
        runId: String? = null,
    ) = BoardCard(
        id = id,
        title = id,
        meta = "",
        cardState = state,
        waitingKind = kind,
        kindTag = kindTag,
        approvalId = approvalId,
        runId = runId,
    )

    private val cards = listOf(
        card("pay", CardState.NEEDS_YOU, WaitingKind.HUMAN, kindTag = "approval", approvalId = "appr-1"),
        card("ask", CardState.NEEDS_YOU, WaitingKind.HUMAN, kindTag = "question", runId = "run-q"),
        card("merge", CardState.READY_TO_MERGE, WaitingKind.CI, kindTag = "pr_review"),
        card("worker", CardState.BLOCKED, WaitingKind.CONTROLLER, kindTag = "run_failed"),
        card("brief", CardState.WORKING, WaitingKind.PROVIDER_BACKOFF),
        card("running", CardState.WORKING, WaitingKind.NONE),
    )

    @Test
    fun titleCountsAttentionCardsOnly() {
        val view = BoardProjection.project(cards, BoardFilter.ALL)
        assertEquals(4, view.titleCount)
        assertEquals(listOf("pay", "ask", "merge", "worker"), view.attention.map { it.id })
    }

    @Test
    fun providerBackoffIsNeverAFailureOrAttention() {
        val view = BoardProjection.project(cards, BoardFilter.ALL)
        assertEquals(listOf("brief"), view.notFailures.map { it.id })
        assertFalse(view.attention.any { it.waitingKind == WaitingKind.PROVIDER_BACKOFF })
    }

    @Test
    fun filterOrderAndLabelsMatchNaraPrototype() {
        assertEquals(
            listOf("모두", "승인", "질문", "모아 정하기", "머지"),
            BoardFilter.entries.map { it.labelKo },
        )
    }

    @Test
    fun chipsHideWhenCountIsZeroExceptAll() {
        val onlyApproval = BoardProjection.project(
            listOf(card("pay", CardState.NEEDS_YOU, WaitingKind.HUMAN, kindTag = "approval", approvalId = "appr-1")),
            BoardFilter.ALL,
        )
        assertEquals(listOf(BoardFilter.ALL, BoardFilter.APPROVAL), onlyApproval.chips.map { it.filter })
        val empty = BoardProjection.project(emptyList(), BoardFilter.ALL)
        assertEquals(listOf(BoardFilter.ALL), empty.chips.map { it.filter })
        assertEquals(0, empty.chips.single().count)
    }

    @Test
    fun filterNarrowsAttentionToMatchingCategory() {
        assertEquals(listOf("pay"), BoardProjection.project(cards, BoardFilter.APPROVAL).attention.map { it.id })
        assertEquals(listOf("ask"), BoardProjection.project(cards, BoardFilter.QUESTION).attention.map { it.id })
        assertEquals(listOf("worker"), BoardProjection.project(cards, BoardFilter.BATCH).attention.map { it.id })
        assertEquals(listOf("merge"), BoardProjection.project(cards, BoardFilter.MERGE).attention.map { it.id })
        assertTrue(BoardProjection.project(cards, BoardFilter.APPROVAL).notFailures.isEmpty())
        val noneMatched = BoardProjection.project(
            listOf(card("pay", CardState.NEEDS_YOU, WaitingKind.HUMAN, kindTag = "approval")),
            BoardFilter.MERGE,
        )
        assertTrue(noneMatched.attention.isEmpty())
        assertEquals(1, noneMatched.titleCount)
    }

    @Test
    fun koreanKindTagsRouteToMatchingFilterAndStayOutOfQuestionFallback() {
        val runCards = listOf(
            card("approve-ko", CardState.NEEDS_YOU, WaitingKind.HUMAN, kindTag = "승인", runId = "run-1"),
            card("spec-ko", CardState.NEEDS_YOU, WaitingKind.HUMAN, kindTag = "설계 승인", runId = "run-2"),
            card("merge-ko", CardState.NEEDS_YOU, WaitingKind.HUMAN, kindTag = "머지", runId = "run-3"),
            card("conflict-run", CardState.NEEDS_YOU, WaitingKind.HUMAN, kindTag = "conflict", runId = "run-4"),
            card("untagged-run", CardState.NEEDS_YOU, WaitingKind.HUMAN, kindTag = null, runId = "run-5"),
        )

        assertEquals(
            listOf("approve-ko", "spec-ko"),
            BoardProjection.project(runCards, BoardFilter.APPROVAL).attention.map { it.id },
        )
        assertEquals(
            listOf("merge-ko"),
            BoardProjection.project(runCards, BoardFilter.MERGE).attention.map { it.id },
        )
        assertEquals(
            listOf("conflict-run"),
            BoardProjection.project(runCards, BoardFilter.BATCH).attention.map { it.id },
        )
        assertEquals(
            listOf("untagged-run"),
            BoardProjection.project(runCards, BoardFilter.QUESTION).attention.map { it.id },
        )
    }
}
