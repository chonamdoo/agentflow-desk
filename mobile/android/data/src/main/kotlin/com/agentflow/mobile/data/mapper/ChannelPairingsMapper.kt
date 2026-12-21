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

object ChannelPairingsMapper {
    private val activePairedStatuses = setOf("", "active", "connected", "paired", "confirmed")

    fun map(dto: ChannelPairingsResponseDto): ChannelPairingsOverview {
        val pendingKeys = HashSet<String>()
        val pendingItems = ArrayList<ChannelPairingItem>()

        dto.pending.forEach { entry ->
            if (!isPendingStatus(entry.status)) return@forEach
            val keys = listOfNotNull(entry.pairingId, entry.id)
                .map { it.trim() }
                .filter { it.isNotEmpty() }
                .distinct()
            if (keys.any { it in pendingKeys }) return@forEach
            pendingKeys.addAll(keys)
            pendingItems += mapPending(entry)
        }

        val connectedKeys = HashSet<String>()
        val connectedItems = ArrayList<ChannelPairingItem>()

        dto.pairings.forEach { entry ->
            if (!entry.revokedAt.isNullOrBlank()) return@forEach
            val normalizedStatus = entry.status?.trim()?.lowercase(Locale.ROOT).orEmpty()
            if (normalizedStatus == "pending") {
                val dedupKey = entry.id?.trim()?.takeIf { it.isNotEmpty() }
                if (dedupKey != null && !pendingKeys.add(dedupKey)) return@forEach
                pendingItems += mapPaired(entry, pending = true)
                return@forEach
            }
            if (normalizedStatus !in activePairedStatuses) return@forEach
            val dedupKey = entry.id?.trim()?.takeIf { it.isNotEmpty() }
            if (dedupKey != null && !connectedKeys.add(dedupKey)) return@forEach
            connectedItems += mapPaired(entry, pending = false)
        }

        return ChannelPairingsOverview(
            pending = pendingItems,
            connected = connectedItems,
        )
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
