package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageResponseDto
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SentMessage
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test
import retrofit2.Response

class SentMessageSessionTest {
    private class Hosts : HostConnectionRepository {
        private val profile = HostProfile(
            id = "pair-1",
            displayName = "desk.tail.ts.net",
            baseUrl = "https://desk.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = "mobile:standard",
            isActive = true,
        )
        override val profiles = MutableStateFlow(listOf(profile))
        override val activeProfile = MutableStateFlow<HostProfile?>(profile)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = profile
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(profile)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "tok"
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private fun repository(returned: String?) = ProjectSessionRepositoryImpl(
        Hosts(),
        object : StubApiService() {
            override suspend fun sendSessionMessage(
                sessionId: String,
                request: SendMessageRequestDto,
            ): Response<SendMessageResponseDto> = Response.success(SendMessageResponseDto(status = "running", sessionId = returned))
        },
    )

    @Test
    fun theSessionIdInTheReplyIsCarriedToTheScreen() = runTest {
        listOf("s2", "s1", "", null).forEach { returned ->
            val sent = repository(returned).deliverMessage("s1", "안녕", null, emptyList(), emptyList(), emptyList(), null)
            assertEquals(SentMessage("running", returned), sent.getOrThrow())
        }
        assertEquals("running", repository("s2").sendMessage("s1", "안녕").getOrThrow())
    }
}
