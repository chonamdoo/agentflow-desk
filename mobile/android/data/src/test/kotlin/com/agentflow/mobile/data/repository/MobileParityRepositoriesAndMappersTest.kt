package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.DeleteBotResponseDto
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.Rule
import org.junit.rules.TemporaryFolder
import retrofit2.Response

class MobileParityRepositoriesAndMappersTest {
    @get:Rule val directory = TemporaryFolder()

    private val json = Json { ignoreUnknownKeys = true }

    @Test
    fun deleteBotRepositoryCallsDeleteEndpointAndRejectsReadonlyScope() = runTest {
        var deletedId: String? = null
        val api = object : StubApiService() {
            override suspend fun deleteBot(botId: String): Response<DeleteBotResponseDto> {
                deletedId = botId
                return Response.success(DeleteBotResponseDto(ok = true))
            }
        }
        val ownerRepo = BotOperationsRepositoryImpl(FakeHostRepository(), api)
        val okRes = ownerRepo.deleteBot("bot-deep-1")
        assertTrue(okRes.isSuccess)
        assertEquals("bot-deep-1", deletedId)

        val readonlyHost = ReadonlyHostRepository()
        val readonlyRepo = BotOperationsRepositoryImpl(readonlyHost, api)
        val denied = readonlyRepo.deleteBot("bot-deep-1")
        assertTrue(denied.isFailure)
        assertTrue(denied.exceptionOrNull()?.message.orEmpty().contains("mobile_readonly"))

        val errorApi = object : StubApiService() {
            override suspend fun deleteBot(botId: String): Response<DeleteBotResponseDto> =
                Response.error(
                    404,
                    """{"error":{"code":"not_found","message":"봇을 찾을 수 없습니다"}}"""
                        .toResponseBody("application/json".toMediaType()),
                )
        }
        val notFound = BotOperationsRepositoryImpl(FakeHostRepository(), errorApi).deleteBot("missing")
        assertTrue(notFound.isFailure)
        assertTrue(notFound.exceptionOrNull()?.message.orEmpty().contains("찾을 수 없습니다"))
    }

    private class ReadonlyHostRepository : com.agentflow.mobile.domain.repository.HostConnectionRepository {
        private val profile = HostProfile(
            id = "pair-ro",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = "mobile:readonly",
            isActive = true,
        )
        override val profiles = MutableStateFlow(listOf(profile))
        override val activeProfile = MutableStateFlow<HostProfile?>(profile)
        override val vpnState = MutableStateFlow(com.agentflow.mobile.core.model.VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = profile
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: com.agentflow.mobile.core.model.PairingPayload, deviceLabel: String) =
            Result.success(profile)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) =
            com.agentflow.mobile.core.model.HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "tok"
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = com.agentflow.mobile.core.model.HostPreview()
    }
}
