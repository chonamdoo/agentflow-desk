package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.AfOperationRequestDto
import com.agentflow.mobile.core.network.dto.AfOperationResponseDto
import com.agentflow.mobile.core.network.dto.AuthStatusDto
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.BotsListResponseDto
import com.agentflow.mobile.core.network.dto.BotsStatusDto
import com.agentflow.mobile.core.network.dto.EstopRequestDto
import com.agentflow.mobile.core.network.dto.EstopResponseDto
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.IssueBotTicketRequestDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketResponseDto
import com.agentflow.mobile.core.network.dto.ResolveInboxRequestDto
import com.agentflow.mobile.core.network.dto.SignedActionTicketDto
import com.agentflow.mobile.core.network.dto.SignedTicketDispatchRequestDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.dto.TicketDispatchResponseDto
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.encodeToString
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class ApprovalRepositoryImplTest {

    private val validSha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

    private fun activeHostRepo(): HostConnectionRepository = object : HostConnectionRepository {
        private val profile = HostProfile(
            id = "pair-desk",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(profile))
        override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(profile)
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String): HostProfile? = profile
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> =
            Result.success(profile)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult =
            HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "cds_token"
    }

    @Test
    fun issuesSignedTicketBeforeDispatchingAndNeverPostsUnsignedPayload() = runTest {
        var issuedRequest: IssueBotTicketRequestDto? = null
        var dispatchedRequest: SignedTicketDispatchRequestDto? = null
        val signedTicket = SignedActionTicketDto(
            ticketId = "tkt_12345678",
            cardId = "apr:appr-1",
            approvalId = "appr-1",
            action = "approve",
            payloadSha256 = validSha,
            botId = "bot-1",
            policyEpoch = 3,
            channel = "desktop",
            deviceBinding = "owner-1",
            exp = 1_800_000_000_000L,
            nonce = "0123456789abcdef0123456789abcdef",
            mac = validSha,
        )
        val fakeApi = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> {
                issuedRequest = request
                return Response.success(201, IssueBotTicketResponseDto(ticket = signedTicket))
            }

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                dispatchedRequest = request
                return Response.success(TicketDispatchResponseDto(dispatched = true, ok = true))
            }
        }

        val repo = ApprovalRepositoryImpl(activeHostRepo(), fakeApi)
        val outcome = repo.resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1",
                scope = ApprovalScopeChoice.ONCE,
                biometricVerified = true,
                cardId = "apr:appr-1",
                payloadSha256 = validSha,
                policyEpoch = 3,
            ),
        ).getOrThrow()

        assertTrue(outcome.accepted)
        assertEquals(AfExitCode.OK, outcome.exitCode)
        assertEquals("approve", issuedRequest?.action)
        assertEquals("appr-1", issuedRequest?.approvalId)
        assertEquals(validSha, issuedRequest?.payloadSha256)
        assertEquals(3, issuedRequest?.policyEpoch)
        assertEquals(true, issuedRequest?.biometricVerified)
        val wireJson = NetworkModule.provideJson().encodeToString(requireNotNull(issuedRequest))
        assertTrue(wireJson.contains("\"biometricVerified\":true"))
        assertEquals("ticket", dispatchedRequest?.kind)
        assertEquals(signedTicket, dispatchedRequest?.ticket)
    }

    @Test
    fun refusesAndSkipsDispatchWhenTicketIssuanceReturns403OrDigestInvalid() = runTest {
        var dispatchCalled = false
        var lastRequest: IssueBotTicketRequestDto? = null
        var nextErrorJson = """{"error":{"code":"desktop_owner_required","message":"Desktop owner required"}}"""
        val fakeApi = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> {
                lastRequest = request
                return Response.error(403, nextErrorJson.toResponseBody())
            }

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                dispatchCalled = true
                return Response.success(TicketDispatchResponseDto(dispatched = true))
            }
        }

        val repo = ApprovalRepositoryImpl(activeHostRepo(), fakeApi)

        val invalidDigestOutcome = repo.resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1",
                scope = ApprovalScopeChoice.ONCE,
                biometricVerified = true,
                payloadSha256 = "not-a-sha",
                policyEpoch = 1,
            ),
        ).getOrThrow()
        assertFalse(invalidDigestOutcome.accepted)
        assertEquals(AfExitCode.REFUSED, invalidDigestOutcome.exitCode)
        assertFalse(dispatchCalled)

        nextErrorJson = """{"error":{"code":"biometric_verification_required","message":"Biometric verification is required"}}"""
        val missingBioOutcome = repo.resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1",
                scope = ApprovalScopeChoice.ONCE,
                biometricVerified = false,
                payloadSha256 = validSha,
                policyEpoch = 2,
            ),
        ).getOrThrow()
        assertFalse(missingBioOutcome.accepted)
        assertEquals(AfExitCode.REFUSED, missingBioOutcome.exitCode)
        assertEquals(false, lastRequest?.biometricVerified)
        assertTrue(missingBioOutcome.detail.contains("biometric_verification_required"))
        assertFalse(dispatchCalled)

        nextErrorJson = """{"error":{"code":"mobile_readonly","message":"Read-only mobile session"}}"""
        val readonlyOutcome = repo.resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1",
                scope = ApprovalScopeChoice.ONCE,
                biometricVerified = true,
                payloadSha256 = validSha,
                policyEpoch = 2,
            ),
        ).getOrThrow()
        assertFalse(readonlyOutcome.accepted)
        assertEquals(AfExitCode.REFUSED, readonlyOutcome.exitCode)
        assertTrue(readonlyOutcome.detail.contains("mobile_readonly"))
        assertFalse(dispatchCalled)

        nextErrorJson = """{"error":{"code":"desktop_owner_required"}}"""
        val forbiddenOutcome = repo.resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1",
                scope = ApprovalScopeChoice.REJECT,
                biometricVerified = true,
                payloadSha256 = validSha,
                policyEpoch = 2,
            ),
        ).getOrThrow()
        assertFalse(forbiddenOutcome.accepted)
        assertEquals(AfExitCode.REFUSED, forbiddenOutcome.exitCode)
        assertTrue(forbiddenOutcome.detail.contains("desktop_owner_required"))
        assertFalse(dispatchCalled)
    }

    private open class StubApiService : AgentFlowApiService {
        override suspend fun getAuthStatus(): Response<AuthStatusDto> = Response.success(AuthStatusDto())
        override suspend fun getSnapshot(): Response<SnapshotResponseDto> = Response.success(SnapshotResponseDto())
        override suspend fun getBots(): Response<BotsListResponseDto> = Response.success(BotsListResponseDto())
        override suspend fun getBotsStatus(): Response<BotsStatusDto> = Response.success(BotsStatusDto())
        override suspend fun getBotApprovals(): Response<BotApprovalsResponseDto> = Response.success(BotApprovalsResponseDto())
        override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
            Response.success(IssueBotTicketResponseDto(ticket = null))
        override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> =
            Response.success(TicketDispatchResponseDto(dispatched = false))
        override suspend fun setBotEstop(request: EstopRequestDto): Response<EstopResponseDto> =
            Response.success(EstopResponseDto())
        override suspend fun resolveInboxItem(id: String, request: ResolveInboxRequestDto): Response<Unit> =
            Response.success(Unit)
        override suspend fun invokeAfOp(op: String, request: AfOperationRequestDto): Response<AfOperationResponseDto> =
            Response.success(AfOperationResponseDto())
    }
}
