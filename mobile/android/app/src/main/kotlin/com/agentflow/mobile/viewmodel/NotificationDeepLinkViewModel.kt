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
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@HiltViewModel
class NotificationDeepLinkViewModel @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val sessionExpiry: SessionExpiry,
) : ViewModel() {

    private val mutableMachine = MutableStateFlow(NotificationDeepLinkMachineState())
    val machineState: StateFlow<NotificationDeepLinkMachineState> = mutableMachine.asStateFlow()

    private var activeDeviceIdOverride: String? = null
    private var reachableOverride: Boolean = true

    init {
        viewModelScope.launch {
            combine(
                hostRepository.activeProfile,
                sessionExpiry.epochs,
            ) { host, _ ->
                buildHostContext(host)
            }.collect { hostContext ->
                mutableMachine.update { current ->
                    NotificationDeepLinkGateReducer.onHostOrSessionChanged(current, hostContext)
                }
            }
        }
    }

    fun updateRuntimeBinding(
        deviceId: String? = activeDeviceIdOverride,
        reachable: Boolean = reachableOverride,
    ) {
        activeDeviceIdOverride = deviceId
        reachableOverride = reachable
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
        val ctx = currentHostContext()
        mutableMachine.update { current ->
            NotificationDeepLinkGateReducer.receive(current, request, ctx)
        }
    }

    fun onBiometricResult(
        succeeded: Boolean,
        biometricAvailable: Boolean,
    ) {
        val ctx = currentHostContext()
        mutableMachine.update { current ->
            NotificationDeepLinkGateReducer.onBiometricResult(
                current = current,
                succeeded = succeeded,
                biometricAvailable = biometricAvailable,
                hostContext = ctx,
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
        is NotificationDeepLinkGateState.LockedPendingAuth -> gate.request
        is NotificationDeepLinkGateState.Blocked -> if (gate.canRetryAuth) gate.request else null
        is NotificationDeepLinkGateState.ReadyToRoute -> gate.request
        NotificationDeepLinkGateState.Idle -> null
    }

    private fun currentHostContext(): NotificationHostContext =
        buildHostContext(hostRepository.activeProfile.value)

    private fun buildHostContext(host: HostProfile?): NotificationHostContext = NotificationHostContext(
        activeHostId = host?.id,
        activeEnvironmentId = host?.environmentId,
        activeDeviceId = activeDeviceIdOverride,
        activeScope = host?.scope ?: MobileScope.MOBILE_READONLY.wire,
        sessionEpoch = host?.pairedAtEpochMs ?: 0L,
        authExpired = host != null && sessionExpiry.isExpired(host),
        reachable = reachableOverride,
    )
}
