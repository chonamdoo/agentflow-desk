package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.agui.AgUiSseClient
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.ApiErrorDetailDto
import com.agentflow.mobile.core.network.dto.ApiErrorEnvelopeDto
import com.agentflow.mobile.core.network.dto.EstopRequestDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketRequestDto
import com.agentflow.mobile.core.network.dto.SignedTicketDispatchRequestDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.EstopRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flow
import kotlinx.serialization.json.Json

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
            val botsRes = runCatching { apiService.getBots() }.getOrNull()
            val approvalsRes = runCatching { apiService.getBotApprovals() }.getOrNull()
            val statusRes = runCatching { apiService.getBotsStatus() }.getOrNull()
            val roomsRes = runCatching { apiService.getRooms() }.getOrNull()

            if (!snapRes.isSuccessful) {
                throw IllegalStateException("스냅샷 조회 실패 (HTTP ${snapRes.code()})")
            }
            val snapBody = snapRes.body()
                ?: throw IllegalStateException("스냅샷 본문이 비어 있습니다")
            val cardsById = approvalsRes?.body()?.cards.orEmpty().associateBy { it.approvalId }
            val approvals = approvalsRes?.body()?.approvals.orEmpty()
                .filter { it.status == "pending" }
                .map { dto -> DeskMappers.mapApproval(dto, cardsById[dto.approvalId]) }
            val status = statusRes?.body()
            val estopActive = status?.estop ?: approvalsRes?.body()?.estop ?: false
            val bots = botsRes?.body()?.bots.orEmpty().map { dto ->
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
                rooms = roomsRes?.body()?.rooms.orEmpty().map(DeskMappers::mapRoom),
                boardCards = DeskMappers.mapBoard(snapBody.af, approvals, System.currentTimeMillis()),
                notifications = snapBody.inbox.map(DeskMappers::mapNotification),
                evidence = DeskMappers.mapEvidenceTargets(snapBody.af, snapBody.sessions),
                orchestratorSessionId = snapBody.roleSessions?.orchestrator,
            )
        }
    }
}

@Singleton
class ApprovalRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val apiService: AgentFlowApiService,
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
                    biometricVerified = decision.biometricVerified,
                ),
            )
            val signedTicket = issueResponse.body()?.ticket
            if (!issueResponse.isSuccessful || signedTicket == null) {
                val errorDetail = parseErrorDetail(issueResponse.errorBody()?.string())
                return@runCatching mapFailureOutcome(
                    approvalId = decision.approvalId,
                    httpCode = issueResponse.code(),
                    stageLabel = "서명 티켓 발급",
                    errorDetail = errorDetail,
                )
            }

            val dispatchResponse = apiService.dispatchBotTicket(
                SignedTicketDispatchRequestDto(
                    kind = "ticket",
                    ticket = signedTicket,
                ),
            )
            if (dispatchResponse.isSuccessful) {
                ApprovalOutcome(
                    approvalId = decision.approvalId,
                    accepted = true,
                    exitCode = AfExitCode.OK,
                    awaitingSnapshot = true,
                    detail = "접수됨 · 다음 스냅샷 대기",
                )
            } else {
                val errorDetail = parseErrorDetail(dispatchResponse.errorBody()?.string())
                mapFailureOutcome(
                    approvalId = decision.approvalId,
                    httpCode = dispatchResponse.code(),
                    stageLabel = "승인 티켓 전달",
                    errorDetail = errorDetail,
                )
            }
        }
    }

    private fun parseErrorDetail(rawBody: String?): ApiErrorDetailDto? {
        if (rawBody.isNullOrBlank()) return null
        return runCatching { errorJson.decodeFromString<ApiErrorEnvelopeDto>(rawBody).error }.getOrNull()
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
        private val errorJson = Json { ignoreUnknownKeys = true }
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

    override suspend fun setGlobalHalt(active: Boolean, reason: String): Result<EstopState> {
        if (hostRepository.activeProfile.value == null) {
            return Result.failure(IllegalStateException("연결된 Desk 호스트가 없어 전체 정지 상태를 변경할 수 없습니다"))
        }
        return runCatching {
            val response = apiService.setBotEstop(EstopRequestDto(active = active, reason = reason))
            val body = response.body()
            if (response.isSuccessful && body != null) {
                EstopState(
                    active = body.estop,
                    updatedAtEpochMs = System.currentTimeMillis(),
                )
            } else if (response.code() == 403) {
                throw IllegalStateException("거부 — 전체 정지 해제는 데스크톱 소유자 권한이 필요합니다 (HTTP 403)")
            } else {
                throw IllegalStateException("전체 정지 요청 실패 (HTTP ${response.code()})")
            }
        }
    }
}
