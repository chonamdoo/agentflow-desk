package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

@Immutable
data class ChannelCapabilityDescriptor(
    val id: String,
    val canReceive: Boolean,
    val canDraft: Boolean,
    val canSendAfterApproval: Boolean,
    val supportsSmtp: Boolean,
    val readOnlyMode: Boolean,
    val requiresDesktopSetup: Boolean,
    val supportsAutoIngest: Boolean,
)

@Immutable
data class McpConnectionsCapabilities(
    val scopeModes: ImmutableList<String> = persistentListOf(),
    val desktopOnlyInstall: Boolean = true,
)

@Immutable
data class ExternalBotCatalogEntry(
    val id: String,
    val status: String,
)

@Immutable
data class ExternalBotsCapabilities(
    val pairingSupported: Boolean = false,
    val optInDefaultOff: Boolean = true,
    val fixedSecurityLocks: ImmutableList<String> = persistentListOf(),
    val oneClickRevoke: Boolean = false,
    val catalog: ImmutableList<ExternalBotCatalogEntry> = persistentListOf(),
)

@Immutable
data class ConnectionsCapabilities(
    val channels: ImmutableList<ChannelCapabilityDescriptor> = persistentListOf(),
    val mcp: McpConnectionsCapabilities = McpConnectionsCapabilities(),
    val externalBots: ExternalBotsCapabilities = ExternalBotsCapabilities(),
) {
    fun channelForKind(kind: ExternalConnectorKind): ChannelCapabilityDescriptor? {
        val wireId = when (kind) {
            ExternalConnectorKind.IMAP_SMTP -> "imap"
            else -> kind.wire
        }
        return channels.firstOrNull { it.id == wireId }
    }

    fun channelById(id: String): ChannelCapabilityDescriptor? =
        channels.firstOrNull { it.id == id }
}
