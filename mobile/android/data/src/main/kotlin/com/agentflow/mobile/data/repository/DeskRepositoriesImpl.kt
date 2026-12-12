package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.agui.AgUiSseClient
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.TextFidelity
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.ApiErrorDetailDto
import com.agentflow.mobile.core.network.dto.BiometricChallengeRequestDto
import com.agentflow.mobile.core.network.dto.EstopRequestDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketRequestDto
import com.agentflow.mobile.core.network.dto.SignedTicketDispatchRequestDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.repository.BiometricChallenge
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.EstopRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flow

@Singleton
class DeskSnapshotRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val apiService: AgentFlowApiService,
) : DeskSnapshotRepository {

    override suspend fun fetchSnapshot(): Result<DeskSnapshot> {
        if (hostRepository.activeProfile.value == null) {
            return Result.failure(HostNotConnectedException())
        }
        return runCatching {
            val snapRes = apiService.getSnapshot()
            if (snapRes.code() == 401) {
                throw UnauthorizedSessionException()
            }
            if (!snapRes.isSuccessful) {
                throw IllegalStateException("스냅샷 조회 실패 (HTTP ${snapRes.code()})")
            }
            val snapBody = snapRes.body()
                ?: throw IllegalStateException("스냅샷 본문이 비어 있습니다")
            val botsRes = runCatching { apiService.getBots() }.getOrNull()
            val approvalResponse = try {
                apiService.getBotApprovals()
            } catch (_: kotlinx.serialization.SerializationException) {
                null
            } catch (_: java.io.IOException) {
                null
            }
            if (approvalResponse?.code() == 401) throw UnauthorizedSessionException()
            val approvalBody = approvalResponse?.body()?.takeIf { body ->
                body.approvals.all { it.status == "pending" && it.approvalId.isNotBlank() }
            }
            val approvalReadError = when {
                approvalResponse?.code() == 403 -> "승인 요청을 볼 권한이 없습니다. 연결된 기기의 권한을 확인하세요."
                approvalBody == null -> "대기 중인 승인이 있을 수 있습니다. 연결을 확인하고 다시 시도하세요."
                else -> null
            }
            val statusRes = runCatching { apiService.getBotsStatus() }.getOrNull()
            val roomsRes = runCatching { apiService.getRooms() }.getOrNull()
            val cardsById = approvalBody?.cards.orEmpty().associateBy { it.approvalId }
            val approvals = approvalBody?.approvals.orEmpty()
                .map { dto -> DeskMappers.mapApproval(dto, cardsById[dto.approvalId]) }
            val status = statusRes?.body()
            val estopActive = status?.estop ?: approvalBody?.estop ?: false
            val bots = botsRes?.body()?.bots.orEmpty()
                .filterNot { it.state.equals("archived", ignoreCase = true) }
                .map { dto ->
                DeskMappers.mapBot(dto).let { bot ->
                    bot.copy(characterState = DeskMappers.mapCharacterState(bot.cardState, estopActive))
                }
            }

            DeskSnapshot(
                serverVersion = snapBody.serverVersion,
                generatedAt = snapBody.generatedAt,
                estop = EstopState(
                    active = estopActive,
                    containmentGrade = status?.guaranteeGrade ?: "D · seatbelt",
                    updatedAtEpochMs = System.currentTimeMillis(),
                ),
                bots = bots,
                approvals = approvals,
                approvalReadError = approvalReadError,
                rooms = roomsRes?.body()?.let { body ->
                    body.rooms.ifEmpty { body.items }
                }.orEmpty().map(DeskMappers::mapRoom),
                boardCards = DeskMappers.mapBoard(snapBody.af, approvals, System.currentTimeMillis()),
                notifications = snapBody.inbox.map(DeskMappers::mapNotification),
                evidence = DeskMappers.mapEvidenceTargets(snapBody.af, snapBody.sessions),
                orchestratorSessionId = snapBody.roleSessions?.orchestrator,
                hostMode = HostMode.fromWire(snapBody.hostMode),
                projects = DeskMappers.mapRegisteredProjects(snapBody.projects, snapBody.sessions, snapBody.af),
            )
        }
    }
}

@Singleton
class ApprovalRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val apiService: AgentFlowApiService,
    private val signer: BiometricSigner,
) : ApprovalRepository {

    override suspend fun resolveApproval(decision: ApprovalDecision): Result<ApprovalOutcome> {
        if (hostRepository.activeProfile.value == null) {
            return Result.success(
                ApprovalOutcome(
                    approvalId = decision.approvalId,
                    accepted = false,
                    exitCode = AfExitCode.REFUSED,
                    awaitingSnapshot = false,
                    detail = "거부 — 연결된 Desk 호스트가 없어 승인 동사를 전송하지 않았습니다",
                ),
            )
        }
        val normalizedDigest = decision.payloadSha256.trim().lowercase()
        if (!SHA256_HEX_REGEX.matches(normalizedDigest) || decision.policyEpoch < 1) {
            return Result.success(
                ApprovalOutcome(
                    approvalId = decision.approvalId,
                    accepted = false,
                    exitCode = AfExitCode.REFUSED,
                    awaitingSnapshot = false,
                    detail = "거부 — 서명 티켓 발급에 필요한 payloadSha256 또는 policyEpoch가 유효하지 않습니다",
                ),
            )
        }
        return runCatching {
            val action = if (decision.scope == ApprovalScopeChoice.REJECT) "deny" else "approve"
            val issueResponse = apiService.issueBotTicket(
                IssueBotTicketRequestDto(
                    approvalId = decision.approvalId,
                    cardId = decision.cardId?.trim()?.takeIf { it.isNotEmpty() },
                    action = action,
                    payloadSha256 = normalizedDigest,
                    policyEpoch = decision.policyEpoch,
                ),
            )
            val signedTicket = issueResponse.body()?.ticket
            if (!issueResponse.isSuccessful || signedTicket == null) {
                val errorDetail = parseApiError(issueResponse.errorBody()?.string())
                return@runCatching mapFailureOutcome(
                    approvalId = decision.approvalId,
                    httpCode = issueResponse.code(),
                    stageLabel = "서명 티켓 발급",
                    errorDetail = errorDetail,
                )
            }

            // Financial and destructive approvals count only with a signature, made by the biometric-bound key,
            // over the host's single-use challenge for this ticket. A cancelled prompt sends nothing.
            var challengeId: String? = null
            var signature: String? = null
            if (action == "approve" && decision.needsBiometricChallenge) {
                val challengeResponse = apiService.requestBiometricChallenge(BiometricChallengeRequestDto(signedTicket.ticketId))
                val challenge = challengeResponse.body()?.takeIf { challengeResponse.isSuccessful && it.biometricChallengeId.isNotBlank() }
                if (challenge == null) {
                    return@runCatching mapFailureOutcome(
                        approvalId = decision.approvalId,
                        httpCode = challengeResponse.code(),
                        stageLabel = "생체 인증 확인 요청",
                        errorDetail = parseApiError(challengeResponse.errorBody()?.string()),
                    )
                }
                if (challenge.signingPayload.isBlank()) {
                    return@runCatching refused(decision.approvalId, "거부 — 서버가 서명할 내용을 보내지 않아 승인을 보내지 않았습니다")
                }
                signature = signer.sign(BiometricSignRequest("지문 인증", decision.biometricPrompt, challenge.signingPayload))
                    .getOrElse {
                        return@runCatching refused(
                            decision.approvalId,
                            "거부 — ${it.message ?: "지문 인증을 마치지 못했습니다"} · 승인을 보내지 않았습니다",
                        )
                    }
                challengeId = challenge.biometricChallengeId
            }
            val reason = decision.rejectionReason
                ?.trim()
                ?.takeIf { action == "deny" && it.isNotEmpty() }
                ?.let { TextFidelity.truncateCodepoints(it, MAX_REASON_CHARS) }

            val dispatchResponse = apiService.dispatchBotTicket(
                SignedTicketDispatchRequestDto(
                    kind = "ticket",
                    ticket = signedTicket,
                    reason = reason,
                    biometricChallengeId = challengeId,
                    biometricSignature = signature,
                ),
            )
            if (dispatchResponse.isSuccessful) {
                ApprovalOutcome(
                    approvalId = decision.approvalId,
                    accepted = true,
                    exitCode = AfExitCode.OK,
                    awaitingSnapshot = true,
                    detail = acceptedDetail(reason, dispatchResponse.body()?.reworkInstructionRecorded == true),
                )
            } else {
                val errorDetail = parseApiError(dispatchResponse.errorBody()?.string())
                mapFailureOutcome(
                    approvalId = decision.approvalId,
                    httpCode = dispatchResponse.code(),
                    stageLabel = "승인 티켓 전달",
                    errorDetail = errorDetail,
                )
            }
        }
    }

    private fun refused(approvalId: String, detail: String) = ApprovalOutcome(
        approvalId = approvalId,
        accepted = false,
        exitCode = AfExitCode.REFUSED,
        awaitingSnapshot = false,
        detail = detail,
    )

    /** A deny reason is reported as delivered only when the host says it stored it as a rework instruction. */
    private fun acceptedDetail(reason: String?, reworkRecorded: Boolean): String = when {
        reason == null -> "접수됨 · 다음 스냅샷 대기"
        reworkRecorded -> "접수됨 · 거절 이유를 재작업 지시로 전달했습니다 · 다음 스냅샷 대기"
        else -> "접수됨 · 거절 이유는 전달되지 않았습니다 (이어갈 작업 없음) · 다음 스냅샷 대기"
    }

    private fun mapFailureOutcome(
        approvalId: String,
        httpCode: Int,
        stageLabel: String,
        errorDetail: ApiErrorDetailDto? = null,
    ): ApprovalOutcome = when (httpCode) {
        403, 409 -> {
            val code = errorDetail?.code?.trim()?.takeIf { it.isNotEmpty() }
            val serverMessage = errorDetail?.message?.trim()?.takeIf { it.isNotEmpty() }
            val detail = when (code) {
                "biometric_verification_required" ->
                    "거부 (생체 인증 필요 · biometric_verification_required) — 생체 인증 완료 후 다시 시도하세요"
                "biometric_key_missing" ->
                    "거부 (기기 키 미등록 · biometric_key_missing) — 설정에서 지문 인증을 등록하세요"
                "biometric_required" ->
                    "거부 (서명 확인 실패 · biometric_required) — 지문 인증을 다시 한 뒤 시도하세요"
                "mobile_readonly", "mobile_scope_denied" ->
                    "거부 (읽기 전용 모바일 세션 · $code) — 승인 권한이 있는 모바일 세션이 필요합니다"
                "desktop_owner_required" ->
                    "거부 (데스크톱 소유자 권한 필요 · desktop_owner_required) — 데스크톱에서 실행해야 합니다"
                else -> if (code != null) {
                    val suffix = serverMessage ?: "요청한 일은 실행되지 않았습니다"
                    "거부 ($stageLabel HTTP $httpCode · $code) — $suffix"
                } else {
                    "거부 ($stageLabel HTTP $httpCode) — 요청한 일은 실행되지 않았습니다"
                }
            }
            ApprovalOutcome(
                approvalId = approvalId,
                accepted = false,
                exitCode = AfExitCode.REFUSED,
                awaitingSnapshot = false,
                detail = detail,
            )
        }
        423, 429 -> ApprovalOutcome(
            approvalId = approvalId,
            accepted = false,
            exitCode = AfExitCode.BUSY,
            awaitingSnapshot = false,
            detail = "바쁨 ($stageLabel HTTP $httpCode) — 잠시 후 다시 시도하세요",
        )
        else -> ApprovalOutcome(
            approvalId = approvalId,
            accepted = false,
            exitCode = AfExitCode.IO_OR_CORRUPT,
            awaitingSnapshot = false,
            detail = "전송 오류 ($stageLabel HTTP $httpCode)",
        )
    }

    companion object {
        private val SHA256_HEX_REGEX = Regex("^[0-9a-f]{64}$")
        private const val MAX_REASON_CHARS = 2000
    }
}

@Singleton
class BotStreamRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val sseClient: AgUiSseClient,
) : BotStreamRepository {

    override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = flow {
        val profile = hostRepository.activeProfile.value
        if (profile == null) {
            emit(
                AgUiStreamSignal.StreamError(
                    message = "연결된 Desk 호스트가 없습니다. 연결 탭에서 Tailscale 호스트를 연결하세요.",
                    willRetry = false,
                ),
            )
            return@flow
        }
        val token = hostRepository.activeBearerToken()
        emitAll(
            sseClient.streamBot(
                baseUrl = profile.baseUrl,
                botId = botId,
                bearerToken = token,
                runId = runId,
                template = profile.agUiTemplate,
            ),
        )
    }
}

@Singleton
class EstopRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val apiService: AgentFlowApiService,
) : EstopRepository {

    override suspend fun engage(reason: String): Result<EstopState> = runCatching {
        requireHost()
        val response = apiService.setBotEstop(EstopRequestDto(active = true, reason = reason))
        val body = response.body()
        if (response.isSuccessful && body != null) {
            EstopState(active = body.estop, updatedAtEpochMs = System.currentTimeMillis())
        } else {
            throw IllegalStateException(estopFailure(response.code(), parseApiError(response.errorBody()?.string())?.code, "전체 봇 멈춤 요청 실패"))
        }
    }

    override suspend fun requestReleaseChallenge(): Result<BiometricChallenge> = runCatching {
        requireHost()
        val response = apiService.requestEstopReleaseChallenge()
        val body = response.body()?.takeIf { response.isSuccessful && it.biometricChallengeId.isNotBlank() }
        body?.let { BiometricChallenge(it.biometricChallengeId, it.signingPayload) } ?: throw IllegalStateException(
            estopFailure(response.code(), parseApiError(response.errorBody()?.string())?.code, "전체 봇 멈춤 해제 확인을 받지 못했습니다"),
        )
    }

    override suspend fun release(challengeId: String, signature: String, reason: String): Result<EstopState> = runCatching {
        requireHost()
        val response = apiService.setBotEstop(
            EstopRequestDto(
                active = false,
                reason = reason,
                biometricChallengeId = challengeId,
                biometricSignature = signature,
            ),
        )
        val body = response.body()
        if (response.isSuccessful && body != null) {
            // The host's answer is the only proof: it reports estop=false once it actually released.
            EstopState(active = body.estop, updatedAtEpochMs = System.currentTimeMillis())
        } else {
            throw IllegalStateException(estopFailure(response.code(), parseApiError(response.errorBody()?.string())?.code, "전체 봇 멈춤 해제 요청 실패"))
        }
    }

    private fun requireHost() {
        if (hostRepository.activeProfile.value == null) {
            throw IllegalStateException("연결된 Desk 호스트가 없어 전체 봇 멈춤 상태를 변경할 수 없습니다")
        }
    }

    private fun estopFailure(httpCode: Int, code: String?, fallback: String): String = when (code) {
        "estop_not_active" -> "전체 봇 멈춤이 이미 해제돼 있습니다 ($code)"
        "release_challenge_mobile_only" -> "거부 — 해제는 페어링된 모바일 기기에서만 할 수 있습니다 ($code)"
        "biometric_verification_required", "biometric_required" -> "거부 — 서명이 확인되지 않아 멈춤을 유지합니다 ($code)"
        "biometric_key_missing" -> "거부 — 이 기기에 지문 인증 키가 등록돼 있지 않습니다. 설정에서 등록하세요 ($code)"
        "release_challenge_required" -> "거부 — 서버가 준 해제 확인이 없어 멈춤을 유지합니다 ($code)"
        "release_challenge_invalid" -> "거부 — 해제 확인이 만료됐거나 이미 쓰였습니다. 처음부터 다시 하세요 ($code)"
        "desktop_owner_required" -> "거부 — 전체 봇 멈춤 해제는 데스크톱 소유자 권한이 필요합니다 ($code)"
        "mobile_readonly", "mobile_scope_denied" -> "거부 (읽기 전용 모바일 세션 · $code)"
        else -> if (httpCode == 403) "거부 ($fallback · HTTP 403)" else "$fallback (HTTP $httpCode)"
    }
}
