package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.LiveCapabilityState
import com.agentflow.mobile.core.model.LiveSurfaceCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceConstants
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto

object LiveSurfaceCapabilityMapper {
    fun map(capabilities: CapabilitiesSnapshotDto?): LiveSurfaceCapabilities {
        val items = capabilities?.takeIf { it.schema == 1 }?.items ?: return LiveSurfaceCapabilities()
        fun state(id: String): LiveCapabilityState {
            val entry = items[id] ?: return LiveCapabilityState.Missing
            return when (entry.state) {
                "available" -> LiveCapabilityState.Available
                "unavailable" -> LiveCapabilityState.Unavailable(entry.reason)
                else -> LiveCapabilityState.Missing
            }
        }
        return LiveSurfaceCapabilities(
            surface = state(LiveSurfaceConstants.CAPABILITY_SURFACE),
            android = state(LiveSurfaceConstants.CAPABILITY_ANDROID),
            ios = state(LiveSurfaceConstants.CAPABILITY_IOS),
            chrome = state(LiveSurfaceConstants.CAPABILITY_CHROME),
            remoteControl = state(LiveSurfaceConstants.CAPABILITY_REMOTE_CONTROL),
        )
    }
}
