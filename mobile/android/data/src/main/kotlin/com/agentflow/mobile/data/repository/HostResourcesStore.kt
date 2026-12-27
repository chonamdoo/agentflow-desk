package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.HostLocalServerDto
import com.agentflow.mobile.core.network.dto.HostResourcesChangedEvent
import com.agentflow.mobile.core.network.dto.HostResourcesSnapshotDto
import com.agentflow.mobile.core.network.dto.HostStatusDto
import com.agentflow.mobile.core.network.dto.TaggedHostReconnectEvent
import com.agentflow.mobile.core.network.dto.TaggedHostResourcesEvent
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.time.OffsetDateTime
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

data class HostResourcesStoreState(
    val hostId: String? = null,
    val baseUrl: String? = null,
    val pairedAtEpochMs: Long = 0L,
    val hostResources: HostResourcesSnapshotDto? = null,
    val servers: List<HostLocalServerDto> = emptyList(),
    val serversLoaded: Boolean = false,
)

@Singleton
class HostResourcesStore @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val realtimeClient: DeskRealtimeClient,
    private val registry: ActiveHostRegistry,
) {
    private val mutableState = MutableStateFlow(HostResourcesStoreState())
    val state: StateFlow<HostResourcesStoreState> = mutableState.asStateFlow()

    val activeProfile: StateFlow<HostProfile?>
        get() = hostRepository.activeProfile

    fun realtimeEvents(): Flow<TaggedHostResourcesEvent> = realtimeClient.hostResourcesEvents()

    fun reconnectedEvents(): Flow<TaggedHostReconnectEvent> = realtimeClient.hostReconnectedEvents()

    fun matchesActiveHost(baseUrl: String, binding: HostBinding?): Boolean {
        val active = hostRepository.activeProfile.value ?: return false
        val normalizedActive = active.baseUrl.trim().trimEnd('/')
        if (baseUrl != normalizedActive) return false
        val activeBinding = registry.snapshot()?.binding
        if (binding != null && activeBinding != null && binding != activeBinding) {
            return false
        }
        return true
    }

    suspend fun refresh(): Result<HostStatusDto> = runSuspendCatching {
        val requested = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        val response = api.getHostStatus()
        if (response.code() == 401) {
            if (matchesProfile(hostRepository.activeProfile.value, requested)) {
                clear()
            }
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw IllegalStateException("호스트 상태 조회 실패 (HTTP ${response.code()})")
        }
        if (matchesProfile(hostRepository.activeProfile.value, requested)) {
            applyHttpStatus(requested, body)
        }
        body
    }

    fun applyHttpStatus(
        profile: HostProfile,
        status: HostStatusDto,
    ) {
        mutableState.update { prev ->
            val sameHost = prev.hostId == profile.id &&
                prev.baseUrl == profile.baseUrl &&
                prev.pairedAtEpochMs == profile.pairedAtEpochMs
            if (sameHost && !shouldAcceptSnapshot(prev.hostResources?.sampledAt, status.hostResources?.sampledAt)) {
                return@update prev
            }
            val baseServers = if (sameHost) prev.servers else emptyList()
            val baseLoaded = if (sameHost) prev.serversLoaded else false
            val baseResources = if (sameHost) prev.hostResources else null
            HostResourcesStoreState(
                hostId = profile.id,
                baseUrl = profile.baseUrl,
                pairedAtEpochMs = profile.pairedAtEpochMs,
                hostResources = status.hostResources ?: baseResources,
                servers = status.servers ?: baseServers,
                serversLoaded = status.servers != null || baseLoaded,
            )
        }
    }

    fun applyTaggedEvent(tagged: TaggedHostResourcesEvent): Boolean {
        if (!matchesActiveHost(tagged.baseUrl, tagged.binding)) return false
        val active = hostRepository.activeProfile.value ?: return false
        applyEvent(active, tagged.event)
        return true
    }

    fun applyEvent(
        profile: HostProfile,
        event: HostResourcesChangedEvent,
    ) {
        mutableState.update { prev ->
            val sameHost = prev.hostId == profile.id &&
                prev.baseUrl == profile.baseUrl &&
                prev.pairedAtEpochMs == profile.pairedAtEpochMs
            if (sameHost && !shouldAcceptSnapshot(prev.hostResources?.sampledAt, event.hostResources.sampledAt)) {
                return@update prev
            }
            val baseServers = if (sameHost) prev.servers else emptyList()
            val baseLoaded = if (sameHost) prev.serversLoaded else false
            HostResourcesStoreState(
                hostId = profile.id,
                baseUrl = profile.baseUrl,
                pairedAtEpochMs = profile.pairedAtEpochMs,
                hostResources = event.hostResources,
                servers = event.servers ?: baseServers,
                serversLoaded = event.servers != null || baseLoaded,
            )
        }
    }

    fun syncActiveHost(profile: HostProfile?) {
        if (profile == null) {
            clear()
            return
        }
        mutableState.update { prev ->
            if (prev.hostId == profile.id &&
                prev.baseUrl == profile.baseUrl &&
                prev.pairedAtEpochMs == profile.pairedAtEpochMs
            ) {
                prev
            } else {
                HostResourcesStoreState(
                    hostId = profile.id,
                    baseUrl = profile.baseUrl,
                    pairedAtEpochMs = profile.pairedAtEpochMs,
                )
            }
        }
    }

    fun clear() {
        mutableState.value = HostResourcesStoreState()
    }

    private fun matchesProfile(current: HostProfile?, requested: HostProfile): Boolean =
        current != null &&
            current.id == requested.id &&
            current.baseUrl == requested.baseUrl &&
            current.pairedAtEpochMs == requested.pairedAtEpochMs

    internal companion object {
        fun shouldAcceptSnapshot(
            existingSampledAt: String?,
            incomingSampledAt: String?,
        ): Boolean {
            if (existingSampledAt.isNullOrBlank() || incomingSampledAt.isNullOrBlank()) {
                return true
            }
            val existing = runCatching { OffsetDateTime.parse(existingSampledAt.trim()).toInstant() }.getOrNull()
                ?: return true
            val incoming = runCatching { OffsetDateTime.parse(incomingSampledAt.trim()).toInstant() }.getOrNull()
                ?: return true
            return !incoming.isBefore(existing)
        }
    }
}
