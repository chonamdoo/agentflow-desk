package com.agentflow.mobile

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow

internal class InMemoryHostRepository(
    initial: List<HostProfile>,
    private val token: String = "tok",
) : HostConnectionRepository {
    override val profiles = MutableStateFlow(initial)
    override val activeProfile = MutableStateFlow(initial.firstOrNull { it.isActive })
    override val vpnState = MutableStateFlow(VpnTransportState())
    val switched = mutableListOf<String>()
    val removed = mutableListOf<String>()
    var gate: CompletableDeferred<Unit>? = null

    override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = error("Unexpected save")

    override suspend fun switchActiveHost(profileId: String): HostProfile? {
        switched += profileId
        gate?.await()
        val target = profiles.value.firstOrNull { it.id == profileId } ?: return null
        profiles.value = profiles.value.map { it.copy(isActive = it.id == profileId) }
        activeProfile.value = target.copy(isActive = true)
        return activeProfile.value
    }

    override suspend fun removeProfile(profileId: String) {
        removed += profileId
        gate?.await()
        profiles.value = profiles.value.filterNot { it.id == profileId }
        if (activeProfile.value?.id == profileId) activeProfile.value = profiles.value.firstOrNull()?.copy(isActive = true)
    }

    override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = error("Unexpected pair")
    override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
    override suspend fun activeBearerToken(): String? = token
    override suspend fun signOutActiveDevice() = Result.success(Unit)
    override suspend fun previewHost(baseUrl: String) = HostPreview()
}
