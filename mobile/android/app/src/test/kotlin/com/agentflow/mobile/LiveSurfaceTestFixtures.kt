package com.agentflow.mobile

import com.agentflow.mobile.core.model.LiveCapabilityState
import com.agentflow.mobile.core.model.LiveSurfaceCapabilities

internal val ALL_LIVE_CAPABILITIES = LiveSurfaceCapabilities(
    surface = LiveCapabilityState.Available,
    android = LiveCapabilityState.Available,
    ios = LiveCapabilityState.Available,
    chrome = LiveCapabilityState.Available,
    remoteControl = LiveCapabilityState.Available,
)
