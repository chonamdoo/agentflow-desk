package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import java.time.Instant
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

internal data class SessionPinKey(
    val hostKey: String,
    val sessionId: String,
)

internal fun pinHostKey(host: HostProfile): String =
    "${host.id}|${host.baseUrl}|${host.pairedAtEpochMs}"

internal fun isPinEligible(session: ProjectSessionSummary): Boolean =
    !session.isArchived &&
        !session.isSideChat &&
        !session.role.equals("orchestrator", ignoreCase = true)

internal class SessionPinCoordinator(
    private val nowIso: () -> String = { Instant.now().toString() },
) {
    private class Entry(
        var generation: Long = 0L,
        var inFlightCount: Int = 0,
        var lastAuthoritativePinnedAt: String? = null,
        var lastJob: Job? = null,
    )

    private val lock = Any()
    private val entries = LinkedHashMap<SessionPinKey, Entry>()

    fun isInFlight(hostKey: String, sessionId: String): Boolean = synchronized(lock) {
        (entries[SessionPinKey(hostKey, sessionId)]?.inFlightCount ?: 0) > 0
    }

    fun shouldApplyRealtimePin(
        hostKey: String,
        sessionId: String,
        currentPinnedAt: String?,
        incomingPinnedAt: String?,
    ): Boolean {
        val incoming = normalizePin(incomingPinnedAt)
        val current = normalizePin(currentPinnedAt)
        return synchronized(lock) {
            val entry = entries[SessionPinKey(hostKey, sessionId)]
            if (entry != null && entry.inFlightCount > 0) {
                false
            } else {
                incoming != current
            }
        }
    }

    fun shouldRefreshForArchiveTransition(
        currentArchived: Boolean?,
        incomingArchivedAt: String?,
    ): Boolean {
        if (currentArchived == null) return false
        return currentArchived != !incomingArchivedAt.isNullOrBlank()
    }

    fun toggle(
        scope: CoroutineScope,
        hostKey: String,
        target: ProjectSessionSummary,
        pinned: Boolean,
        isCurrentHost: () -> Boolean,
        request: suspend (Boolean) -> Result<String?>,
        onApplyPin: (String?) -> Unit,
        onRefresh: () -> Unit,
        onFailureMessage: suspend () -> Unit,
    ): Job? {
        if (!isPinEligible(target) || !isCurrentHost()) return null
        val key = SessionPinKey(hostKey, target.sessionId)
        val (gen, previousJob) = synchronized(lock) {
            val entry = entries.getOrPut(key) {
                Entry(lastAuthoritativePinnedAt = normalizePin(target.pinnedAt))
            }
            if (entry.inFlightCount == 0) {
                entry.lastAuthoritativePinnedAt = normalizePin(target.pinnedAt)
            }
            val nextGen = entry.generation + 1L
            entry.generation = nextGen
            entry.inFlightCount += 1
            nextGen to entry.lastJob
        }
        onApplyPin(if (pinned) normalizePin(nowIso()) else null)
        val job = scope.launch {
            try {
                previousJob?.join()
                val result = request(pinned)
                var applyAction: (() -> Unit)? = null
                var shouldRefresh = false
                var shouldShowFailure = false
                synchronized(lock) {
                    val entry = entries[key]
                    val isLatest = entry != null && entry.generation == gen
                    result.onSuccess { serverPinnedAt ->
                        val normalized = normalizePin(serverPinnedAt)
                        if (entry != null) {
                            entry.lastAuthoritativePinnedAt = normalized
                        }
                        if (isLatest && isCurrentHost()) {
                            applyAction = { onApplyPin(normalized) }
                            shouldRefresh = true
                        }
                    }.onFailure {
                        if (isLatest && isCurrentHost()) {
                            val rollback = entry?.lastAuthoritativePinnedAt
                            applyAction = { onApplyPin(rollback) }
                            shouldShowFailure = true
                        }
                    }
                }
                applyAction?.invoke()
                if (shouldRefresh) onRefresh()
                if (shouldShowFailure) onFailureMessage()
            } finally {
                synchronized(lock) {
                    val entry = entries[key]
                    if (entry != null) {
                        entry.inFlightCount = (entry.inFlightCount - 1).coerceAtLeast(0)
                        if (entry.inFlightCount == 0) {
                            entries.remove(key)
                        }
                    }
                }
            }
        }
        synchronized(lock) {
            entries[key]?.let { entry ->
                if (entry.generation == gen) {
                    entry.lastJob = job
                }
            }
        }
        return job
    }

    private fun normalizePin(raw: String?): String? =
        raw?.trim()?.takeIf { it.isNotEmpty() }
}
