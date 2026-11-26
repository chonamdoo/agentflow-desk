package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BoardProjectionTest {
    private fun card(id: String, state: CardState, kind: WaitingKind) =
        BoardCard(id = id, title = id, meta = "", cardState = state, waitingKind = kind)

    private val cards = listOf(
        card("pay", CardState.NEEDS_YOU, WaitingKind.HUMAN),
        card("mail", CardState.NEEDS_YOU, WaitingKind.HUMAN),
        card("merge", CardState.READY_TO_MERGE, WaitingKind.CI),
        card("worker", CardState.BLOCKED, WaitingKind.CONTROLLER),
        card("brief", CardState.WORKING, WaitingKind.PROVIDER_BACKOFF),
        card("running", CardState.WORKING, WaitingKind.NONE),
    )

    @Test
    fun titleCountsAttentionCardsOnly() {
        val view = BoardProjection.project(cards, BoardFilter.ALL)
        assertEquals(4, view.titleCount)
        assertEquals(listOf("pay", "mail", "merge", "worker"), view.attention.map { it.id })
    }

    @Test
    fun providerBackoffIsNeverAFailureOrAttention() {
        val view = BoardProjection.project(cards, BoardFilter.ALL)
        assertEquals(listOf("brief"), view.notFailures.map { it.id })
        assertFalse(view.attention.any { it.waitingKind == WaitingKind.PROVIDER_BACKOFF })
    }

    @Test
    fun chipsHideWhenCountIsZeroExceptAll() {
        val onlyHuman = BoardProjection.project(listOf(card("pay", CardState.NEEDS_YOU, WaitingKind.HUMAN)), BoardFilter.ALL)
        assertEquals(listOf(BoardFilter.ALL, BoardFilter.HUMAN), onlyHuman.chips.map { it.filter })
        val empty = BoardProjection.project(emptyList(), BoardFilter.ALL)
        assertEquals(listOf(BoardFilter.ALL), empty.chips.map { it.filter })
        assertEquals(0, empty.chips.single().count)
    }

    @Test
    fun filterNarrowsAttentionAndFallsBackWhenItsChipVanishes() {
        val human = BoardProjection.project(cards, BoardFilter.HUMAN)
        assertEquals(listOf("pay", "mail"), human.attention.map { it.id })
        assertTrue(human.notFailures.isEmpty())
        val backoff = BoardProjection.project(cards, BoardFilter.PROVIDER_BACKOFF)
        assertEquals(listOf("brief"), backoff.notFailures.map { it.id })
        val vanished = BoardProjection.project(listOf(card("pay", CardState.NEEDS_YOU, WaitingKind.HUMAN)), BoardFilter.CI)
        assertEquals(1, vanished.attention.size)
    }

    @Test
    fun ongoingTextFollowsGlossary() {
        val counts = BoardProjection.ongoingCounts(cards)
        assertEquals(2, counts.working)
        assertEquals(2, counts.needsYou)
        assertEquals("AgentFlow · 3개 실행 중 · 확인 필요 2", BoardProjection.ongoingText(3, 2))
    }

    @Test
    fun filterLabelsMatchGlossary() {
        assertEquals(listOf("전체", "사람", "프로바이더", "CI", "컨트롤러"), BoardFilter.entries.map { it.labelKo })
        assertEquals("확인 필요", CardState.NEEDS_YOU.labelKo)
    }
}
