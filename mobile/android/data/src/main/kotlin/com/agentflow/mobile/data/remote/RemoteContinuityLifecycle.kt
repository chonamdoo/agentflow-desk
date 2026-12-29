package com.agentflow.mobile.data.remote

import com.agentflow.mobile.core.network.remote.RemoteBackgroundReturnOutcome
import com.agentflow.mobile.core.network.remote.RemoteBackgroundReturnReason
import com.agentflow.mobile.core.network.remote.RemoteContinuityAvailabilityGate
import com.agentflow.mobile.core.network.remote.RemoteContinuityLifecycleListener
import com.agentflow.mobile.core.network.remote.RemoteDisconnectLifecycleOutcome
import com.agentflow.mobile.core.network.remote.RemoteLifecycleRequestToken
import com.agentflow.mobile.core.network.remote.RemoteNetworkChangeLifecycleOutcome
import com.agentflow.mobile.core.network.remote.RemoteNetworkLifecycleKind
import com.agentflow.mobile.core.network.remote.RemoteReadRecoveryPlan
import com.agentflow.mobile.core.network.remote.RemoteRelayLifecycleState
import com.agentflow.mobile.core.network.remote.RemoteResponseDisposition
import com.agentflow.mobile.core.network.remote.RemoteResponseRejectionReason
import com.agentflow.mobile.core.network.remote.RemoteRevocationLifecycleOutcome
import java.util.ArrayDeque

enum class RemoteMutationRejectionReason {
    REVOKED,
    STALE_HOST,
    STALE_EPOCH,
    STALE_PERMISSION_EPOCH,
    READ_NOT_MUTATION,
    DUPLICATE_IN_FLIGHT,
    DUPLICATE_SETTLED,
}

data class RemoteMutationRegistrationResult(
    val accepted: Boolean,
    val mutationKey: String? = null,
    val rejection: RemoteMutationRejectionReason? = null,
    val autoRetryAllowed: Boolean = false,
    val idempotencyContractExists: Boolean = false,
    val zeroRttForbidden: Boolean = true,
)

data class RemoteContinuityLifecycleSnapshot(
    val hostId: String?,
    val connectionEpoch: Long,
    val permissionEpoch: Long,
    val optInEnabled: Boolean,
    val serverCapabilityAvailable: Boolean,
    val requiredVerificationPassed: Boolean,
    val encryptedRemoteExposed: Boolean,
    val revoked: Boolean,
    val relayState: RemoteRelayLifecycleState,
    val networkKind: RemoteNetworkLifecycleKind,
    val readRecoveryPending: Boolean,
    val lastWsSeq: Long,
    val lastAgUiEventId: String?,
    val lastComputerEventId: String?,
    val inFlightMutationCount: Int,
    val unknownOutcomeMutationCount: Int,
    val settledMutationCount: Int,
)

class RemoteContinuityLifecycle(
    val adapter: RemoteContinuityAdapter = RemoteContinuityAdapter(isEncryptedRemoteEnabled = false),
    initialHostId: String? = null,
    initialHostBaseUrl: String? = null,
    initialOptInEnabled: Boolean = false,
    initialRequiredVerificationPassed: Boolean = false,
    private val clockMs: () -> Long = { System.currentTimeMillis() },
) : RemoteContinuityLifecycleListener {

    private val lock = Any()
    private var hostId: String? = initialHostId
    private var hostBaseUrl: String? = initialHostBaseUrl?.trim()?.trimEnd('/')
    private var optInEnabled: Boolean = initialOptInEnabled
    private var serverCapabilityAvailable: Boolean = false
    private var requiredVerificationPassed: Boolean = initialRequiredVerificationPassed
    private var connectionEpoch: Long = 0L
    private var permissionEpoch: Long = 0L
    private var revoked: Boolean = false
    private var relayState: RemoteRelayLifecycleState = RemoteRelayLifecycleState.IDLE
    private var networkKind: RemoteNetworkLifecycleKind = RemoteNetworkLifecycleKind.UNKNOWN
    private var readRecoveryPending: Boolean = false
    private data class InFlightMutationEntry(
        val operation: RemoteOperationKind,
        val connectionEpoch: Long,
    )

    private var lastWsSeq: Long = 0L
    private var lastAgUiEventId: String? = null
    private var lastComputerEventId: String? = null
    private var nextMutationNonce: Long = 1L
    private val inFlightMutations = LinkedHashMap<String, InFlightMutationEntry>()
    private val unknownOutcomeMutations = HashSet<String>()
    private val settledMutations = HashSet<String>()
    private val settledOrder = ArrayDeque<String>()

    val isEncryptedRemoteExposed: Boolean
        get() = synchronized(lock) { canExposeLocked() }

    fun updateAvailability(
        optInEnabled: Boolean? = null,
        capabilitiesSchema: Int? = null,
        capabilityState: String? = null,
        updateCapability: Boolean = false,
        requiredVerificationPassed: Boolean? = null,
    ): Boolean = synchronized(lock) {
        if (revoked) {
            this.optInEnabled = false
            this.serverCapabilityAvailable = false
            this.requiredVerificationPassed = false
            return@synchronized false
        }
        if (optInEnabled != null) {
            this.optInEnabled = optInEnabled
        }
        if (updateCapability) {
            this.serverCapabilityAvailable = RemoteContinuityAvailabilityGate.isCapabilityAvailable(
                schema = capabilitiesSchema,
                itemState = capabilityState,
            )
        }
        if (requiredVerificationPassed != null) {
            this.requiredVerificationPassed = requiredVerificationPassed
        }
        canExposeLocked()
    }

    fun captureRequestToken(): RemoteLifecycleRequestToken = synchronized(lock) {
        RemoteLifecycleRequestToken(
            hostId = hostId,
            connectionEpoch = connectionEpoch,
            permissionEpoch = permissionEpoch,
            revoked = revoked,
        )
    }

    fun shouldAcceptResponse(token: RemoteLifecycleRequestToken): RemoteResponseDisposition =
        synchronized(lock) { acceptDispositionLocked(token) }

    override fun onHostSwitched(nextHostId: String?) {
        switchHost(nextHostId)
    }

    fun switchHost(
        nextHostId: String?,
        nowMs: Long = clockMs(),
    ): RemoteContinuityLifecycleSnapshot {
        val notifyAdapter = synchronized(lock) {
            if (nextHostId == hostId) {
                return@synchronized null
            }
            val shouldNotify = adapter.isEncryptedRemoteEnabled && adapter.trustState != DeviceTrustState.REVOKED
            hostId = nextHostId
            hostBaseUrl = null
            connectionEpoch += 1L
            serverCapabilityAvailable = false
            requiredVerificationPassed = false
            relayState = RemoteRelayLifecycleState.IDLE
            readRecoveryPending = false
            resetReadCursorsLocked()
            clearMutationTrackingLocked()
            shouldNotify
        }
        if (notifyAdapter == true) {
            adapter.disconnect(RemoteDisconnectReason.TRANSPORT_LOST, nowMs = nowMs)
        }
        return snapshot()
    }

    override fun onRelayConnected(hostId: String?) {
        synchronized(lock) {
            if (revoked) return
            if (!matchesHostKeyLocked(hostId)) return
            relayState = RemoteRelayLifecycleState.CONNECTED
            readRecoveryPending = false
        }
    }

    override fun onReadCursor(hostId: String?, wsSeq: Long) {
        synchronized(lock) {
            if (revoked) return
            if (!matchesHostKeyLocked(hostId)) return
            if (wsSeq > lastWsSeq) {
                lastWsSeq = wsSeq
            }
        }
    }

    override fun onResyncCursorReset(hostId: String?, wsSeq: Long) {
        synchronized(lock) {
            if (revoked || wsSeq < 0L) return
            if (!matchesHostKeyLocked(hostId)) return
            lastWsSeq = wsSeq
        }
    }

    override fun onRelayDisconnected(hostId: String?) {
        val matches = synchronized(lock) { matchesHostKeyLocked(hostId) }
        if (!matches) return
        disconnectRelay()
    }

    fun disconnectRelay(nowMs: Long = clockMs()): RemoteDisconnectLifecycleOutcome {
        val (outcome, notifyAdapter) = synchronized(lock) {
            val droppedEpoch = connectionEpoch
            connectionEpoch += 1L
            relayState = RemoteRelayLifecycleState.DISCONNECTED
            readRecoveryPending = !revoked
            val staleKeys = inFlightMutations
                .filterValues { it.connectionEpoch <= droppedEpoch }
                .keys
                .toList()
            for (key in staleKeys) {
                inFlightMutations.remove(key)
                unknownOutcomeMutations.add(key)
            }
            val shouldNotify = adapter.isEncryptedRemoteEnabled && adapter.trustState != DeviceTrustState.REVOKED
            RemoteDisconnectLifecycleOutcome(
                relayState = relayState,
                connectionEpoch = connectionEpoch,
                readRecoveryPending = readRecoveryPending,
                autoResendMutations = 0,
                calledAbort = false,
                calledHoldDisconnect = false,
            ) to shouldNotify
        }
        if (notifyAdapter) {
            adapter.disconnect(RemoteDisconnectReason.TRANSPORT_LOST, nowMs = nowMs)
        }
        return outcome
    }

    override fun onNetworkChanged(kind: RemoteNetworkLifecycleKind) {
        notifyNetworkChanged(kind)
    }

    fun notifyNetworkChanged(kind: RemoteNetworkLifecycleKind): RemoteNetworkChangeLifecycleOutcome {
        val (outcome, shouldResetLanDwell) = synchronized(lock) {
            networkKind = kind
            val reset = adapter.isEncryptedRemoteEnabled &&
                adapter.trustState != DeviceTrustState.REVOKED &&
                (kind == RemoteNetworkLifecycleKind.OFFLINE || kind == RemoteNetworkLifecycleKind.CELLULAR)
            RemoteNetworkChangeLifecycleOutcome(
                networkKind = networkKind,
                relayState = relayState,
                treatedAsRevocation = false,
                treatedAsUserAbort = false,
                autoResendMutations = 0,
            ) to reset
        }
        if (shouldResetLanDwell) {
            adapter.routeController.resetLanDwell()
        }
        return outcome
    }

    override fun onPermissionRevoked(hostId: String?) {
        val matches = synchronized(lock) { matchesHostKeyLocked(hostId) }
        if (!matches) return
        revokePermission()
    }

    fun revokePermission(nowMs: Long = clockMs()): RemoteRevocationLifecycleOutcome {
        val outcome = synchronized(lock) {
            revoked = true
            connectionEpoch += 1L
            permissionEpoch += 1L
            optInEnabled = false
            serverCapabilityAvailable = false
            requiredVerificationPassed = false
            relayState = RemoteRelayLifecycleState.DISCONNECTED
            readRecoveryPending = false
            resetReadCursorsLocked()
            clearMutationTrackingLocked()
            RemoteRevocationLifecycleOutcome(
                revoked = true,
                connectionEpoch = connectionEpoch,
                permissionEpoch = permissionEpoch,
                clearedReadState = true,
                clearedMutations = true,
                autoResendMutations = 0,
            )
        }
        if (adapter.trustState != DeviceTrustState.REVOKED) {
            adapter.disconnect(RemoteDisconnectReason.DEVICE_REVOKED, nowMs = nowMs)
        }
        return outcome
    }

    override fun onBackgroundReturn() {
        handleBackgroundReturn()
    }

    fun handleBackgroundReturn(): RemoteBackgroundReturnOutcome = synchronized(lock) {
        if (revoked) {
            return@synchronized RemoteBackgroundReturnOutcome(
                shouldRecoverReads = false,
                readPlan = null,
                autoResendMutations = 0,
                reason = RemoteBackgroundReturnReason.REVOKED,
            )
        }
        if (readRecoveryPending) {
            return@synchronized RemoteBackgroundReturnOutcome(
                shouldRecoverReads = true,
                readPlan = buildReadRecoveryPlanLocked(),
                autoResendMutations = 0,
                reason = RemoteBackgroundReturnReason.RECOVERY_PENDING,
            )
        }
        if (relayState != RemoteRelayLifecycleState.CONNECTED) {
            readRecoveryPending = true
            return@synchronized RemoteBackgroundReturnOutcome(
                shouldRecoverReads = true,
                readPlan = buildReadRecoveryPlanLocked(),
                autoResendMutations = 0,
                reason = RemoteBackgroundReturnReason.RELAY_NOT_CONNECTED,
            )
        }
        RemoteBackgroundReturnOutcome(
            shouldRecoverReads = false,
            readPlan = null,
            autoResendMutations = 0,
            reason = RemoteBackgroundReturnReason.CONNECTED,
        )
    }

    fun onUserAbort(nowMs: Long = clockMs()): Boolean {
        val allowed = synchronized(lock) {
            !revoked && adapter.isEncryptedRemoteEnabled && adapter.trustState != DeviceTrustState.REVOKED
        }
        if (!allowed) return false
        return adapter.disconnect(RemoteDisconnectReason.USER_ABORT, nowMs = nowMs).invokedAbort
    }

    fun recordReadCursor(
        wsSeq: Long? = null,
        agUiLastEventId: String? = null,
        computerLastEventId: String? = null,
        uiApplied: Boolean,
    ): Boolean = synchronized(lock) {
        if (revoked || !uiApplied) return@synchronized false
        if (wsSeq != null && wsSeq > lastWsSeq) {
            lastWsSeq = wsSeq
        }
        if (agUiLastEventId != null) {
            lastAgUiEventId = agUiLastEventId
        }
        if (computerLastEventId != null) {
            lastComputerEventId = computerLastEventId
        }
        true
    }

    fun resetReadCursorOnResync(wsSeq: Long): Boolean = synchronized(lock) {
        if (revoked || wsSeq < 0L) return@synchronized false
        lastWsSeq = wsSeq
        true
    }

    fun buildReadRecoveryPlan(): RemoteReadRecoveryPlan = synchronized(lock) {
        buildReadRecoveryPlanLocked()
    }

    fun registerMutation(
        operation: RemoteOperationKind,
        clientMessageId: String? = null,
        token: RemoteLifecycleRequestToken? = null,
        requestKey: String? = null,
    ): RemoteMutationRegistrationResult {
        val zeroRttForbidden = operation != RemoteOperationKind.READ
        val idempotencyContractExists = RemoteRetryPolicy.canAutoRetry(operation, clientMessageId)
        return synchronized(lock) {
            if (token != null) {
                val disposition = acceptDispositionLocked(token)
                if (disposition is RemoteResponseDisposition.Discard) {
                    return@synchronized RemoteMutationRegistrationResult(
                        accepted = false,
                        mutationKey = null,
                        rejection = mapRejection(disposition.reason),
                        autoRetryAllowed = false,
                        idempotencyContractExists = idempotencyContractExists,
                        zeroRttForbidden = zeroRttForbidden,
                    )
                }
            } else if (revoked) {
                return@synchronized RemoteMutationRegistrationResult(
                    accepted = false,
                    mutationKey = null,
                    rejection = RemoteMutationRejectionReason.REVOKED,
                    autoRetryAllowed = false,
                    idempotencyContractExists = idempotencyContractExists,
                    zeroRttForbidden = zeroRttForbidden,
                )
            }
            if (operation == RemoteOperationKind.READ) {
                return@synchronized RemoteMutationRegistrationResult(
                    accepted = false,
                    mutationKey = null,
                    rejection = RemoteMutationRejectionReason.READ_NOT_MUTATION,
                    autoRetryAllowed = false,
                    idempotencyContractExists = true,
                    zeroRttForbidden = false,
                )
            }
            val key = mutationKeyLocked(operation, clientMessageId, requestKey)
            if (inFlightMutations.containsKey(key)) {
                return@synchronized RemoteMutationRegistrationResult(
                    accepted = false,
                    mutationKey = key,
                    rejection = RemoteMutationRejectionReason.DUPLICATE_IN_FLIGHT,
                    autoRetryAllowed = false,
                    idempotencyContractExists = idempotencyContractExists,
                    zeroRttForbidden = zeroRttForbidden,
                )
            }
            if (idempotencyContractExists && settledMutations.contains(key)) {
                return@synchronized RemoteMutationRegistrationResult(
                    accepted = false,
                    mutationKey = key,
                    rejection = RemoteMutationRejectionReason.DUPLICATE_SETTLED,
                    autoRetryAllowed = false,
                    idempotencyContractExists = idempotencyContractExists,
                    zeroRttForbidden = zeroRttForbidden,
                )
            }
            unknownOutcomeMutations.remove(key)
            inFlightMutations[key] = InFlightMutationEntry(
                operation = operation,
                connectionEpoch = token?.connectionEpoch ?: connectionEpoch,
            )
            RemoteMutationRegistrationResult(
                accepted = true,
                mutationKey = key,
                rejection = null,
                autoRetryAllowed = false,
                idempotencyContractExists = idempotencyContractExists,
                zeroRttForbidden = zeroRttForbidden,
            )
        }
    }

    fun settleMutation(
        operation: RemoteOperationKind,
        clientMessageId: String? = null,
        token: RemoteLifecycleRequestToken? = null,
        mutationKeyOverride: String? = null,
    ): Boolean = synchronized(lock) {
        if (token != null && acceptDispositionLocked(token) !is RemoteResponseDisposition.Accept) {
            return@synchronized false
        }
        if (revoked) return@synchronized false
        val key = if (!mutationKeyOverride.isNullOrEmpty()) {
            mutationKeyOverride
        } else {
            existingOrIdempotentKeyLocked(operation, clientMessageId)
        }
        val removed = inFlightMutations.remove(key) != null
        unknownOutcomeMutations.remove(key)
        if (RemoteRetryPolicy.canAutoRetry(operation, clientMessageId) && settledMutations.add(key)) {
            settledOrder.addLast(key)
            if (settledOrder.size > MAX_SETTLED_MUTATIONS) {
                val oldest = settledOrder.removeFirst()
                settledMutations.remove(oldest)
            }
        }
        removed
    }

    fun releaseInFlightMutation(mutationKey: String?): Boolean {
        if (mutationKey.isNullOrEmpty()) return false
        return synchronized(lock) {
            inFlightMutations.remove(mutationKey) != null
        }
    }

    fun snapshot(): RemoteContinuityLifecycleSnapshot = synchronized(lock) {
        RemoteContinuityLifecycleSnapshot(
            hostId = hostId,
            connectionEpoch = connectionEpoch,
            permissionEpoch = permissionEpoch,
            optInEnabled = optInEnabled,
            serverCapabilityAvailable = serverCapabilityAvailable,
            requiredVerificationPassed = requiredVerificationPassed,
            encryptedRemoteExposed = canExposeLocked(),
            revoked = revoked,
            relayState = relayState,
            networkKind = networkKind,
            readRecoveryPending = readRecoveryPending,
            lastWsSeq = lastWsSeq,
            lastAgUiEventId = lastAgUiEventId,
            lastComputerEventId = lastComputerEventId,
            inFlightMutationCount = inFlightMutations.size,
            unknownOutcomeMutationCount = unknownOutcomeMutations.size,
            settledMutationCount = settledMutations.size,
        )
    }

    private fun canExposeLocked(): Boolean =
        !revoked && optInEnabled && serverCapabilityAvailable && requiredVerificationPassed

    private fun matchesHostKeyLocked(candidate: String?): Boolean {
        if (candidate == null) return true
        if (hostId == null && hostBaseUrl == null) return true
        val normalized = candidate.trim().trimEnd('/')
        return normalized == hostId || (hostBaseUrl != null && normalized == hostBaseUrl)
    }

    private fun acceptDispositionLocked(token: RemoteLifecycleRequestToken): RemoteResponseDisposition {
        if (revoked || token.revoked) {
            return RemoteResponseDisposition.Discard(RemoteResponseRejectionReason.REVOKED)
        }
        if (token.hostId != hostId) {
            return RemoteResponseDisposition.Discard(RemoteResponseRejectionReason.STALE_HOST)
        }
        if (token.connectionEpoch != connectionEpoch) {
            return RemoteResponseDisposition.Discard(RemoteResponseRejectionReason.STALE_EPOCH)
        }
        if (token.permissionEpoch != permissionEpoch) {
            return RemoteResponseDisposition.Discard(RemoteResponseRejectionReason.STALE_PERMISSION_EPOCH)
        }
        return RemoteResponseDisposition.Accept
    }

    private fun buildReadRecoveryPlanLocked(): RemoteReadRecoveryPlan = RemoteReadRecoveryPlan(
        hostId = hostId,
        connectionEpoch = connectionEpoch,
        permissionEpoch = permissionEpoch,
        wsFromSeq = lastWsSeq,
        agUiLastEventId = lastAgUiEventId,
        computerLastEventId = lastComputerEventId,
        requiresResync = readRecoveryPending,
    )

    private fun existingOrIdempotentKeyLocked(
        operation: RemoteOperationKind,
        clientMessageId: String?,
    ): String {
        val scope = hostId.orEmpty()
        val trimmed = clientMessageId?.trim().orEmpty()
        if (trimmed.isNotEmpty()) {
            return "$scope\u0000${operation.name}\u0000id:$trimmed"
        }
        return "$scope\u0000${operation.name}\u0000__op:${operation.name}"
    }

    private fun mutationKeyLocked(
        operation: RemoteOperationKind,
        clientMessageId: String?,
        requestKey: String?,
    ): String {
        val scope = hostId.orEmpty()
        val trimmed = clientMessageId?.trim().orEmpty()
        if (trimmed.isNotEmpty()) {
            return "$scope\u0000${operation.name}\u0000id:$trimmed"
        }
        val trimmedRequestKey = requestKey?.trim().orEmpty()
        if (trimmedRequestKey.isNotEmpty()) {
            return "$scope\u0000${operation.name}\u0000req:$trimmedRequestKey"
        }
        val nonce = nextMutationNonce++
        return "$scope\u0000${operation.name}\u0000call:$nonce"
    }

    private fun resetReadCursorsLocked() {
        lastWsSeq = 0L
        lastAgUiEventId = null
        lastComputerEventId = null
    }

    private fun clearMutationTrackingLocked() {
        inFlightMutations.clear()
        unknownOutcomeMutations.clear()
        settledMutations.clear()
        settledOrder.clear()
    }

    private fun mapRejection(reason: RemoteResponseRejectionReason): RemoteMutationRejectionReason =
        when (reason) {
            RemoteResponseRejectionReason.REVOKED -> RemoteMutationRejectionReason.REVOKED
            RemoteResponseRejectionReason.STALE_HOST -> RemoteMutationRejectionReason.STALE_HOST
            RemoteResponseRejectionReason.STALE_EPOCH -> RemoteMutationRejectionReason.STALE_EPOCH
            RemoteResponseRejectionReason.STALE_PERMISSION_EPOCH ->
                RemoteMutationRejectionReason.STALE_PERMISSION_EPOCH
        }

    companion object {
        private const val MAX_SETTLED_MUTATIONS = 512
    }
}
