package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.api.ChannelPairingsResponseDto
import com.agentflow.mobile.core.network.api.PairedChannelDto
import com.agentflow.mobile.core.network.api.PendingChannelPairingDto
import com.agentflow.mobile.domain.repository.ChannelPairingItem
import com.agentflow.mobile.domain.repository.ChannelPairingKind
import com.agentflow.mobile.domain.repository.ChannelPairingScope
import com.agentflow.mobile.domain.repository.ChannelPairingStatus
import com.agentflow.mobile.domain.repository.ChannelPairingsOverview
import java.time.Instant
import java.time.OffsetDateTime
import java.util.Locale
import kotlinx.serialization.SerializationException

object ChannelPairingsMapper {
    private val activePairedStatuses = setOf("", "active", "connected", "paired", "confirmed")

    private data class PendingCandidate(
        val keys: List<String>,
        val item: ChannelPairingItem,
    )

    fun map(dto: ChannelPairingsResponseDto): ChannelPairingsOverview {
        if (dto.pairings == null && dto.pending == null) {
            throw SerializationException("Channel pairings response missing recognized collections")
        }

        val pendingCandidates = ArrayList<PendingCandidate>()

        dto.pending.orEmpty().forEach { entry ->
            val keys = listOfNotNull(entry.pairingId, entry.id)
                .map { it.trim() }
                .filter { it.isNotEmpty() }
                .distinct()
            if (keys.isEmpty()) {
                throw SerializationException("Malformed pending channel pairing entry")
            }
            if (!isPendingStatus(entry.status)) return@forEach
            pendingCandidates += PendingCandidate(keys = keys, item = mapPending(entry))
        }

        val connectedKeys = HashSet<String>()
        val connectedItems = ArrayList<ChannelPairingItem>()

        dto.pairings.orEmpty().forEach { entry ->
            val dedupKey = entry.id?.trim()?.takeIf { it.isNotEmpty() }
                ?: throw SerializationException("Malformed paired channel entry")
            if (!entry.revokedAt.isNullOrBlank()) return@forEach
            val normalizedStatus = entry.status?.trim()?.lowercase(Locale.ROOT).orEmpty()
            if (normalizedStatus == "pending") {
                pendingCandidates += PendingCandidate(
                    keys = listOf(dedupKey),
                    item = mapPaired(entry, pending = true),
                )
                return@forEach
            }
            if (normalizedStatus !in activePairedStatuses) return@forEach
            if (!connectedKeys.add(dedupKey)) return@forEach
            connectedItems += mapPaired(entry, pending = false)
        }

        return ChannelPairingsOverview(
            pending = deduplicatePending(pendingCandidates),
            connected = connectedItems,
        )
    }

    private fun deduplicatePending(candidates: List<PendingCandidate>): List<ChannelPairingItem> {
        if (candidates.size <= 1) return candidates.map { it.item }

        val parents = HashMap<String, String>()

        fun find(key: String): String {
            var root = parents.getOrPut(key) { key }
            while (root != parents.getValue(root)) {
                root = parents.getValue(root)
            }
            var current = key
            while (current != root) {
                val next = parents.getValue(current)
                parents[current] = root
                current = next
            }
            return root
        }

        fun union(left: String, right: String) {
            val leftRoot = find(left)
            val rightRoot = find(right)
            if (leftRoot != rightRoot) {
                parents[rightRoot] = leftRoot
            }
        }

        candidates.forEach { candidate ->
            val anchor = candidate.keys.first()
            find(anchor)
            for (index in 1 until candidate.keys.size) {
                union(anchor, candidate.keys[index])
            }
        }

        val seenRoots = HashSet<String>()
        val items = ArrayList<ChannelPairingItem>(candidates.size)
        candidates.forEach { candidate ->
            if (seenRoots.add(find(candidate.keys.first()))) {
                items += candidate.item
            }
        }
        return items
    }

    private fun mapPending(entry: PendingChannelPairingDto): ChannelPairingItem = ChannelPairingItem(
        kind = mapProviderKind(entry.provider),
        status = ChannelPairingStatus.PENDING,
        scopes = mapScopes(entry.requestedScopes),
        allowedProjectCount = countAllowedProjects(entry.allowedProjects),
        expiresAtEpochMs = parseTimestampMs(entry.expiresAt),
    )

    private fun mapPaired(entry: PairedChannelDto, pending: Boolean): ChannelPairingItem = ChannelPairingItem(
        kind = mapProviderKind(entry.provider),
        status = when {
            pending -> ChannelPairingStatus.PENDING
            entry.isOwner -> ChannelPairingStatus.OWNER_CONNECTED
            else -> ChannelPairingStatus.CONNECTED
        },
        scopes = mapScopes(entry.scopes),
        allowedProjectCount = countAllowedProjects(entry.allowedProjects),
        expiresAtEpochMs = parseTimestampMs(entry.expiresAt),
    )

    internal fun mapProviderKind(raw: String?): ChannelPairingKind =
        when (raw?.trim()?.lowercase(Locale.ROOT).orEmpty()) {
            "telegram" -> ChannelPairingKind.TELEGRAM
            "slack" -> ChannelPairingKind.SLACK
            "discord" -> ChannelPairingKind.DISCORD
            "whatsapp" -> ChannelPairingKind.WHATSAPP
            "matrix" -> ChannelPairingKind.MATRIX
            "webhook" -> ChannelPairingKind.WEBHOOK
            else -> ChannelPairingKind.UNKNOWN
        }

    internal fun mapScopes(rawScopes: List<String>?): List<ChannelPairingScope> = rawScopes.orEmpty()
        .mapNotNull { raw ->
            val normalized = raw.trim().lowercase(Locale.ROOT)
            if (normalized.isEmpty()) return@mapNotNull null
            when (normalized) {
                "board:read" -> ChannelPairingScope.BOARD_READ
                "request:start" -> ChannelPairingScope.REQUEST_START
                "action:approve" -> ChannelPairingScope.ACTION_APPROVE
                "run:abort" -> ChannelPairingScope.RUN_ABORT
                else -> ChannelPairingScope.OTHER
            }
        }
        .distinct()

    internal fun countAllowedProjects(allowedProjects: List<String>?): Int = allowedProjects.orEmpty()
        .map { it.trim() }
        .filter { it.isNotEmpty() }
        .distinct()
        .size

    private fun parseTimestampMs(raw: String?): Long? {
        val trimmed = raw?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        return runCatching { Instant.parse(trimmed).toEpochMilli() }
            .recoverCatching { OffsetDateTime.parse(trimmed).toInstant().toEpochMilli() }
            .getOrNull()
    }

    private fun isPendingStatus(raw: String?): Boolean {
        val normalized = raw?.trim()?.lowercase(Locale.ROOT).orEmpty()
        return normalized.isEmpty() || normalized == "pending"
    }
}
