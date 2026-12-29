package com.agentflow.mobile.core.network.remote

const val REMOTE_ENCRYPTED_CAPABILITY_ID: String = "remote.encrypted"
const val REMOTE_CAPABILITIES_SCHEMA: Int = 1

enum class RemoteRelayLifecycleState {
    IDLE,
    CONNECTING,
    CONNECTED,
    DISCONNECTED,
}

enum class RemoteNetworkLifecycleKind {
    UNKNOWN,
    WIFI,
    CELLULAR,
    ETHERNET,
    ONLINE,
    OFFLINE,
}

data class RemoteLifecycleRequestToken(
    val hostId: String?,
    val connectionEpoch: Long,
    val permissionEpoch: Long,
    val revoked: Boolean,
)

enum class RemoteResponseRejectionReason {
    REVOKED,
    STALE_HOST,
    STALE_EPOCH,
    STALE_PERMISSION_EPOCH,
}

sealed interface RemoteResponseDisposition {
    data object Accept : RemoteResponseDisposition
    data class Discard(val reason: RemoteResponseRejectionReason) : RemoteResponseDisposition
}

data class RemoteReadRecoveryPlan(
    val hostId: String?,
    val connectionEpoch: Long,
    val permissionEpoch: Long,
    val wsFromSeq: Long,
    val agUiLastEventId: String?,
    val computerLastEventId: String?,
    val requiresResync: Boolean,
)

data class RemoteDisconnectLifecycleOutcome(
    val relayState: RemoteRelayLifecycleState,
    val connectionEpoch: Long,
    val readRecoveryPending: Boolean,
    val autoResendMutations: Int = 0,
    val calledAbort: Boolean = false,
    val calledHoldDisconnect: Boolean = false,
)

data class RemoteNetworkChangeLifecycleOutcome(
    val networkKind: RemoteNetworkLifecycleKind,
    val relayState: RemoteRelayLifecycleState,
    val treatedAsRevocation: Boolean = false,
    val treatedAsUserAbort: Boolean = false,
    val autoResendMutations: Int = 0,
)

data class RemoteRevocationLifecycleOutcome(
    val revoked: Boolean = true,
    val connectionEpoch: Long,
    val permissionEpoch: Long,
    val clearedReadState: Boolean = true,
    val clearedMutations: Boolean = true,
    val autoResendMutations: Int = 0,
)

enum class RemoteBackgroundReturnReason {
    REVOKED,
    RECOVERY_PENDING,
    RELAY_NOT_CONNECTED,
    CONNECTED,
}

data class RemoteBackgroundReturnOutcome(
    val shouldRecoverReads: Boolean,
    val readPlan: RemoteReadRecoveryPlan?,
    val autoResendMutations: Int = 0,
    val reason: RemoteBackgroundReturnReason,
)

object RemoteContinuityAvailabilityGate {
    fun isCapabilityAvailable(
        schema: Int?,
        itemState: String?,
    ): Boolean = schema == REMOTE_CAPABILITIES_SCHEMA && itemState == "available"

    fun isExposureAllowed(
        optInEnabled: Boolean,
        capabilitiesSchema: Int?,
        capabilityState: String?,
        requiredVerificationPassed: Boolean,
    ): Boolean = optInEnabled &&
        requiredVerificationPassed &&
        isCapabilityAvailable(schema = capabilitiesSchema, itemState = capabilityState)
}

interface RemoteContinuityLifecycleListener {
    fun onHostSwitched(nextHostId: String?) {}
    fun onRelayConnected(hostId: String?) {}
    fun onReadCursor(hostId: String?, wsSeq: Long) {}
    fun onResyncCursorReset(hostId: String?, wsSeq: Long) {}
    fun onRelayDisconnected(hostId: String?) {}
    fun onNetworkChanged(kind: RemoteNetworkLifecycleKind) {}
    fun onPermissionRevoked(hostId: String?) {}
    fun onBackgroundReturn() {}
}
