package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationDeepLinkGateReducer
import com.agentflow.mobile.core.model.NotificationDeepLinkGateState
import com.agentflow.mobile.core.model.NotificationDeepLinkMachineState
import com.agentflow.mobile.core.model.NotificationDeepLinkRequest
import com.agentflow.mobile.core.model.NotificationHostContext
import com.agentflow.mobile.domain.repository.DeviceRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.notification.ActiveDeviceIdentityStore
import com.agentflow.mobile.notification.DeviceRuntimeBinding
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@HiltViewModel
class NotificationDeepLinkViewModel internal constructor(
    private val hostRepository: HostConnectionRepository,
    private val sessionExpiry: SessionExpiry,
    private val deviceIdentityStore: ActiveDeviceIdentityStore,
    private val deviceRepository: DeviceRepository? = null,
    private val hydrationTimeoutMs: Long = DEFAULT_HYDRATION_TIMEOUT_MS,
) : ViewModel() {

    @Inject
    constructor(
        hostRepository: HostConnectionRepository,
        sessionExpiry: SessionExpiry,
        deviceIdentityStore: ActiveDeviceIdentityStore,
        deviceRepository: DeviceRepository,
    ) : this(
        hostRepository = hostRepository,
        sessionExpiry = sessionExpiry,
        deviceIdentityStore = deviceIdentityStore,
        deviceRepository = deviceRepository,
        hydrationTimeoutMs = DEFAULT_HYDRATION_TIMEOUT_MS,
    )

    private val mutableMachine = MutableStateFlow(NotificationDeepLinkMachineState())
    val machineState: StateFlow<NotificationDeepLinkMachineState> = mutableMachine.asStateFlow()

    private val mutableHostHydrated = MutableStateFlow(hostRepository.activeProfile.value != null)
    private val mutableDeviceLookupInFlightHostId = MutableStateFlow<String?>(null)
    private var attemptedDeviceLookupHostId: String? = null
    private var hydrationTimeoutJob: Job? = null
    private var deviceLookupJob: Job? = null
    private var deviceLookupSeq: Long = 0L

    init {
        viewModelScope.launch {
            combine(
                hostRepository.activeProfile,
                sessionExpiry.epochs,
                deviceIdentityStore.state,
                mutableHostHydrated,
                mutableDeviceLookupInFlightHostId,
            ) { host, _, _, _, _ ->
                host
            }.collect {
                val activeHost = hostRepository.activeProfile.value
                if (activeHost != null && !mutableHostHydrated.value) {
                    mutableHostHydrated.value = true
                    hydrationTimeoutJob?.cancel()
                }
                if (activeHost != null &&
                    deviceIdentityStore.deviceIdFor(activeHost.id) == null &&
                    deviceRepository != null &&
                    attemptedDeviceLookupHostId != activeHost.id
                ) {
                    attemptedDeviceLookupHostId = activeHost.id
                    refreshCurrentDeviceIdentity(activeHost.id)
                }
                val hostContext = currentHostContext()
                mutableMachine.update { current ->
                    if (shouldDeferForDeviceLookup(current.gate, activeHost, hostContext)) {
                        current
                    } else {
                        NotificationDeepLinkGateReducer.onHostOrSessionChanged(current, hostContext)
                    }
                }
            }
        }
        if (!mutableHostHydrated.value && hydrationTimeoutMs > 0L) {
            hydrationTimeoutJob = viewModelScope.launch {
                delay(hydrationTimeoutMs)
                markHostHydrationComplete()
            }
        }
    }

    fun markHostHydrationComplete() {
        if (!mutableHostHydrated.value) {
            mutableHostHydrated.value = true
        }
        val ctx = currentHostContext()
        mutableMachine.update { current ->
            NotificationDeepLinkGateReducer.onHostOrSessionChanged(current, ctx)
        }
    }

    fun updateRuntimeBinding(
        deviceId: String? = null,
        reachable: Boolean = true,
    ) {
        val hostId = hostRepository.activeProfile.value?.id
        if (hostId != null) {
            if (deviceId != null) {
                deviceIdentityStore.updateDeviceId(hostId, deviceId)
            }
            deviceIdentityStore.updateReachability(hostId, reachable)
        }
        val ctx = currentHostContext()
        mutableMachine.update { current ->
            NotificationDeepLinkGateReducer.onHostOrSessionChanged(current, ctx)
        }
    }

    fun restoreConsumedDeliveries(deliveryIds: Collection<String>) {
        if (deliveryIds.isEmpty()) return
        mutableMachine.update { current ->
            current.copy(consumedDeliveryIds = current.consumedDeliveryIds + deliveryIds)
        }
    }

    fun consumedDeliveryIds(): List<String> = mutableMachine.value.consumedDeliveryIds.toList()

    fun receiveRequest(request: NotificationDeepLinkRequest) {
        val activeHost = hostRepository.activeProfile.value
        val needsDeviceLookup = activeHost != null &&
            request.expectedDeviceId != null &&
            deviceIdentityStore.deviceIdFor(activeHost.id) == null &&
            deviceRepository != null
        if (needsDeviceLookup) {
            mutableMachine.update { current ->
                if (request.deliveryId in current.consumedDeliveryIds) {
                    NotificationDeepLinkGateReducer.receive(current, request, currentHostContext())
                } else {
                    current.copy(
                        gate = NotificationDeepLinkGateState.AwaitingHostHydration(request),
                        activeGrant = null,
                    )
                }
            }
            refreshCurrentDeviceIdentity(activeHost.id)
            return
        }
        val ctx = currentHostContext()
        mutableMachine.update { current ->
            NotificationDeepLinkGateReducer.receive(current, request, ctx)
        }
    }

    fun onBiometricResult(
        succeeded: Boolean,
        biometricAvailable: Boolean,
        expectedDeliveryId: String? = null,
        expectedAuthGeneration: Long? = null,
    ) {
        val ctx = currentHostContext()
        mutableMachine.update { current ->
            NotificationDeepLinkGateReducer.onBiometricResult(
                current = current,
                succeeded = succeeded,
                biometricAvailable = biometricAvailable,
                hostContext = ctx,
                expectedDeliveryId = expectedDeliveryId,
                expectedAuthGeneration = expectedAuthGeneration,
            )
        }
    }

    fun retryAuth() {
        val ctx = currentHostContext()
        mutableMachine.update { current ->
            NotificationDeepLinkGateReducer.onRetryAuth(current, ctx)
        }
    }

    fun onRouteConsumed(deliveryId: String) {
        mutableMachine.update { current ->
            NotificationDeepLinkGateReducer.onRouteConsumed(current, deliveryId)
        }
    }

    fun dismiss() {
        mutableMachine.update { current ->
            NotificationDeepLinkGateReducer.dismiss(current)
        }
    }

    fun onBackgroundOrScreenOff() {
        mutableMachine.update { current ->
            NotificationDeepLinkGateReducer.onScreenOffOrBackground(current)
        }
    }

    fun pendingRequestForSave(): NotificationDeepLinkRequest? = when (val gate = mutableMachine.value.gate) {
        is NotificationDeepLinkGateState.AwaitingHostHydration -> gate.request
        is NotificationDeepLinkGateState.LockedPendingAuth -> gate.request
        is NotificationDeepLinkGateState.Blocked -> if (gate.canRetryAuth) gate.request else null
        is NotificationDeepLinkGateState.ReadyToRoute -> gate.request
        NotificationDeepLinkGateState.Idle -> null
    }

    private fun shouldDeferForDeviceLookup(
        gate: NotificationDeepLinkGateState,
        activeHost: HostProfile?,
        hostContext: NotificationHostContext,
    ): Boolean {
        if (gate !is NotificationDeepLinkGateState.AwaitingHostHydration) return false
        if (gate.request.expectedDeviceId == null) return false
        if (activeHost == null || hostContext.activeDeviceId != null) return false
        return mutableDeviceLookupInFlightHostId.value == activeHost.id
    }

    private fun refreshCurrentDeviceIdentity(hostId: String) {
        val repo = deviceRepository ?: return
        if (deviceLookupJob?.isActive == true && mutableDeviceLookupInFlightHostId.value == hostId) {
            return
        }
        deviceLookupJob?.cancel()
        val token = ++deviceLookupSeq
        mutableDeviceLookupInFlightHostId.value = hostId
        deviceLookupJob = viewModelScope.launch {
            val selfJob = currentCoroutineContext()[Job]
            try {
                repo.load().onSuccess { overview ->
                    if (deviceLookupSeq != token || hostRepository.activeProfile.value?.id != hostId) {
                        return@onSuccess
                    }
                    val currentId = overview.devices.firstOrNull { it.isCurrent }?.id
                    deviceIdentityStore.updateDeviceId(hostId, currentId)
                    deviceIdentityStore.updateReachability(hostId, true)
                }
            } finally {
                if (deviceLookupSeq == token && deviceLookupJob === selfJob) {
                    if (mutableDeviceLookupInFlightHostId.value == hostId) {
                        mutableDeviceLookupInFlightHostId.value = null
                    }
                    val ctx = currentHostContext()
                    mutableMachine.update { current ->
                        if (current.gate is NotificationDeepLinkGateState.AwaitingHostHydration &&
                            !shouldDeferForDeviceLookup(current.gate, hostRepository.activeProfile.value, ctx)
                        ) {
                            NotificationDeepLinkGateReducer.onHostOrSessionChanged(current, ctx)
                        } else {
                            current
                        }
                    }
                }
            }
        }
    }

    private fun currentHostContext(): NotificationHostContext = buildHostContext(
        host = hostRepository.activeProfile.value,
        binding = deviceIdentityStore.state.value,
        hydrated = mutableHostHydrated.value || hostRepository.activeProfile.value != null,
    )

    private fun buildHostContext(
        host: HostProfile?,
        binding: DeviceRuntimeBinding,
        hydrated: Boolean,
    ): NotificationHostContext {
        val matchingBinding = host != null && binding.hostId == host.id
        return NotificationHostContext(
            activeHostId = host?.id,
            activeEnvironmentId = host?.environmentId,
            activeDeviceId = if (matchingBinding) binding.deviceId else null,
            activeScope = host?.scope ?: MobileScope.MOBILE_READONLY.wire,
            sessionEpoch = host?.pairedAtEpochMs ?: 0L,
            authExpired = host != null && sessionExpiry.isExpired(host),
            reachable = if (matchingBinding) binding.reachable else true,
            hostHydrated = hydrated,
        )
    }

    companion object {
        const val DEFAULT_HYDRATION_TIMEOUT_MS = 1_500L
    }
}
