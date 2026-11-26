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
import com.agentflow.mobile.core.network.dto.AfActRequestDto
import com.agentflow.mobile.core.network.dto.RoomsResponseDto
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.DiffResultDto
import com.agentflow.mobile.core.network.dto.HarnessRunProgressDto
import com.agentflow.mobile.core.network.dto.QaEvidenceListDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageResponseDto
import com.agentflow.mobile.core.network.dto.UsageReportDto
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.BudgetsDto
import com.agentflow.mobile.core.network.dto.IncidentsOverviewDto
import com.agentflow.mobile.core.network.dto.SignOutResponseDto
import com.agentflow.mobile.core.network.dto.AfOperationRequestDto
import com.agentflow.mobile.core.network.dto.AfOperationResponseDto
import com.agentflow.mobile.core.network.dto.AuthStatusDto
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.BotsListResponseDto
import com.agentflow.mobile.core.network.dto.BotsStatusDto
import com.agentflow.mobile.core.network.dto.BiometricChallengeRequestDto
import com.agentflow.mobile.core.network.dto.BiometricChallengeResponseDto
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

    private val signer = FakeSigner()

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
        override suspend fun previewHost(baseUrl: String) = com.agentflow.mobile.core.model.HostPreview()
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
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

        val repo = ApprovalRepositoryImpl(activeHostRepo(), fakeApi, FakeSigner())
        val outcome = repo.resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1",
                scope = ApprovalScopeChoice.ONCE,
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
        val wireJson = NetworkModule.provideJson().encodeToString(requireNotNull(issuedRequest))
        assertFalse(wireJson.contains("biometric"))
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

        val repo = ApprovalRepositoryImpl(activeHostRepo(), fakeApi, FakeSigner())

        val invalidDigestOutcome = repo.resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1",
                scope = ApprovalScopeChoice.ONCE,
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
                payloadSha256 = validSha,
                policyEpoch = 2,
            ),
        ).getOrThrow()
        assertFalse(missingBioOutcome.accepted)
        assertEquals(AfExitCode.REFUSED, missingBioOutcome.exitCode)
        assertTrue(missingBioOutcome.detail.contains("biometric_verification_required"))
        assertFalse(dispatchCalled)

        nextErrorJson = """{"error":{"code":"mobile_readonly","message":"Read-only mobile session"}}"""
        val readonlyOutcome = repo.resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1",
                scope = ApprovalScopeChoice.ONCE,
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
                payloadSha256 = validSha,
                policyEpoch = 2,
            ),
        ).getOrThrow()
        assertFalse(forbiddenOutcome.accepted)
        assertEquals(AfExitCode.REFUSED, forbiddenOutcome.exitCode)
        assertTrue(forbiddenOutcome.detail.contains("desktop_owner_required"))
        assertFalse(dispatchCalled)
    }

    private fun signedTicket() = SignedActionTicketDto(
        ticketId = "tkt_12345678",
        cardId = "apr:appr-1",
        approvalId = "appr-1",
        action = "approve",
        payloadSha256 = validSha,
        botId = "bot-1",
        policyEpoch = 3,
        channel = "mobile",
        deviceBinding = "dev-1",
        exp = 1_800_000_000_000L,
        nonce = "0123456789abcdef0123456789abcdef",
        mac = validSha,
    )

    @Test
    fun financialApproveRequestsChallengeForTheIssuedTicketAndSendsItWithDispatch() = runTest {
        val calls = mutableListOf<String>()
        var challengeTicketId: String? = null
        var dispatched: SignedTicketDispatchRequestDto? = null
        val api = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> {
                calls += "issue"
                return Response.success(IssueBotTicketResponseDto(ticket = signedTicket()))
            }

            override suspend fun requestBiometricChallenge(request: BiometricChallengeRequestDto): Response<BiometricChallengeResponseDto> {
                calls += "challenge"
                challengeTicketId = request.ticketId
                return Response.success(BiometricChallengeResponseDto("tbc_abcdef123456", "2026-11-26T00:01:00Z", "agentflow-bio-v1\ntbc_abcdef123456\nticket:tkt_12345678\n" + validSha))
            }

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                calls += "dispatch"
                dispatched = request
                return Response.success(TicketDispatchResponseDto(dispatched = true, ok = true))
            }
        }
        val outcome = ApprovalRepositoryImpl(activeHostRepo(), api, signer).resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1", scope = ApprovalScopeChoice.ONCE, biometricPrompt = "appr-1 지문",
                cardId = "apr:appr-1", payloadSha256 = validSha, policyEpoch = 3, needsBiometricChallenge = true,
            ),
        ).getOrThrow()

        assertTrue(outcome.accepted)
        assertEquals(listOf("issue", "challenge", "dispatch"), calls)
        assertEquals("tkt_12345678", challengeTicketId)
        assertEquals("tbc_abcdef123456", dispatched?.biometricChallengeId)
        assertEquals("c2ln", dispatched?.biometricSignature)
        assertEquals(listOf("agentflow-bio-v1\ntbc_abcdef123456\nticket:tkt_12345678\n" + validSha), signer.payloads)
        assertEquals("appr-1 지문", signer.subtitles.single())
        val wire = NetworkModule.provideJson().encodeToString(requireNotNull(dispatched))
        assertTrue(wire.contains("\"biometricChallengeId\":\"tbc_abcdef123456\""))
        assertFalse(wire.contains("reason"))
    }

    @Test
    fun challengeFailureStopsBeforeDispatchAndIsNotReportedAsAccepted() = runTest {
        var dispatchCalled = false
        val api = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.success(IssueBotTicketResponseDto(ticket = signedTicket()))

            override suspend fun requestBiometricChallenge(request: BiometricChallengeRequestDto): Response<BiometricChallengeResponseDto> =
                Response.error(409, """{"error":{"code":"biometric_challenge_mobile_only","message":"x"}}""".toResponseBody())

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                dispatchCalled = true
                return Response.success(TicketDispatchResponseDto(dispatched = true))
            }
        }
        val outcome = ApprovalRepositoryImpl(activeHostRepo(), api, signer).resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1", scope = ApprovalScopeChoice.ONCE,
                payloadSha256 = validSha, policyEpoch = 3, needsBiometricChallenge = true,
            ),
        ).getOrThrow()
        assertFalse(outcome.accepted)
        assertEquals(AfExitCode.REFUSED, outcome.exitCode)
        assertTrue(outcome.detail.contains("biometric_challenge_mobile_only"))
        assertFalse(dispatchCalled)
    }

    @Test
    fun approvalWithoutBiometricClassSkipsTheChallenge() = runTest {
        var challengeCalled = false
        var dispatched: SignedTicketDispatchRequestDto? = null
        val api = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.success(IssueBotTicketResponseDto(ticket = signedTicket()))

            override suspend fun requestBiometricChallenge(request: BiometricChallengeRequestDto): Response<BiometricChallengeResponseDto> {
                challengeCalled = true
                return Response.success(BiometricChallengeResponseDto("tbc_x", "", "p"))
            }

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                dispatched = request
                return Response.success(TicketDispatchResponseDto(dispatched = true))
            }
        }
        ApprovalRepositoryImpl(activeHostRepo(), api, signer).resolveApproval(
            ApprovalDecision(approvalId = "appr-1", scope = ApprovalScopeChoice.ONCE, payloadSha256 = validSha, policyEpoch = 3),
        ).getOrThrow()
        assertFalse(challengeCalled)
        assertNull(dispatched?.biometricChallengeId)
        assertNull(dispatched?.biometricSignature)
    }

    @Test
    fun denyReasonTravelsWithTheDispatchAndIsReportedOnlyWhenTheHostRecordedIt() = runTest {
        var dispatched: SignedTicketDispatchRequestDto? = null
        var recorded = true
        val api = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> {
                assertEquals("deny", request.action)
                return Response.success(IssueBotTicketResponseDto(ticket = signedTicket().copy(action = "deny")))
            }

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                dispatched = request
                return Response.success(TicketDispatchResponseDto(dispatched = true, reworkInstructionRecorded = if (recorded) true else null))
            }
        }
        val repo = ApprovalRepositoryImpl(activeHostRepo(), api, signer)
        val decision = ApprovalDecision(
            approvalId = "appr-1", scope = ApprovalScopeChoice.REJECT, rejectionReason = "  금액이 달라요  ", payloadSha256 = validSha, policyEpoch = 3,
        )

        val delivered = repo.resolveApproval(decision).getOrThrow()
        assertEquals("금액이 달라요", dispatched?.reason)
        assertNull(dispatched?.biometricChallengeId)
        assertTrue(delivered.detail.contains("재작업 지시로 전달"))

        recorded = false
        val notDelivered = repo.resolveApproval(decision).getOrThrow()
        assertTrue(notDelivered.accepted)
        assertTrue(notDelivered.detail.contains("전달되지 않았습니다"))

        repo.resolveApproval(decision.copy(rejectionReason = "   ")).getOrThrow()
        assertNull(dispatched?.reason)
    }

    @Test
    fun reasonIsNeverSentWithAnApprove() = runTest {
        var dispatched: SignedTicketDispatchRequestDto? = null
        val api = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.success(IssueBotTicketResponseDto(ticket = signedTicket()))

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                dispatched = request
                return Response.success(TicketDispatchResponseDto(dispatched = true))
            }
        }
        ApprovalRepositoryImpl(activeHostRepo(), api, signer).resolveApproval(
            ApprovalDecision(
                approvalId = "appr-1", scope = ApprovalScopeChoice.ONCE, rejectionReason = "남은 초안", payloadSha256 = validSha, policyEpoch = 3,
            ),
        ).getOrThrow()
        assertNull(dispatched?.reason)
    }

    @Test
    fun cancelledPromptSendsNoDispatchAndMissingPayloadIsRefused() = runTest {
        var dispatchCalled = false
        var payload = "agentflow-bio-v1\nx\nticket:t\n" + validSha
        val api = object : StubApiService() {
            override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> =
                Response.success(IssueBotTicketResponseDto(ticket = signedTicket()))

            override suspend fun requestBiometricChallenge(request: BiometricChallengeRequestDto): Response<BiometricChallengeResponseDto> =
                Response.success(BiometricChallengeResponseDto("tbc_abcdef123456", "", payload))

            override suspend fun dispatchBotTicket(request: SignedTicketDispatchRequestDto): Response<TicketDispatchResponseDto> {
                dispatchCalled = true
                return Response.success(TicketDispatchResponseDto(dispatched = true))
            }
        }
        val decision = ApprovalDecision(
            approvalId = "appr-1", scope = ApprovalScopeChoice.ONCE, payloadSha256 = validSha, policyEpoch = 3, needsBiometricChallenge = true,
        )
        val cancelled = FakeSigner(Result.failure(IllegalStateException("지문 인증을 마치지 못했습니다")))
        val outcome = ApprovalRepositoryImpl(activeHostRepo(), api, cancelled).resolveApproval(decision).getOrThrow()
        assertFalse(outcome.accepted)
        assertTrue(outcome.detail.contains("승인을 보내지 않았습니다"))
        assertFalse(dispatchCalled)

        payload = ""
        val untouched = FakeSigner()
        val empty = ApprovalRepositoryImpl(activeHostRepo(), api, untouched).resolveApproval(decision).getOrThrow()
        assertFalse(empty.accepted)
        assertTrue(untouched.payloads.isEmpty())
        assertFalse(dispatchCalled)
    }
}
