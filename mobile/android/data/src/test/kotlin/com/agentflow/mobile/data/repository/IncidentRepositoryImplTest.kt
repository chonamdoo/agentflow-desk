package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.IncidentVisibility
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.dto.IncidentsOverviewDto
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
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

class IncidentRepositoryImplTest {

    private fun hostRepo(connected: Boolean): HostConnectionRepository = object : HostConnectionRepository {
        private val profile = HostProfile(
            id = "pair-desk",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        override val profiles: StateFlow<List<HostProfile>> =
            MutableStateFlow(if (connected) listOf(profile) else emptyList())
        override val activeProfile: StateFlow<HostProfile?> =
            MutableStateFlow(if (connected) profile else null)
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String): HostProfile? = if (connected) profile else null
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> =
            Result.success(profile)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult =
            HostProbeResult(reachable = connected)
        override suspend fun activeBearerToken(): String? = if (connected) "cds_token" else null
        override suspend fun previewHost(baseUrl: String) = HostPreview()
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
    }

    @Test
    fun loadsRealStoreResponseWithReadOnlyGetAndPreservesPrivateExplicitReason() = runTest {
        var getCalls = 0
        val payload = """
            {
              "drafts": {
                "inc-1": { "id": "inc-1", "title": "제목만 있는 초안", "owner_repo": "desk" }
              },
              "incidents": [
                { "id": "inc-1", "private": true, "contract_id": "C26A", "reason_code": "PRIVATE_LEAK_GUARD", "unique_occurrence_count": 3 }
              ]
            }
        """.trimIndent()
        val api = object : StubApiService() {
            override suspend fun getIncidents(): Response<IncidentsOverviewDto> {
                getCalls += 1
                return Response.success(Json.decodeFromString(IncidentsOverviewDto.serializer(), payload))
            }
        }

        val repo = IncidentRepositoryImpl(hostRepo(connected = true), api)
        val result = repo.load()

        assertEquals(1, getCalls)
        val overview = result.getOrThrow()
        assertTrue(overview.shareable.isEmpty())
        val row = overview.privateDrafts.single()
        assertEquals("inc-1", row.draftId)
        assertTrue(row.isPrivate)
        assertEquals(IncidentVisibility.PRIVATE, row.visibility)
        assertEquals("PRIVATE_LEAK_GUARD", row.reasonCode)
        assertEquals("PRIVATE_LEAK_GUARD", row.explicitReasonCode)
        assertEquals("agentflow-desk", row.ownerRepoLabel)
        assertEquals(3, row.observedOccurrenceCount)
    }

    @Test
    fun mapsHttp401403AndNetworkOrFormatFailuresDistinctly() = runTest {
        val unauthorizedRepo = IncidentRepositoryImpl(
            hostRepo(connected = true),
            object : StubApiService() {
                override suspend fun getIncidents(): Response<IncidentsOverviewDto> =
                    Response.error(401, "{}".toResponseBody("application/json".toMediaType()))
            },
        )
        assertTrue(unauthorizedRepo.load().exceptionOrNull() is UnauthorizedSessionException)

        val forbiddenRepo = IncidentRepositoryImpl(
            hostRepo(connected = true),
            object : StubApiService() {
                override suspend fun getIncidents(): Response<IncidentsOverviewDto> =
                    Response.error(403, "{}".toResponseBody("application/json".toMediaType()))
            },
        )
        assertTrue(forbiddenRepo.load().exceptionOrNull() is SecurityException)

        val malformedRepo = IncidentRepositoryImpl(
            hostRepo(connected = true),
            object : StubApiService() {
                override suspend fun getIncidents(): Response<IncidentsOverviewDto> =
                    Response.success(Json.decodeFromString(IncidentsOverviewDto.serializer(), """{"drafts": 42}"""))
            },
        )
        assertTrue(malformedRepo.load().exceptionOrNull() is IllegalArgumentException)

        val offlineRepo = IncidentRepositoryImpl(
            hostRepo(connected = true),
            object : StubApiService() {
                override suspend fun getIncidents(): Response<IncidentsOverviewDto> = throw IOException("socket closed")
            },
        )
        assertTrue(offlineRepo.load().exceptionOrNull() is IOException)

        val disconnectedRepo = IncidentRepositoryImpl(hostRepo(connected = false), StubApiService())
        assertTrue(disconnectedRepo.load().exceptionOrNull() is HostNotConnectedException)
    }
}
