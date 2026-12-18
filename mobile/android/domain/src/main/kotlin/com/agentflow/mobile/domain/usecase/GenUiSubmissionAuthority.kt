package com.agentflow.mobile.domain.usecase

import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.HostSessionKey
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

@Immutable
data class GenUiThread(val host: HostSessionKey?, val botId: String)

@Immutable
data class GenUiHold(
    val isThreadHeld: Boolean = false,
    val heldBlockIds: Set<String> = emptySet(),
    val recoveredBlockIds: Set<String> = emptySet(),
    val needsRead: Boolean = false,
    val invalidatedAt: Long = 0L,
) {
    val isActive: Boolean get() = isThreadHeld || heldBlockIds.isNotEmpty()

    fun covers(blockId: String): Boolean =
        blockId in heldBlockIds || (isThreadHeld && blockId !in recoveredBlockIds)
}

class GenUiReadTicket internal constructor(internal val thread: GenUiThread, internal val startedAt: Long)

data class GenUiReadReport(
    val openBlockIds: Set<String>?,
    val unverifiedBlockIds: Set<String> = emptySet(),
    val damagedBlockIds: Set<String> = emptySet(),
    val hasUnknownDamage: Boolean = false,
)

enum class GenUiSubmitOutcome { SETTLED, REFUSED, UNKNOWN }

data class GenUiHoldRecord(
    val isThreadHeld: Boolean = false,
    val heldBlockIds: Set<String> = emptySet(),
    val submittedBlockIds: Set<String> = emptySet(),
)

interface GenUiHoldArchive {
    fun load(thread: GenUiThread): GenUiHoldRecord?

    fun save(thread: GenUiThread, record: GenUiHoldRecord?)
}

class GenUiSubmissionAuthority(private val archive: GenUiHoldArchive? = null) {
    private val mutableHolds = MutableStateFlow<Map<GenUiThread, GenUiHold>>(emptyMap())
    val holds: StateFlow<Map<GenUiThread, GenUiHold>> = mutableHolds.asStateFlow()

    private val records = mutableMapOf<GenUiThread, GenUiHoldRecord>()
    private val newestReads = mutableMapOf<GenUiThread, Long>()
    private val inFlight = mutableMapOf<GenUiThread, Set<String>>()
    private val submitted = mutableMapOf<GenUiThread, Set<String>>()
    private var clock = 0L

    @Synchronized
    fun hold(thread: GenUiThread): GenUiHold {
        if (thread !in records) restore(thread)
        return holds.value[thread] ?: GenUiHold()
    }

    @Synchronized
    fun holdThread(thread: GenUiThread) =
        invalidate(thread) { it.copy(isThreadHeld = true, recoveredBlockIds = emptySet()) }

    @Synchronized
    fun holdBlock(thread: GenUiThread, blockId: String) = invalidate(thread) {
        it.copy(heldBlockIds = it.heldBlockIds + blockId, recoveredBlockIds = it.recoveredBlockIds - blockId)
    }

    @Synchronized
    fun beginRead(thread: GenUiThread): GenUiReadTicket {
        clock += 1
        newestReads[thread] = clock
        return GenUiReadTicket(thread, clock)
    }

    fun completeRead(ticket: GenUiReadTicket, openBlockIds: Set<String>): Boolean =
        completeRead(ticket, GenUiReadReport(openBlockIds))

    @Synchronized
    fun completeRead(ticket: GenUiReadTicket, report: GenUiReadReport): Boolean {
        val thread = ticket.thread
        val hold = hold(thread)
        if (newestReads[thread] != ticket.startedAt || ticket.startedAt <= hold.invalidatedAt) return false
        val isAccepted = report.openBlockIds != null || !hold.needsRead
        val unverified: Set<String> = if (isAccepted) report.unverifiedBlockIds else emptySet()
        val locked = report.damagedBlockIds + unverified
        val confirmed = report.openBlockIds.orEmpty() - locked - inFlight[thread].orEmpty() - submitted[thread].orEmpty()
        val recovered: Set<String> = when {
            report.hasUnknownDamage -> emptySet()
            hold.isThreadHeld && report.openBlockIds != null -> confirmed
            else -> hold.recoveredBlockIds - locked + (hold.heldBlockIds intersect confirmed)
        }
        store(
            thread,
            hold.copy(
                isThreadHeld = hold.isThreadHeld || report.hasUnknownDamage,
                heldBlockIds = hold.heldBlockIds - confirmed + locked,
                recoveredBlockIds = recovered,
                needsRead = !isAccepted,
            ),
        )
        return isAccepted
    }

    @Synchronized
    fun isSubmitted(thread: GenUiThread, blockId: String): Boolean {
        hold(thread)
        return blockId in submitted[thread].orEmpty()
    }

    @Synchronized
    fun beginSubmit(thread: GenUiThread, blockId: String): Boolean {
        val sending = inFlight[thread].orEmpty()
        if (hold(thread).covers(blockId) || isSubmitted(thread, blockId) || blockId in sending) return false
        inFlight[thread] = sending + blockId
        persist(thread)
        return true
    }

    @Synchronized
    fun endSubmit(thread: GenUiThread, blockId: String, outcome: GenUiSubmitOutcome = GenUiSubmitOutcome.REFUSED) {
        inFlight[thread] = inFlight[thread].orEmpty() - blockId
        if (outcome == GenUiSubmitOutcome.SETTLED) submitted[thread] = submitted[thread].orEmpty() + blockId
        val hold = hold(thread)
        if (outcome == GenUiSubmitOutcome.UNKNOWN || hold.isThreadHeld || hold.covers(blockId)) {
            holdBlock(thread, blockId)
        } else {
            persist(thread)
        }
    }

    private fun invalidate(thread: GenUiThread, change: (GenUiHold) -> GenUiHold) {
        clock += 1
        store(thread, change(hold(thread)).copy(needsRead = true, invalidatedAt = clock))
    }

    private fun store(thread: GenUiThread, hold: GenUiHold) {
        mutableHolds.value += thread to hold
        persist(thread)
    }

    private fun restore(thread: GenUiThread) {
        val record = archive?.load(thread) ?: GenUiHoldRecord()
        records[thread] = record
        if (record == GenUiHoldRecord()) return
        submitted[thread] = record.submittedBlockIds
        mutableHolds.value += thread to GenUiHold(
            isThreadHeld = record.isThreadHeld,
            heldBlockIds = record.heldBlockIds,
            needsRead = record.isThreadHeld || record.heldBlockIds.isNotEmpty(),
        )
    }

    private fun persist(thread: GenUiThread) {
        val hold = hold(thread)
        val recovered: Set<String> = if (hold.isThreadHeld) emptySet() else hold.recoveredBlockIds
        val record = GenUiHoldRecord(
            isThreadHeld = hold.isThreadHeld,
            heldBlockIds = hold.heldBlockIds + recovered + inFlight[thread].orEmpty() - submitted[thread].orEmpty(),
            submittedBlockIds = submitted[thread].orEmpty(),
        )
        if (records.put(thread, record) != record) archive?.save(thread, record.takeUnless { it == GenUiHoldRecord() })
    }
}
