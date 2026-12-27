package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.BotsListResponseDto
import com.agentflow.mobile.core.network.dto.BotsStatusDto
import com.agentflow.mobile.core.network.dto.RoomsResponseDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class SnapshotCoalescing3309Test {

    private class SwitchableHostRepo(initial: HostProfile, private var token: String?) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOf(initial))
        override val activeProfile = MutableStateFlow<HostProfile?>(initial)
        override val vpnState = MutableStateFlow(VpnTransportState())

        fun activate(profile: HostProfile, newToken: String?) {
            token = newToken
            profiles.value = listOf(profile)
            activeProfile.value = profile
        }

        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
            activate(profile, bearerToken)
        }

        override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(activeProfile.value!!)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String? = token
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String): HostPreview = HostPreview()
    }

    @Test
    fun concurrentSnapshotCallsCoalesceToSingleHttpRequest() = runTest {
        val host = HostProfile(
            id = "host-a",
            displayName = "a.tail.ts.net",
            baseUrl = "https://a.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
            pairedAtEpochMs = 1_000L,
        )
        val hosts = SwitchableHostRepo(host, "tok_a")
        val snapshotCalls = AtomicInteger(0)
        val started = CompletableDeferred<Unit>()
        val gate = CompletableDeferred<Unit>()
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                snapshotCalls.incrementAndGet()
                started.complete(Unit)
                gate.await()
                return Response.success(SnapshotResponseDto(serverVersion = "v-coalesced", generatedAt = "t1"))
            }

            override suspend fun getBots(): Response<BotsListResponseDto> = Response.success(BotsListResponseDto())
            override suspend fun getBotApprovals(): Response<BotApprovalsResponseDto> =
                Response.success(BotApprovalsResponseDto(approvals = emptyList()))
            override suspend fun getBotsStatus(): Response<BotsStatusDto> = Response.success(BotsStatusDto())
            override suspend fun getRooms(): Response<RoomsResponseDto> = Response.success(RoomsResponseDto())
        }
        val repo = DeskSnapshotRepositoryImpl(hosts, api, ApprovalFeedStateStore(), ApprovalDispatchLedger())

        val jobs = List(5) { async { repo.fetchSnapshot() } }
        started.await()
        gate.complete(Unit)
        val results = jobs.awaitAll()

        assertEquals(1, snapshotCalls.get())
        assertTrue(results.all { it.isSuccess })
        assertTrue(results.all { it.getOrThrow().serverVersion == "v-coalesced" })
    }

    @Test
    fun hostSwitchDuringInFlightSnapshotNeverReturnsPreviousHostResult() = runTest {
        val hostA = HostProfile(
            id = "host-a",
            displayName = "a.tail.ts.net",
            baseUrl = "https://a.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
            pairedAtEpochMs = 1_000L,
        )
        val hostB = HostProfile(
            id = "host-b",
            displayName = "b.tail.ts.net",
            baseUrl = "https://b.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
            pairedAtEpochMs = 2_000L,
        )
        val hosts = SwitchableHostRepo(hostA, "tok_a")
        val snapshotCalls = AtomicInteger(0)
        val startedA = CompletableDeferred<Unit>()
        val releaseA = CompletableDeferred<Unit>()
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                val n = snapshotCalls.incrementAndGet()
                return if (n == 1) {
                    startedA.complete(Unit)
                    releaseA.await()
                    Response.success(SnapshotResponseDto(serverVersion = "host-a-v1", generatedAt = "t1"))
                } else {
                    Response.success(SnapshotResponseDto(serverVersion = "host-b-v2", generatedAt = "t2"))
                }
            }

            override suspend fun getBots(): Response<BotsListResponseDto> = Response.success(BotsListResponseDto())
            override suspend fun getBotApprovals(): Response<BotApprovalsResponseDto> =
                Response.success(BotApprovalsResponseDto(approvals = emptyList()))
            override suspend fun getBotsStatus(): Response<BotsStatusDto> = Response.success(BotsStatusDto())
            override suspend fun getRooms(): Response<RoomsResponseDto> = Response.success(RoomsResponseDto())
        }
        val repo = DeskSnapshotRepositoryImpl(hosts, api, ApprovalFeedStateStore(), ApprovalDispatchLedger())

        val deferredA = async { repo.fetchSnapshot() }
        startedA.await()

        hosts.activate(hostB, "tok_b")
        val resultB = repo.fetchSnapshot().getOrThrow()
        assertEquals("host-b-v2", resultB.serverVersion)
        assertEquals(2, snapshotCalls.get())

        releaseA.complete(Unit)
        val resultA = deferredA.await().getOrThrow()
        assertEquals("host-a-v1", resultA.serverVersion)
    }
}
