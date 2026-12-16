package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.toSessionKey
import com.agentflow.mobile.core.network.dto.BotApprovalDto
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.SerializationException
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class ApprovalFeedOfflineCacheTest {

    private val hostA = HostProfile(
        id = "host-a",
        displayName = "a.tail.ts.net",
        baseUrl = "https://a.tail.ts.net",
        scope = MobileScope.MOBILE_STANDARD.wire,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 1_000L,
    )

    private val hostB = hostA.copy(id = "host-b", displayName = "b.tail.ts.net", baseUrl = "https://b.tail.ts.net", pairedAtEpochMs = 2_000L)

    private class HostRepo(initial: HostProfile) : HostConnectionRepository {
        val profileFlow = MutableStateFlow<HostProfile?>(initial)
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(initial))
        override val activeProfile: StateFlow<HostProfile?> = profileFlow
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
            profileFlow.value = profile
        }
        override suspend fun switchActiveHost(profileId: String): HostProfile? = profileFlow.value
        override suspend fun removeProfile(profileId: String) {
            profileFlow.value = null
        }
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
            Result.success(requireNotNull(profileFlow.value))
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "cds_token"
        override suspend fun previewHost(baseUrl: String) = HostPreview()
        override suspend fun signOutActiveDevice() = Result.success(Unit)
    }

    private sealed interface Step {
        data object Pending : Step
        data class SnapshotThrows(val error: Throwable) : Step
        data class ApprovalsThrow(val error: Throwable) : Step
        data class SnapshotHttp(val code: Int) : Step
        data object ApprovalsUnauthorized : Step
        data class SwitchHostThenThrow(val repo: HostRepo, val next: HostProfile) : Step
    }

    private fun pendingDto(id: String) = BotApprovalDto(
        approvalId = id,
        cardId = "apr:$id",
        botId = "bot-1",
        botName = "Send Bot",
        runId = "run-$id",
        actionId = "net.send",
        actionClass = "send",
        status = "pending",
    )

    private inner class ScriptedApi(private val step: AtomicReference<Step>) : StubApiService() {
        override suspend fun getSnapshot(): Response<SnapshotResponseDto> = when (val current = step.get()) {
            is Step.SnapshotThrows -> throw current.error
            is Step.SnapshotHttp -> Response.error(current.code, "".toResponseBody(null))
            is Step.SwitchHostThenThrow -> {
                current.repo.profileFlow.value = current.next
                throw IllegalStateException("transport closed")
            }
            else -> Response.success(SnapshotResponseDto())
        }

        override suspend fun getBotApprovals(): Response<BotApprovalsResponseDto> = when (val current = step.get()) {
            is Step.ApprovalsThrow -> throw current.error
            Step.ApprovalsUnauthorized -> Response.error(401, "".toResponseBody(null))
            else -> Response.success(BotApprovalsResponseDto(approvals = listOf(pendingDto("apr-cached"))))
        }
    }

    private fun loadedIds(store: ApprovalFeedStateStore): List<String> =
        (store.state.value?.feedState as ApprovalFeedState.Loaded).items.map { it.approvalId }

    private fun errorOf(store: ApprovalFeedStateStore): ApprovalFeedState.Error =
        store.state.value?.feedState as? ApprovalFeedState.Error
            ?: error("expected error feed, got ${store.state.value?.feedState}")

    @Test
    fun unexpectedSnapshotFailureAfterAuthoritativeLoadDoesNotKeepCachedApprovalAsPending() = runTest {
        val hostRepo = HostRepo(hostA)
        val store = ApprovalFeedStateStore()
        val step = AtomicReference<Step>(Step.Pending)
        val repo = DeskSnapshotRepositoryImpl(hostRepo, ScriptedApi(step), store, ApprovalDispatchLedger())

        assertTrue(repo.fetchSnapshot().getOrThrow().isApprovalFeedAuthoritative)
        assertEquals(listOf("apr-cached"), loadedIds(store))

        step.set(Step.SnapshotThrows(IllegalStateException("transport closed")))
        assertTrue(repo.fetchSnapshot().isFailure)
        val offline = errorOf(store)
        assertEquals(ApprovalReadFailureKind.OFFLINE, offline.kind)
        assertEquals(hostA.toSessionKey(), store.state.value?.sessionKey)

        step.set(Step.SnapshotThrows(IllegalStateException("still closed")))
        assertTrue(repo.fetchSnapshot().isFailure)
        assertEquals(ApprovalReadFailureKind.OFFLINE, errorOf(store).kind)

        step.set(Step.Pending)
        assertTrue(repo.fetchSnapshot().getOrThrow().isApprovalFeedAuthoritative)
        assertEquals(listOf("apr-cached"), loadedIds(store))
    }

    @Test
    fun unexpectedApprovalReadFailureAfterSnapshotSuccessDowngradesCachedFeed() = runTest {
        val hostRepo = HostRepo(hostA)
        val store = ApprovalFeedStateStore()
        val step = AtomicReference<Step>(Step.Pending)
        val repo = DeskSnapshotRepositoryImpl(hostRepo, ScriptedApi(step), store, ApprovalDispatchLedger())

        repo.fetchSnapshot().getOrThrow()
        step.set(Step.ApprovalsThrow(IllegalStateException("stream reset")))
        assertTrue(repo.fetchSnapshot().isFailure)
        assertEquals(ApprovalReadFailureKind.OFFLINE, errorOf(store).kind)

        step.set(Step.Pending)
        repo.fetchSnapshot().getOrThrow()
        step.set(Step.ApprovalsThrow(SecurityException("denied by platform")))
        assertTrue(repo.fetchSnapshot().isFailure)
        assertEquals(ApprovalReadFailureKind.OFFLINE, errorOf(store).kind)
    }

    @Test
    fun classifiedFailuresKeepTheirSpecificKindAndHttpStatus() = runTest {
        val hostRepo = HostRepo(hostA)
        val store = ApprovalFeedStateStore()
        val step = AtomicReference<Step>(Step.Pending)
        val repo = DeskSnapshotRepositoryImpl(hostRepo, ScriptedApi(step), store, ApprovalDispatchLedger())

        repo.fetchSnapshot().getOrThrow()
        step.set(Step.SnapshotHttp(503))
        assertTrue(repo.fetchSnapshot().isFailure)
        assertEquals(ApprovalReadFailureKind.SERVER_ERROR, errorOf(store).kind)
        assertEquals(503, errorOf(store).httpStatus)

        step.set(Step.SnapshotHttp(403))
        assertTrue(repo.fetchSnapshot().isFailure)
        assertEquals(ApprovalReadFailureKind.FORBIDDEN, errorOf(store).kind)
        assertEquals(403, errorOf(store).httpStatus)

        step.set(Step.SnapshotThrows(IOException("unreachable")))
        assertTrue(repo.fetchSnapshot().isFailure)
        assertEquals(ApprovalReadFailureKind.OFFLINE, errorOf(store).kind)

        step.set(Step.SnapshotThrows(SerializationException("bad json")))
        assertTrue(repo.fetchSnapshot().isFailure)
        assertEquals(ApprovalReadFailureKind.MALFORMED_RESPONSE, errorOf(store).kind)

        step.set(Step.ApprovalsThrow(IllegalArgumentException("bad field")))
        assertFalse(repo.fetchSnapshot().getOrThrow().isApprovalFeedAuthoritative)
        assertEquals(ApprovalReadFailureKind.MALFORMED_RESPONSE, errorOf(store).kind)
    }

    @Test
    fun unauthorizedStillClearsAndCancellationLeavesFeedUntouched() = runTest {
        val hostRepo = HostRepo(hostA)
        val store = ApprovalFeedStateStore()
        val step = AtomicReference<Step>(Step.Pending)
        val repo = DeskSnapshotRepositoryImpl(hostRepo, ScriptedApi(step), store, ApprovalDispatchLedger())

        repo.fetchSnapshot().getOrThrow()
        step.set(Step.ApprovalsUnauthorized)
        assertTrue(repo.fetchSnapshot().exceptionOrNull() is UnauthorizedSessionException)
        assertNull(store.state.value)

        step.set(Step.Pending)
        repo.fetchSnapshot().getOrThrow()
        val before = store.state.value
        step.set(Step.SnapshotThrows(CancellationException("left screen")))
        val thrown = runCatching { repo.fetchSnapshot() }.exceptionOrNull()
        assertTrue(thrown is CancellationException)
        assertEquals(before, store.state.value)
    }

    @Test
    fun failureAfterHostSwitchDoesNotTouchNewHostFeed() = runTest {
        val hostRepo = HostRepo(hostA)
        val store = ApprovalFeedStateStore()
        val step = AtomicReference<Step>(Step.Pending)
        val repo = DeskSnapshotRepositoryImpl(hostRepo, ScriptedApi(step), store, ApprovalDispatchLedger())

        repo.fetchSnapshot().getOrThrow()
        step.set(Step.SwitchHostThenThrow(hostRepo, hostB))
        assertTrue(repo.fetchSnapshot().isFailure)
        assertEquals(hostA.toSessionKey(), store.state.value?.sessionKey)
        assertEquals(listOf("apr-cached"), loadedIds(store))
    }

    @Test
    fun storeFetchFailureRespectsGenerationOrderAndExistingSameGenerationError() {
        val store = ApprovalFeedStateStore()
        val key = hostA.toSessionKey()
        val cached = ApprovalFeedState.Loaded(emptyList())
        val offline = ApprovalFeedState.Error(ApprovalReadFailureKind.OFFLINE, "offline")
        val forbidden = ApprovalFeedState.Error(ApprovalReadFailureKind.FORBIDDEN, "forbidden", 403)

        val gen1 = store.nextGeneration()
        val gen2 = store.nextGeneration()
        store.record(key, gen2, cached)
        store.recordFetchFailure(key, gen1, offline)
        assertEquals(cached, store.state.value?.feedState)

        store.recordFetchFailure(key, gen2, offline)
        assertEquals(offline, store.state.value?.feedState)

        val gen3 = store.nextGeneration()
        store.record(key, gen3, forbidden)
        store.recordFetchFailure(key, gen3, offline)
        assertEquals(forbidden, store.state.value?.feedState)

        val otherKey = hostB.toSessionKey()
        store.recordFetchFailure(otherKey, gen1, offline)
        assertEquals(otherKey, store.state.value?.sessionKey)
        assertEquals(offline, store.state.value?.feedState)
    }
}
