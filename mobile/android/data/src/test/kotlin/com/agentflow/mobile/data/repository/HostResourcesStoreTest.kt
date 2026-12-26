package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.dto.HostLocalServerDto
import com.agentflow.mobile.core.network.dto.HostResourcesChangedEvent
import com.agentflow.mobile.core.network.dto.HostResourcesSnapshotDto
import com.agentflow.mobile.core.network.dto.HostStatusDto
import com.agentflow.mobile.core.network.dto.TaggedHostResourcesEvent
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class HostResourcesStoreTest {
    private val hostA = HostProfile(
        id = "host-a",
        displayName = "Host A",
        baseUrl = "https://host-a.example.ts.net",
        scope = "mobile:standard",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 1_000L,
    )
    private val hostB = HostProfile(
        id = "host-b",
        displayName = "Host B",
        baseUrl = "https://host-b.example.ts.net",
        scope = "mobile:standard",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 2_000L,
    )

    private val server5173 = HostLocalServerDto(
        port = 5173,
        host = "localhost",
        url = "http://localhost:5173",
        label = "web",
        source = "project",
        projectId = "proj-1",
    )
    private val server5174 = HostLocalServerDto(
        port = 5174,
        host = "localhost",
        url = "http://localhost:5174",
        label = "admin",
        source = "project",
        projectId = "proj-1",
    )

    private fun fakeHosts(initial: HostProfile? = hostA): Pair<MutableStateFlow<HostProfile?>, HostConnectionRepository> {
        val activeFlow = MutableStateFlow(initial)
        val repo = object : HostConnectionRepository {
            override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOfNotNull(initial))
            override val activeProfile: StateFlow<HostProfile?> = activeFlow
            override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = error("unused")
            override suspend fun switchActiveHost(profileId: String): HostProfile? = error("unused")
            override suspend fun removeProfile(profileId: String) = error("unused")
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> = error("unused")
            override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult = error("unused")
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun signOutActiveDevice(): Result<Unit> = error("unused")
            override suspend fun previewHost(baseUrl: String): HostPreview = error("unused")
        }
        return activeFlow to repo
    }

    @Test
    fun omittedServersKeepPreviousListAndEmptyArrayClearsIt() {
        val (_, hosts) = fakeHosts(hostA)
        val registry = ActiveHostRegistry().apply {
            update(hostA.baseUrl, "tok", hostA.id, hostA.pairedAtEpochMs)
        }
        val store = HostResourcesStore(hosts, StubApiService(), DeskRealtimeClient(OkHttpClient()), registry)

        val snap1 = HostResourcesSnapshotDto(cpuCores = 8, pressureKind = "cpu", overloaded = true, sampledAt = "2026-12-26T00:00:00Z")
        store.applyEvent(hostA, HostResourcesChangedEvent(snap1, listOf(server5173), 1_000L))
        assertEquals(listOf(server5173), store.state.value.servers)
        assertTrue(store.state.value.serversLoaded)

        val snap2 = snap1.copy(pressureKind = "memory", overloaded = false, sampledAt = "2026-12-26T00:00:05Z")
        store.applyEvent(hostA, HostResourcesChangedEvent(snap2, null, 2_000L))
        assertEquals("memory", store.state.value.hostResources?.pressureKind)
        assertEquals(listOf(server5173), store.state.value.servers)
        assertTrue(store.state.value.serversLoaded)

        val snap3 = snap1.copy(pressureKind = null, overloaded = false, sampledAt = "2026-12-26T00:00:10Z")
        store.applyEvent(hostA, HostResourcesChangedEvent(snap3, emptyList(), 3_000L))
        assertTrue(store.state.value.servers.isEmpty())
        assertTrue(store.state.value.serversLoaded)
    }

    @Test
    fun olderSampledAtDoesNotOverwriteNewerSnapshot() {
        val (_, hosts) = fakeHosts(hostA)
        val registry = ActiveHostRegistry().apply {
            update(hostA.baseUrl, "tok", hostA.id, hostA.pairedAtEpochMs)
        }
        val store = HostResourcesStore(hosts, StubApiService(), DeskRealtimeClient(OkHttpClient()), registry)

        val newerWs = HostResourcesSnapshotDto(
            cpuCores = 8,
            pressureKind = "memory",
            sampledAt = "2026-12-26T00:00:10Z",
        )
        store.applyEvent(hostA, HostResourcesChangedEvent(newerWs, listOf(server5174), 10_000L))

        val olderHttp = HostStatusDto(
            mode = "normal",
            hostResources = HostResourcesSnapshotDto(
                cpuCores = 8,
                pressureKind = "cpu",
                overloaded = true,
                sampledAt = "2026-12-26T00:00:05Z",
            ),
            servers = listOf(server5173),
        )
        store.applyHttpStatus(hostA, olderHttp)
        assertEquals("memory", store.state.value.hostResources?.pressureKind)
        assertEquals(listOf(server5174), store.state.value.servers)

        val newerHttp = olderHttp.copy(
            hostResources = olderHttp.hostResources?.copy(sampledAt = "2026-12-26T00:00:15Z", pressureKind = "disk"),
            servers = listOf(server5173),
        )
        store.applyHttpStatus(hostA, newerHttp)
        assertEquals("disk", store.state.value.hostResources?.pressureKind)
        assertEquals(listOf(server5173), store.state.value.servers)
    }

    @Test
    fun applyTaggedEventAndReconnectMatchRejectOtherHostAndStaleBinding() {
        val (_, hosts) = fakeHosts(hostA)
        val registry = ActiveHostRegistry()
        registry.update(hostA.baseUrl, "tok-1", hostA.id, hostA.pairedAtEpochMs)
        val staleBinding = registry.snapshot()!!.binding
        registry.update(hostA.baseUrl, "tok-2", hostA.id, hostA.pairedAtEpochMs + 10L)
        val currentBinding = registry.snapshot()!!.binding

        val store = HostResourcesStore(hosts, StubApiService(), DeskRealtimeClient(OkHttpClient()), registry)
        val snap = HostResourcesSnapshotDto(cpuCores = 4, pressureKind = "disk", diskLow = true, sampledAt = "2026-12-26T00:00:00Z")

        assertFalse(store.matchesActiveHost(hostB.baseUrl, null))
        assertFalse(store.matchesActiveHost(hostA.baseUrl, staleBinding))
        assertTrue(store.matchesActiveHost(hostA.baseUrl, currentBinding))

        assertFalse(
            store.applyTaggedEvent(
                TaggedHostResourcesEvent(
                    baseUrl = hostB.baseUrl,
                    binding = null,
                    event = HostResourcesChangedEvent(snap, listOf(server5173), 1_000L),
                ),
            ),
        )
        assertFalse(
            store.applyTaggedEvent(
                TaggedHostResourcesEvent(
                    baseUrl = hostA.baseUrl,
                    binding = staleBinding,
                    event = HostResourcesChangedEvent(snap, listOf(server5173), 1_000L),
                ),
            ),
        )
        assertNull(store.state.value.hostResources)

        assertTrue(
            store.applyTaggedEvent(
                TaggedHostResourcesEvent(
                    baseUrl = hostA.baseUrl,
                    binding = currentBinding,
                    event = HostResourcesChangedEvent(snap, listOf(server5173), 1_500L),
                ),
            ),
        )
        assertEquals("disk", store.state.value.hostResources?.pressureKind)
    }

    @Test
    fun hostSwitchAndUnauthorizedRefreshClearPreviousHostState() = runBlocking {
        val (activeFlow, hosts) = fakeHosts(hostA)
        val registry = ActiveHostRegistry().apply {
            update(hostA.baseUrl, "tok", hostA.id, hostA.pairedAtEpochMs)
        }
        var nextStatus: Response<HostStatusDto> = Response.success(
            HostStatusDto(
                mode = "normal",
                hostResources = HostResourcesSnapshotDto(cpuCores = 8, pressureKind = "cpu", overloaded = true),
                servers = listOf(server5173),
            ),
        )
        val api = object : StubApiService() {
            override suspend fun getHostStatus(): Response<HostStatusDto> = nextStatus
        }
        val store = HostResourcesStore(hosts, api, DeskRealtimeClient(OkHttpClient()), registry)

        assertTrue(store.refresh().isSuccess)
        assertEquals(listOf(server5173), store.state.value.servers)

        activeFlow.value = hostB
        store.syncActiveHost(hostB)
        assertNull(store.state.value.hostResources)
        assertTrue(store.state.value.servers.isEmpty())
        assertFalse(store.state.value.serversLoaded)

        store.applyEvent(hostB, HostResourcesChangedEvent(HostResourcesSnapshotDto(cpuCores = 8, pressureKind = "memory"), listOf(server5173), 6_000L))
        nextStatus = Response.error(401, """{"error":"unauthorized"}""".toResponseBody("application/json".toMediaType()))
        val unauthorizedResult = store.refresh()
        assertTrue(unauthorizedResult.exceptionOrNull() is UnauthorizedSessionException)
        assertNull(store.state.value.hostResources)
        assertTrue(store.state.value.servers.isEmpty())
    }

    @Test
    fun shouldAcceptSnapshotParsesPositiveAndUtcOffsets() {
        assertFalse(
            HostResourcesStore.shouldAcceptSnapshot(
                existingSampledAt = "2026-12-26T09:00:05+09:00",
                incomingSampledAt = "2026-12-26T00:00:01+00:00",
            ),
        )
        assertTrue(
            HostResourcesStore.shouldAcceptSnapshot(
                existingSampledAt = "2026-12-26T00:00:01+00:00",
                incomingSampledAt = "2026-12-26T09:00:05+09:00",
            ),
        )
        assertTrue(
            HostResourcesStore.shouldAcceptSnapshot(
                existingSampledAt = "2026-12-26T00:00:05+00:00",
                incomingSampledAt = "2026-12-26T00:00:05Z",
            ),
        )
    }
}
