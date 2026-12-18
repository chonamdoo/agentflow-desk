package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.HostSessionKey
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.usecase.GenUiSubmissionAuthority
import com.agentflow.mobile.domain.usecase.GenUiThread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiSubmissionAuthorityRecoveryTest {
    private val authority = GenUiSubmissionAuthority()
    private val thread = thread("host-1", "bot-a")

    private fun thread(hostId: String, botId: String, pairedAt: Long = 1L) =
        GenUiThread(HostSessionKey(hostId, "https://desk.tail9f.ts.net", pairedAt), botId)

    private fun covers(blockId: String, at: GenUiThread = thread) = authority.hold(at).covers(blockId)

    private fun read(vararg openIds: String) = authority.completeRead(authority.beginRead(thread), openIds.toSet())

    @Test
    fun aBlockHoldLeavesEveryOtherCardUsable() {
        authority.holdBlock(thread, "x")
        assertTrue(covers("x"))
        assertFalse(covers("y"))
        assertTrue(read("y"))
        assertTrue(covers("x"))
        assertTrue(read("x", "y"))
        assertFalse(covers("x"))
        assertFalse(authority.hold(thread).isActive)
    }

    @Test
    fun aThreadHoldReopensOnlyCardsInTheNewestRead() {
        authority.holdThread(thread)
        assertTrue(covers("x"))
        assertFalse(covers("x", thread("host-1", "bot-b")))
        assertFalse(covers("x", thread("host-2", "bot-a")))

        assertTrue(read("x"))
        assertFalse(covers("x"))
        assertTrue(covers("y"))
        assertTrue(read("y"))
        assertTrue(covers("x"))
        assertFalse(covers("y"))
    }

    @Test
    fun anUnverifiedCardIsLockedWithoutAskingForAnotherReadUntilOneConfirmsIt() {
        assertTrue(read("x"))
        authority.holdUnverified(thread, setOf("y"))
        assertTrue(covers("y"))
        assertFalse(covers("x"))
        assertFalse(authority.hold(thread).needsRead)

        assertTrue(read("x"))
        assertTrue(covers("y"))
        assertTrue(read("x", "y"))
        assertFalse(authority.hold(thread).isActive)
    }

    @Test
    fun readsStartedBeforeTheLastDamageOrReplacedByANewerReadAreRefused() {
        val early = authority.beginRead(thread)
        authority.holdThread(thread)
        assertFalse(authority.completeRead(early, setOf("x")))

        val first = authority.beginRead(thread)
        val second = authority.beginRead(thread)
        assertFalse(authority.completeRead(first, setOf("x")))
        assertTrue(covers("x"))
        authority.holdBlock(thread, "x")
        assertFalse(authority.completeRead(second, setOf("x")))
        assertTrue(authority.hold(thread).needsRead)

        assertTrue(read("x"))
        assertFalse(covers("x"))
    }

    @Test
    fun aCardInFlightIsSentOnceAndIsNotReopenedByAReadTakenMeanwhile() {
        assertTrue(authority.beginSubmit(thread, "x"))
        assertFalse(authority.beginSubmit(thread, "x"))
        assertTrue(authority.beginSubmit(thread, "y"))

        authority.holdBlock(thread, "x")
        assertTrue(read("x", "y"))
        assertTrue(covers("x"))
        val meanwhile = authority.beginRead(thread)
        authority.endSubmit(thread, "x")
        authority.endSubmit(thread, "y")
        assertFalse(authority.completeRead(meanwhile, setOf("x", "y")))
        assertFalse(authority.beginSubmit(thread, "x"))
        assertTrue(authority.beginSubmit(thread, "y"))

        assertTrue(read("x"))
        assertTrue(authority.beginSubmit(thread, "x"))
    }

    @Test
    fun anAmbiguousFrameDoesNotLookLikeALostConnection() {
        val live = BotLiveReducer.reduce(
            BotLiveUiState(),
            BotLiveUiIntent.StreamUpdated(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE)),
        ).state
        val after = BotLiveReducer.reduce(live, BotLiveUiIntent.StreamUpdated(AgUiStreamSignal.GenUiAmbiguous)).state
        assertEquals(live, after)
    }
}
