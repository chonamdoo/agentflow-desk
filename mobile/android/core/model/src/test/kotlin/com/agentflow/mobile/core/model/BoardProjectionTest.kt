package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
    fun providerBackoffIsNeverAFailureOrAttention() {
        val view = BoardProjection.project(cards, BoardFilter.ALL)
        assertEquals(listOf("brief"), view.notFailures.map { it.id })
        assertFalse(view.attention.any { it.waitingKind == WaitingKind.PROVIDER_BACKOFF })
    }
}
