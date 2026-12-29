package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ChannelCapabilityDescriptor
import com.agentflow.mobile.core.model.ConnectionsCapabilities
import com.agentflow.mobile.core.model.ExternalBotCatalogEntry
import com.agentflow.mobile.core.model.ExternalBotsCapabilities
import com.agentflow.mobile.core.model.McpConnectionsCapabilities
import com.agentflow.mobile.core.network.dto.ConnectionsCapabilitiesResponseDto
import java.util.Locale
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.SerializationException

object ConnectionsCapabilitiesMapper {
    fun map(dto: ConnectionsCapabilitiesResponseDto): ConnectionsCapabilities {
        val seenIds = HashSet<String>()
        val channels = dto.channels.map { entry ->
            val id = entry.id.trim().lowercase(Locale.ROOT)
            if (id.isEmpty()) {
                throw SerializationException("Channel capability id must not be blank")
            }
            if (!seenIds.add(id)) {
                throw SerializationException("Duplicate channel capability id: $id")
            }
            ChannelCapabilityDescriptor(
                id = id,
                canReceive = entry.canReceive,
                canDraft = entry.canDraft,
                canSendAfterApproval = entry.canSendAfterApproval,
                supportsSmtp = entry.supportsSmtp,
                readOnlyMode = entry.readOnlyMode,
                requiresDesktopSetup = entry.requiresDesktopSetup,
                supportsAutoIngest = entry.supportsAutoIngest,
            )
        }.toImmutableList()

        val scopeModes = dto.mcp.scopeModes
            .map { it.trim().lowercase(Locale.ROOT) }
            .filter { it.isNotEmpty() }
            .distinct()
            .toImmutableList()

        val fixedSecurityLocks = dto.externalBots.fixedSecurityLocks
            .map { it.trim().lowercase(Locale.ROOT) }
            .filter { it.isNotEmpty() }
            .distinct()
            .toImmutableList()

        val seenCatalogIds = HashSet<String>()
        val catalog = dto.externalBots.catalog.map { item ->
            val id = item.id.trim().lowercase(Locale.ROOT)
            val status = item.status.trim().lowercase(Locale.ROOT)
            if (id.isEmpty() || status.isEmpty()) {
                throw SerializationException("External bot catalog entry must include id and status")
            }
            if (!seenCatalogIds.add(id)) {
                throw SerializationException("Duplicate external bot catalog id: $id")
            }
            ExternalBotCatalogEntry(id = id, status = status)
        }.toImmutableList()

        return ConnectionsCapabilities(
            channels = channels,
            mcp = McpConnectionsCapabilities(
                scopeModes = scopeModes,
                desktopOnlyInstall = dto.mcp.desktopOnlyInstall,
            ),
            externalBots = ExternalBotsCapabilities(
                pairingSupported = dto.externalBots.pairingSupported,
                optInDefaultOff = dto.externalBots.optInDefaultOff,
                fixedSecurityLocks = fixedSecurityLocks,
                oneClickRevoke = dto.externalBots.oneClickRevoke,
                catalog = catalog,
            ),
        )
    }
}
