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

class GenUiSubmissionAuthority {
    private val mutableHolds = MutableStateFlow<Map<GenUiThread, GenUiHold>>(emptyMap())
    val holds: StateFlow<Map<GenUiThread, GenUiHold>> = mutableHolds.asStateFlow()

    private val newestReads = mutableMapOf<GenUiThread, Long>()
    private val inFlight = mutableSetOf<Pair<GenUiThread, String>>()
    private var clock = 0L

    fun hold(thread: GenUiThread): GenUiHold = holds.value[thread] ?: GenUiHold()

    @Synchronized
    fun holdThread(thread: GenUiThread) =
        invalidate(thread) { it.copy(isThreadHeld = true, recoveredBlockIds = emptySet()) }

    @Synchronized
    fun holdBlock(thread: GenUiThread, blockId: String) = invalidate(thread) {
        it.copy(heldBlockIds = it.heldBlockIds + blockId, recoveredBlockIds = it.recoveredBlockIds - blockId)
    }

    @Synchronized
    fun holdUnverified(thread: GenUiThread, blockIds: Set<String>) {
        if (blockIds.isEmpty()) return
        val hold = hold(thread)
        store(
            thread,
            hold.copy(heldBlockIds = hold.heldBlockIds + blockIds, recoveredBlockIds = hold.recoveredBlockIds - blockIds),
        )
    }

    @Synchronized
    fun beginRead(thread: GenUiThread): GenUiReadTicket {
        clock += 1
        newestReads[thread] = clock
        return GenUiReadTicket(thread, clock)
    }

    @Synchronized
    fun completeRead(ticket: GenUiReadTicket, openBlockIds: Set<String>): Boolean {
        val hold = hold(ticket.thread)
        if (!hold.isActive) return true
        if (newestReads[ticket.thread] != ticket.startedAt || ticket.startedAt <= hold.invalidatedAt) return false
        val recovered = openBlockIds.filterTo(mutableSetOf()) { (ticket.thread to it) !in inFlight }
        store(
            ticket.thread,
            hold.copy(
                heldBlockIds = hold.heldBlockIds - recovered,
                recoveredBlockIds = if (hold.isThreadHeld) recovered else emptySet(),
                needsRead = false,
            ),
        )
        return true
    }

    @Synchronized
    fun beginSubmit(thread: GenUiThread, blockId: String): Boolean =
        !hold(thread).covers(blockId) && inFlight.add(thread to blockId)

    @Synchronized
    fun endSubmit(thread: GenUiThread, blockId: String) {
        inFlight -= thread to blockId
        val hold = hold(thread)
        if (hold.isThreadHeld || hold.covers(blockId)) holdBlock(thread, blockId)
    }

    private fun invalidate(thread: GenUiThread, change: (GenUiHold) -> GenUiHold) {
        clock += 1
        store(thread, change(hold(thread)).copy(needsRead = true, invalidatedAt = clock))
    }

    private fun store(thread: GenUiThread, hold: GenUiHold) {
        mutableHolds.value += thread to hold
    }
}
