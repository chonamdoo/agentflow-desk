package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.SubagentStopErrorKind
import com.agentflow.mobile.core.model.SubagentStopException
import com.agentflow.mobile.core.model.SubagentStopOutcomeStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.dto.StopSubagentRequestDto
import com.agentflow.mobile.core.network.dto.StopSubagentResponseDto
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class SubagentStopRepositoryTest {
    private val json = Json { ignoreUnknownKeys = true }

    private class FakeHostRepo(scope: String) : HostConnectionRepository {
        private val host = HostProfile(
            id = "host-1",
            displayName = "Desk",
            baseUrl = "https://desk.tailnet.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            environmentId = "env-1",
            scope = scope,
            isActive = true,
            pairedAtEpochMs = 100L,
        )
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(host))
        override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(host)
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String): HostProfile = host
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(host)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "tok"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    @Test
    fun stopSubagentHandles202And409And503AndReadonlyFailClosed() = runTest {
        var calls = 0
        var lastRequest: StopSubagentRequestDto? = null
        var nextResponse: () -> Response<StopSubagentResponseDto> = {
            Response.success(202, StopSubagentResponseDto(status = "requested"))
        }
        val api = object : StubApiService() {
            override suspend fun stopSubagent(
                sessionId: String,
                request: StopSubagentRequestDto,
            ): Response<StopSubagentResponseDto> {
                calls += 1
                lastRequest = request
                return nextResponse()
            }
        }

        val readonlyRepo = ProjectSessionRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_READONLY.wire), api)
        val readonlyErr = readonlyRepo.stopSubagent("sess-1", "sub-1", "ctrl-1").exceptionOrNull()
        assertTrue(readonlyErr is SubagentStopException)
        assertEquals(SubagentStopErrorKind.FORBIDDEN, (readonlyErr as SubagentStopException).kind)
        assertEquals(0, calls)

        val ownerRepo = ProjectSessionRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_STANDARD.wire), api)
        val requested = ownerRepo.stopSubagent("sess-1", "sub-1", "ctrl-1").getOrThrow()
        assertEquals(SubagentStopOutcomeStatus.REQUESTED, requested.status)
        assertEquals(StopSubagentRequestDto("sub-1", "ctrl-1"), lastRequest)

        nextResponse = { Response.success(202, StopSubagentResponseDto(status = "unknown")) }
        val unknown = ownerRepo.stopSubagent("sess-1", "sub-1", "ctrl-1").getOrThrow()
        assertEquals(SubagentStopOutcomeStatus.UNKNOWN, unknown.status)

        nextResponse = {
            Response.error(
                409,
                """{"error":{"code":"subagent_stale","message":"stale"}}""".toResponseBody("application/json".toMediaType()),
            )
        }
        val staleErr = ownerRepo.stopSubagent("sess-1", "sub-1", "ctrl-1").exceptionOrNull() as SubagentStopException
        assertEquals(SubagentStopErrorKind.STALE, staleErr.kind)

        nextResponse = {
            Response.error(
                409,
                """{"error":{"code":"subagent_not_controllable","message":"not controllable"}}""".toResponseBody("application/json".toMediaType()),
            )
        }
        val notCtrlErr = ownerRepo.stopSubagent("sess-1", "sub-1", "ctrl-1").exceptionOrNull() as SubagentStopException
        assertEquals(SubagentStopErrorKind.NOT_CONTROLLABLE, notCtrlErr.kind)

        nextResponse = {
            Response.error(
                503,
                """{"error":{"code":"runner_unavailable","message":"offline"}}""".toResponseBody("application/json".toMediaType()),
            )
        }
        val unavailableErr = ownerRepo.stopSubagent("sess-1", "sub-1", "ctrl-1").exceptionOrNull() as SubagentStopException
        assertEquals(SubagentStopErrorKind.RUNNER_UNAVAILABLE, unavailableErr.kind)

        nextResponse = {
            Response.error(
                401,
                """{"error":{"code":"unauthorized","message":"expired"}}""".toResponseBody("application/json".toMediaType()),
            )
        }
        val unauthErr = ownerRepo.stopSubagent("sess-1", "sub-1", "ctrl-1").exceptionOrNull()
        assertTrue(unauthErr is UnauthorizedSessionException)
    }
}
