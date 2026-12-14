package com.agentflow.mobile.notification

import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

data class DeviceRuntimeBinding(
    val hostId: String? = null,
    val deviceId: String? = null,
    val reachable: Boolean = true,
)

@Singleton
class ActiveDeviceIdentityStore @Inject constructor() {
    private val mutableState = MutableStateFlow(DeviceRuntimeBinding())
    val state: StateFlow<DeviceRuntimeBinding> = mutableState.asStateFlow()

    fun updateDeviceId(hostId: String, deviceId: String?) {
        val cleanDeviceId = deviceId?.trim()?.takeIf { it.isNotEmpty() }
        mutableState.update { current ->
            if (current.hostId == hostId) {
                current.copy(deviceId = cleanDeviceId ?: current.deviceId)
            } else {
                DeviceRuntimeBinding(
                    hostId = hostId,
                    deviceId = cleanDeviceId,
                    reachable = current.reachable,
                )
            }
        }
    }

    fun updateReachability(hostId: String, reachable: Boolean) {
        mutableState.update { current ->
            if (current.hostId == hostId) {
                current.copy(reachable = reachable)
            } else {
                DeviceRuntimeBinding(
                    hostId = hostId,
                    deviceId = null,
                    reachable = reachable,
                )
            }
        }
    }

    fun clear() {
        mutableState.value = DeviceRuntimeBinding()
    }

    fun deviceIdFor(hostId: String?): String? {
        if (hostId.isNullOrBlank()) return null
        val current = mutableState.value
        return if (current.hostId == hostId) current.deviceId else null
    }
}
