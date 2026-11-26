package com.agentflow.mobile.core.model

/** One paired phone as the host lists it. `lastSeenEpochMs` is 0 when the host did not send a readable time. */
data class PairedDevice(
    val id: String,
    val label: String,
    val scope: String,
    val lastSeenEpochMs: Long,
    val isCurrent: Boolean,
    /** True when the host holds this device's biometric signing key. Only the host can say so. */
    val biometricKeyRegistered: Boolean = false,
)

data class DeviceOverview(
    val devices: List<PairedDevice>,
    val apnsEnabled: Boolean,
    val fcmEnabled: Boolean,
)
