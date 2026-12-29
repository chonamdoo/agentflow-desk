package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable

@Serializable
data class ChannelCapabilitiesDto(
    val id: String,
    val canReceive: Boolean,
    val canDraft: Boolean,
    val canSendAfterApproval: Boolean,
    val supportsSmtp: Boolean,
    val readOnlyMode: Boolean,
    val requiresDesktopSetup: Boolean,
    val supportsAutoIngest: Boolean,
)

@Serializable
data class McpConnectionsCapabilitiesDto(
    val scopeModes: List<String>,
    val desktopOnlyInstall: Boolean,
)

@Serializable
data class ExternalBotCatalogEntryDto(
    val id: String,
    val status: String,
)

@Serializable
data class ExternalBotsCapabilitiesDto(
    val pairingSupported: Boolean,
    val optInDefaultOff: Boolean,
    val fixedSecurityLocks: List<String>,
    val oneClickRevoke: Boolean,
    val catalog: List<ExternalBotCatalogEntryDto>,
)

@Serializable
data class ConnectionsCapabilitiesResponseDto(
    val channels: List<ChannelCapabilitiesDto>,
    val mcp: McpConnectionsCapabilitiesDto,
    val externalBots: ExternalBotsCapabilitiesDto,
)
