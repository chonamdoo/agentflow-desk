package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import java.time.Instant
import kotlinx.collections.immutable.toImmutableList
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

internal fun applyPinOverridesToSnapshot(
    snapshot: DeskSnapshot,
    overrides: Map<String, String?>,
): DeskSnapshot {
    if (overrides.isEmpty()) return snapshot
    val updatedProjects = snapshot.projects.map { project ->
        if (project.sessions.none { it.sessionId in overrides }) {
            project
        } else {
            project.copy(
                sessions = project.sessions.map { session ->
                    if (session.sessionId in overrides) {
                        val overridePin = overrides[session.sessionId]?.trim()?.takeIf { it.isNotEmpty() }
                        session.copy(pinnedAt = if (session.isArchived) null else overridePin)
                    } else {
                        session
                    }
                }.toImmutableList(),
            )
        }
    }
    val updatedProjectless = if (snapshot.projectlessSessions.none { it.sessionId in overrides }) {
        snapshot.projectlessSessions
    } else {
        snapshot.projectlessSessions.map { session ->
            if (session.sessionId in overrides) {
                val overridePin = overrides[session.sessionId]?.trim()?.takeIf { it.isNotEmpty() }
                session.copy(pinnedAt = if (session.isArchived) null else overridePin)
            } else {
                session
            }
        }
    }
    return snapshot.copy(
        projects = updatedProjects,
        projectlessSessions = updatedProjectless,
    )
}

internal class SessionPinCoordinator(
    private val nowIso: () -> String = { Instant.now().toString() },
) {
    private class Entry(
        var generation: Long = 0L,
        var inFlightCount: Int = 0,
        var lastAuthoritativePinnedAt: String? = null,
        var activePinnedAt: String? = null,
        var lastJob: Job? = null,
    )

    private val lock = Any()
    private val entries = LinkedHashMap<SessionPinKey, Entry>()

    fun isInFlight(hostKey: String, sessionId: String): Boolean = synchronized(lock) {
        (entries[SessionPinKey(hostKey, sessionId)]?.inFlightCount ?: 0) > 0
    }

    fun activePinOverrides(hostKey: String): Map<String, String?> = synchronized(lock) {
        val result = LinkedHashMap<String, String?>()
        for ((key, entry) in entries) {
            if (key.hostKey == hostKey && entry.inFlightCount > 0) {
                result[key.sessionId] = entry.activePinnedAt
            }
        }
        result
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
        hasArchivedField: Boolean,
    ): Boolean {
        if (!hasArchivedField) return false
        val incomingArchived = !incomingArchivedAt.isNullOrBlank()
        if (currentArchived == null) return !incomingArchived
        return currentArchived != incomingArchived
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
        val optimisticPinnedAt = if (pinned) normalizePin(nowIso()) else null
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
            entry.activePinnedAt = optimisticPinnedAt
            nextGen to entry.lastJob
        }
        onApplyPin(optimisticPinnedAt)
        val job = scope.launch {
            var shouldRefresh = false
            var shouldShowFailure = false
            try {
                previousJob?.join()
                val result = request(pinned)
                var applyAction: (() -> Unit)? = null
                synchronized(lock) {
                    val entry = entries[key]
                    val isLatest = entry != null && entry.generation == gen
                    result.onSuccess { serverPinnedAt ->
                        val normalized = normalizePin(serverPinnedAt)
                        if (entry != null) {
                            entry.lastAuthoritativePinnedAt = normalized
                            if (isLatest) {
                                entry.activePinnedAt = normalized
                            }
                        }
                        if (isLatest && isCurrentHost()) {
                            applyAction = { onApplyPin(normalized) }
                            shouldRefresh = true
                        }
                    }.onFailure {
                        if (isLatest && isCurrentHost()) {
                            val rollback = entry?.lastAuthoritativePinnedAt
                            entry?.activePinnedAt = rollback
                            applyAction = { onApplyPin(rollback) }
                            shouldShowFailure = true
                        }
                    }
                }
                applyAction?.invoke()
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
            if (shouldRefresh) onRefresh()
            if (shouldShowFailure) onFailureMessage()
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
