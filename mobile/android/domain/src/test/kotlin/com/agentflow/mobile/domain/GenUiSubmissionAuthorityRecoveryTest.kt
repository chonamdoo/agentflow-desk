package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.HostSessionKey
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.usecase.GenUiHoldArchive
import com.agentflow.mobile.domain.usecase.GenUiHoldRecord
import com.agentflow.mobile.domain.usecase.GenUiReadReport
import com.agentflow.mobile.domain.usecase.GenUiSubmissionAuthority
import com.agentflow.mobile.domain.usecase.GenUiSubmitOutcome
import com.agentflow.mobile.domain.usecase.GenUiThread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiSubmissionAuthorityRecoveryTest {
    private class MemoryArchive : GenUiHoldArchive {
        val records = mutableMapOf<GenUiThread, GenUiHoldRecord>()

        override fun load(thread: GenUiThread): GenUiHoldRecord? = records[thread]

        override fun save(thread: GenUiThread, record: GenUiHoldRecord?) {
            if (record == null) records.remove(thread) else records[thread] = record
        }
    }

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
        val partial = GenUiReadReport(openBlockIds = setOf("x"), unverifiedBlockIds = setOf("y"))
        assertTrue(authority.completeRead(authority.beginRead(thread), partial))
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
    fun aSupersededReadChangesNothingAfterTheNewerOneClearedTheLastHold() {
        val late = authority.beginRead(thread)
        authority.holdBlock(thread, "x")
        assertTrue(read("x"))
        val settled = authority.hold(thread)
        assertFalse(settled.isActive)

        val stale = GenUiReadReport(
            openBlockIds = null,
            unverifiedBlockIds = setOf("x"),
            damagedBlockIds = setOf("y"),
            hasUnknownDamage = true,
        )
        assertFalse(authority.completeRead(late, stale))
        assertEquals(settled, authority.hold(thread))
    }

    @Test
    fun aSettledCardIsNeverSentAgainEvenWhenAReadStillListsItAsOpen() {
        for (isHeld in listOf(false, true)) {
            val at = thread("host-1", "bot-$isHeld")
            if (isHeld) {
                authority.holdThread(at)
                assertTrue(authority.completeRead(authority.beginRead(at), setOf("x", "y")))
            }
            assertTrue(authority.beginSubmit(at, "x"))
            authority.endSubmit(at, "x", GenUiSubmitOutcome.SETTLED)
            assertTrue(authority.isSubmitted(at, "x"))
            assertFalse(authority.beginSubmit(at, "x"))
            assertTrue(authority.completeRead(authority.beginRead(at), setOf("x", "y")))
            assertFalse(authority.beginSubmit(at, "x"))
            assertTrue(authority.beginSubmit(at, "y"))
            assertTrue(authority.beginSubmit(thread("host-2", "bot-$isHeld"), "x"))
        }
    }

    @Test
    fun anUnknownOutcomeLocksOnlyThatCardUntilAReadShowsItOpen() {
        assertTrue(authority.beginSubmit(thread, "x"))
        val meanwhile = authority.beginRead(thread)
        authority.endSubmit(thread, "x", GenUiSubmitOutcome.UNKNOWN)
        assertTrue(covers("x"))
        assertFalse(covers("y"))
        assertTrue(authority.hold(thread).needsRead)
        assertFalse(authority.completeRead(meanwhile, setOf("x")))
        assertFalse(authority.beginSubmit(thread, "x"))

        assertTrue(read("x"))
        assertTrue(authority.beginSubmit(thread, "x"))
        authority.endSubmit(thread, "x", GenUiSubmitOutcome.REFUSED)
        assertFalse(covers("x"))
    }

    @Test
    fun aDamagedListLocksWhatItNamesAndLiftsNothing() {
        val damaged = GenUiReadReport(openBlockIds = null, damagedBlockIds = setOf("x"))
        assertTrue(authority.completeRead(authority.beginRead(thread), damaged))
        assertTrue(covers("x"))
        assertFalse(covers("y"))

        authority.holdBlock(thread, "y")
        assertFalse(authority.completeRead(authority.beginRead(thread), damaged))
        assertTrue(covers("x") && covers("y"))
        assertTrue(authority.hold(thread).needsRead)

        assertTrue(read("x", "y"))
        assertFalse(authority.hold(thread).isActive)
        val unknown = GenUiReadReport(openBlockIds = null, hasUnknownDamage = true)
        assertTrue(authority.completeRead(authority.beginRead(thread), unknown))
        assertTrue(covers("x") && covers("z"))
    }

    @Test
    fun aRecoveredCardIsRememberedSoAnOldFrameCanLockItAgain() {
        authority.holdBlock(thread, "x")
        assertTrue(read("x", "y"))
        assertEquals(setOf("x"), authority.hold(thread).recoveredBlockIds)
        assertTrue(read("x", "y"))
        assertEquals(setOf("x"), authority.hold(thread).recoveredBlockIds)
        authority.holdBlock(thread, "x")
        assertEquals(emptySet<String>(), authority.hold(thread).recoveredBlockIds)
        assertTrue(covers("x"))
    }

    @Test
    fun holdsAndOutcomesSurviveARestartOnTheirOwnHostAndBot() {
        val archive = MemoryArchive()
        val first = GenUiSubmissionAuthority(archive)
        val damaged = thread("host-1", "bot-damaged")
        val sending = thread("host-1", "bot-sending")
        first.holdThread(damaged)
        first.holdBlock(thread, "x")
        assertTrue(first.beginSubmit(thread, "sent"))
        first.endSubmit(thread, "sent", GenUiSubmitOutcome.SETTLED)
        assertTrue(first.beginSubmit(sending, "cut"))

        val restarted = GenUiSubmissionAuthority(archive)
        assertTrue(restarted.hold(damaged).covers("any"))
        assertTrue(restarted.hold(damaged).needsRead)
        assertTrue(restarted.hold(thread).covers("x"))
        assertFalse(restarted.hold(thread).covers("y"))
        assertTrue(restarted.isSubmitted(thread, "sent"))
        assertFalse(restarted.beginSubmit(thread, "sent"))
        assertTrue(restarted.hold(sending).covers("cut"))
        for (other in listOf(thread("host-1", "bot-b"), thread("host-2", "bot-damaged"), thread("host-1", "bot-damaged", 2L))) {
            assertFalse(restarted.hold(other).isActive)
            assertTrue(restarted.beginSubmit(other, "x"))
        }

        assertTrue(restarted.completeRead(restarted.beginRead(damaged), setOf("any")))
        assertTrue(restarted.beginSubmit(damaged, "any"))
        assertTrue(restarted.completeRead(restarted.beginRead(sending), setOf("cut")))
        assertTrue(restarted.beginSubmit(sending, "cut"))
    }

    @Test
    fun aHealthyThreadLeavesNothingInTheArchive() {
        val archive = MemoryArchive()
        val healthy = GenUiSubmissionAuthority(archive)
        assertTrue(healthy.completeRead(healthy.beginRead(thread), setOf("x")))
        assertTrue(healthy.beginSubmit(thread, "x"))
        healthy.endSubmit(thread, "x", GenUiSubmitOutcome.REFUSED)
        assertEquals(emptyMap<GenUiThread, GenUiHoldRecord>(), archive.records)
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
