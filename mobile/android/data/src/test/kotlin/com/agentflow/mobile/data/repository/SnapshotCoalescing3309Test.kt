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
import com.agentflow.mobile.core.network.dto.DismissInboxRequestDto
import com.agentflow.mobile.core.network.dto.DismissInboxResponseDto
import com.agentflow.mobile.core.network.dto.RoomsResponseDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import okhttp3.Headers
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.ResponseBody.Companion.toResponseBody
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

    private fun host(id: String = "host-a", url: String = "https://a.tail.ts.net", pairedAt: Long = 1_000L) =
        HostProfile(
            id = id,
            displayName = url,
            baseUrl = url,
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
            pairedAtEpochMs = pairedAt,
        )

    @Test
    fun concurrentSnapshotCallsCoalesceToSingleHttpRequest() = runTest {
        val hosts = SwitchableHostRepo(host(), "tok_a")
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
        val hostA = host("host-a", "https://a.tail.ts.net", 1_000L)
        val hostB = host("host-b", "https://b.tail.ts.net", 2_000L)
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

    @Test
    fun inMemoryEtagCacheHandles304EvictionRetryStaleEpochAndTokenRotation() = runTest {
        val h = host()
        val hosts = SwitchableHostRepo(h, "tok_a")
        val registry = ActiveHostRegistry().apply { update(h.baseUrl, "tok_a", h.id, h.pairedAtEpochMs) }
        val coordinator = SnapshotRequestCoordinator(
            registry = registry,
            workScope = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + kotlinx.coroutines.Dispatchers.Unconfined),
        )
        val seenIfNoneMatch = mutableListOf<String?>()
        val plainCalls = AtomicInteger(0)
        val conditionalStep = AtomicInteger(0)
        val conditionalStarted = CompletableDeferred<Unit>()
        val releaseConditional = CompletableDeferred<Unit>()

        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                val n = plainCalls.incrementAndGet()
                seenIfNoneMatch += null
                return when (n) {
                    1 -> Response.success(
                        SnapshotResponseDto(serverVersion = "v1", generatedAt = "t1"),
                        Headers.headersOf("ETag", "\"etag-v1\""),
                    )
                    2 -> Response.success(
                        SnapshotResponseDto(serverVersion = "v2-fresh", generatedAt = "t2"),
                        Headers.headersOf("ETag", "\"etag-v2\""),
                    )
                    else -> Response.success(
                        SnapshotResponseDto(serverVersion = "v3-rotated", generatedAt = "t3"),
                        Headers.headersOf("ETag", "\"etag-v3\""),
                    )
                }
            }

            override suspend fun getSnapshotIfNoneMatch(ifNoneMatch: String): Response<SnapshotResponseDto> {
                seenIfNoneMatch += ifNoneMatch
                val notModified = Response.error<SnapshotResponseDto>(
                    "".toResponseBody(),
                    okhttp3.Response.Builder()
                        .code(304)
                        .message("Not Modified")
                        .protocol(Protocol.HTTP_1_1)
                        .request(Request.Builder().url("${h.baseUrl}/api/snapshot").build())
                        .build(),
                )
                return when (conditionalStep.incrementAndGet()) {
                    1 -> notModified
                    else -> {
                        conditionalStarted.complete(Unit)
                        releaseConditional.await()
                        notModified
                    }
                }
            }

            override suspend fun getBots(): Response<BotsListResponseDto> = Response.success(BotsListResponseDto())
            override suspend fun getBotApprovals(): Response<BotApprovalsResponseDto> =
                Response.success(BotApprovalsResponseDto(approvals = emptyList()))
            override suspend fun getBotsStatus(): Response<BotsStatusDto> = Response.success(BotsStatusDto())
            override suspend fun getRooms(): Response<RoomsResponseDto> = Response.success(RoomsResponseDto())
        }
        val repo = DeskSnapshotRepositoryImpl(hosts, api, ApprovalFeedStateStore(), ApprovalDispatchLedger(), coordinator)

        assertEquals("v1", repo.fetchSnapshot().getOrThrow().serverVersion)
        assertEquals(1, repo.cachedEtagCount())

        assertEquals("v1", repo.fetchSnapshot().getOrThrow().serverVersion)
        assertEquals(listOf(null, "\"etag-v1\""), seenIfNoneMatch)

        val inFlight304 = async { repo.fetchSnapshot() }
        conditionalStarted.await()
        coordinator.invalidateAll()
        assertEquals(0, repo.cachedEtagCount())
        releaseConditional.complete(Unit)

        assertEquals("v2-fresh", inFlight304.await().getOrThrow().serverVersion)
        assertEquals(listOf(null, "\"etag-v1\"", "\"etag-v1\"", null), seenIfNoneMatch)

        val staleEpoch = coordinator.fetcher.currentEpoch() - 1L
        coordinator.fetcher.storeEtag(
            coordinator.buildKey(h, "tok_a"),
            expectedEpoch = staleEpoch,
            etag = "\"stale-etag\"",
            value = SnapshotResponseDto(serverVersion = "stale"),
        )
        assertEquals(0, repo.cachedEtagCount())

        hosts.activate(h, "tok_b")
        registry.update(h.baseUrl, "tok_b", h.id, h.pairedAtEpochMs)
        assertEquals("v3-rotated", repo.fetchSnapshot().getOrThrow().serverVersion)
    }

    @Test
    fun etagCacheEvictsLeastRecentlyUsedByBytesAndRefusesOversizedEntry() {
        val cache = SharedSnapshotFetcher<String, String, Unit>(maxCacheBytes = 100L)
        fun kept() = listOf("a", "b", "c").filter { cache.readCachedEtag(it, 0L) != null }
        cache.storeEtag("a", 0L, "1", "a", 40L)
        cache.storeEtag("b", 0L, "1", "b", 40L)
        assertEquals("1", cache.readCachedEtag("a", 0L))
        cache.storeEtag("c", 0L, "1", "c", 40L)
        assertEquals(listOf("a", "c"), kept())
        cache.storeEtag("c", 0L, "2", "c", 101L)
        assertEquals(listOf("a"), kept())
    }

    @Test
    fun mutationAndForceFreshNeverJoinPreMutationInFlightRequest() = runTest {
        val h = host()
        val hosts = SwitchableHostRepo(h, "tok_a")
        val snapshotCalls = AtomicInteger(0)
        val firstStarted = CompletableDeferred<Unit>()
        val releaseFirst = CompletableDeferred<Unit>()
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                val n = snapshotCalls.incrementAndGet()
                return if (n == 1) {
                    firstStarted.complete(Unit)
                    releaseFirst.await()
                    Response.success(SnapshotResponseDto(serverVersion = "before-mutation", generatedAt = "t1"))
                } else {
                    Response.success(SnapshotResponseDto(serverVersion = "after-mutation", generatedAt = "t2"))
                }
            }

            override suspend fun dismissInboxItems(request: DismissInboxRequestDto): Response<DismissInboxResponseDto> =
                Response.success(DismissInboxResponseDto(updated = request.ids.size))

            override suspend fun getBots(): Response<BotsListResponseDto> = Response.success(BotsListResponseDto())
            override suspend fun getBotApprovals(): Response<BotApprovalsResponseDto> =
                Response.success(BotApprovalsResponseDto(approvals = emptyList()))
            override suspend fun getBotsStatus(): Response<BotsStatusDto> = Response.success(BotsStatusDto())
            override suspend fun getRooms(): Response<RoomsResponseDto> = Response.success(RoomsResponseDto())
        }
        val repo = DeskSnapshotRepositoryImpl(hosts, api, ApprovalFeedStateStore(), ApprovalDispatchLedger())

        val staleJob = async { repo.fetchSnapshot() }
        firstStarted.await()

        assertTrue(repo.dismissInboxItems(listOf("inb-1")).isSuccess)
        val freshResult = repo.fetchSnapshot(forceFresh = true).getOrThrow()
        assertEquals("after-mutation", freshResult.serverVersion)
        assertEquals(2, snapshotCalls.get())

        releaseFirst.complete(Unit)
        assertEquals("before-mutation", staleJob.await().getOrThrow().serverVersion)
    }

    @Test
    fun cancellingLeaderKeepsSharedHttpAliveForWaiterAndCancellingAllCancelsIt() = runTest {
        val fetcher = SharedSnapshotFetcher<String, SnapshotResponseDto, String>()
        val calls = AtomicInteger(0)
        val started = CompletableDeferred<Unit>()
        val gate = CompletableDeferred<Unit>()

        val waiterA = async {
            fetcher.fetch("k1") {
                calls.incrementAndGet()
                started.complete(Unit)
                gate.await()
                Result.success("shared-result")
            }
        }
        started.await()

        val waiterB = async {
            fetcher.fetch("k1") {
                calls.incrementAndGet()
                Result.success("unexpected-second")
            }
        }
        testScheduler.runCurrent()

        waiterA.cancel()
        gate.complete(Unit)
        assertEquals("shared-result", waiterB.await().getOrThrow())
        assertEquals(1, calls.get())

        val cancelStarted = CompletableDeferred<Unit>()
        val cancelGate = CompletableDeferred<Unit>()
        var cancelledUnderlying = false
        val soloA = async {
            fetcher.fetch("k2") {
                cancelStarted.complete(Unit)
                try {
                    cancelGate.await()
                    Result.success("done")
                } catch (ce: CancellationException) {
                    cancelledUnderlying = true
                    throw ce
                }
            }
        }
        cancelStarted.await()
        val soloB = async {
            fetcher.fetch("k2") {
                Result.success("unexpected")
            }
        }
        testScheduler.runCurrent()
        soloA.cancel()
        soloB.cancel()
        testScheduler.runCurrent()
        assertTrue(cancelledUnderlying)
    }
}
