package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto

object SideChatCapabilityMapper {
    const val CAPABILITY = "sessions.side_chat"

    fun isAvailable(capabilities: CapabilitiesSnapshotDto?): Boolean =
        capabilities?.takeIf { it.schema == 1 }?.items?.get(CAPABILITY)?.state == "available"
}
