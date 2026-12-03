package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotHealthEntry
import com.agentflow.mobile.core.model.BotHealthStatus
import com.agentflow.mobile.core.model.BotSkillHealthSummary
import com.agentflow.mobile.core.model.BotSkillHealthTotals
import com.agentflow.mobile.core.model.CreateOncallReproPlanDraft
import com.agentflow.mobile.core.model.HealthStudioValidator
import com.agentflow.mobile.core.model.HillClimbRoundSummary
import com.agentflow.mobile.core.model.HillClimbRunSummary
import com.agentflow.mobile.core.model.HillClimbRunsReport
import com.agentflow.mobile.core.model.HillClimbVerdict
import com.agentflow.mobile.core.model.IncidentSeverity
import com.agentflow.mobile.core.model.OncallReproPlan
import com.agentflow.mobile.core.model.OncallReproRunsReport
import com.agentflow.mobile.core.model.ParsedIncidentSignals
import com.agentflow.mobile.core.model.ReproApprovalStatus
import com.agentflow.mobile.core.model.ReproEvidenceReceipt
import com.agentflow.mobile.core.model.ReproStepSpec
import com.agentflow.mobile.core.model.ReproSurface
import com.agentflow.mobile.core.model.SkillHealthEntry
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.BotHealthEntryDto
import com.agentflow.mobile.core.network.dto.BotSkillHealthSummaryDto
import com.agentflow.mobile.core.network.dto.BotSkillHealthTotalsDto
import com.agentflow.mobile.core.network.dto.CreateOncallReproPlanRequestDto
import com.agentflow.mobile.core.network.dto.HillClimbRoundSummaryDto
import com.agentflow.mobile.core.network.dto.HillClimbRunSummaryDto
import com.agentflow.mobile.core.network.dto.HillClimbRunsResponseDto
import com.agentflow.mobile.core.network.dto.OncallReproPlanDto
import com.agentflow.mobile.core.network.dto.OncallReproRunsResponseDto
import com.agentflow.mobile.core.network.dto.ParsedIncidentSignalsDto
import com.agentflow.mobile.core.network.dto.ReproEvidenceReceiptDto
import com.agentflow.mobile.core.network.dto.ReproStepSpecDto
import com.agentflow.mobile.core.network.dto.SkillHealthEntryDto
import com.agentflow.mobile.domain.repository.HealthStudioException
import com.agentflow.mobile.domain.repository.HealthStudioFailureKind
import com.agentflow.mobile.domain.repository.HealthStudioRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.serialization.SerializationException
import retrofit2.Response

internal object HealthStudioMapper {
    private fun finiteRatioOrNull(value: Double?): Double? =
        value?.takeIf { it.isFinite() }?.coerceIn(0.0, 1.0)

    private fun finiteNonNegative(value: Double): Double =
        if (value.isFinite() && value > 0.0) value else 0.0

    private fun finiteScore(value: Double): Double =
        if (value.isFinite()) value else 0.0

    fun mapBotSkillHealthSummary(dto: BotSkillHealthSummaryDto): BotSkillHealthSummary =
        BotSkillHealthSummary(
            schemaVersion = dto.schemaVersion,
            generatedAt = dto.generatedAt,
            windowDays = dto.windowDays.coerceIn(1, 90),
            bundledSkillCount = dto.bundledSkillCount.coerceAtLeast(0),
            summary = mapHealthTotals(dto.summary),
            bots = dto.bots.map(::mapBotEntry),
            skills = dto.skills.map(::mapSkillEntry),
        )

    private fun mapHealthTotals(dto: BotSkillHealthTotalsDto): BotSkillHealthTotals =
        BotSkillHealthTotals(
            windowDays = dto.windowDays.coerceIn(1, 90),
            totalBots = dto.totalBots.coerceAtLeast(0),
            healthyBots = dto.healthyBots.coerceAtLeast(0),
            degradedBots = dto.degradedBots.coerceAtLeast(0),
            failingBots = dto.failingBots.coerceAtLeast(0),
            idleBots = dto.idleBots.coerceAtLeast(0),
            totalPinnedSkills = dto.totalPinnedSkills.coerceAtLeast(0),
            openOrphanedMessages = dto.openOrphanedMessages.coerceAtLeast(0L),
            overallCacheHitRatio = finiteRatioOrNull(dto.overallCacheHitRatio),
        )

    private fun mapBotEntry(dto: BotHealthEntryDto): BotHealthEntry =
        BotHealthEntry(
            botId = dto.botId,
            slug = dto.slug,
            displayName = dto.displayName.ifBlank { dto.slug.ifBlank { dto.botId } },
            state = dto.state,
            pinnedSkillCount = dto.pinnedSkillCount.coerceAtLeast(0),
            totalAssistantMessages = dto.totalAssistantMessages.coerceAtLeast(0L),
            doneCount = dto.doneCount.coerceAtLeast(0L),
            failedCount = dto.failedCount.coerceAtLeast(0L),
            openCount = dto.openCount.coerceAtLeast(0L),
            successRate = finiteRatioOrNull(dto.successRate),
            usageTurns = dto.usageTurns.coerceAtLeast(0L),
            inputTokens = dto.inputTokens.coerceAtLeast(0L),
            cacheReadTokens = dto.cacheReadTokens.coerceAtLeast(0L),
            cacheWriteTokens = dto.cacheWriteTokens.coerceAtLeast(0L),
            cacheHitRatio = finiteRatioOrNull(dto.cacheHitRatio),
            estimatedCostUsd = finiteNonNegative(dto.estimatedCostUsd),
            healthStatus = BotHealthStatus.fromWire(dto.healthStatus),
        )

    private fun mapSkillEntry(dto: SkillHealthEntryDto): SkillHealthEntry =
        SkillHealthEntry(
            skillId = dto.skillId,
            pinnedBotCount = dto.pinnedBotCount.coerceAtLeast(0),
            bundledPresent = dto.bundledPresent,
            activeBots = dto.activeBots,
            healthyBots = dto.healthyBots.coerceAtLeast(0),
            failingBots = dto.failingBots.coerceAtLeast(0),
        )

    fun mapOncallReproRuns(dto: OncallReproRunsResponseDto): OncallReproRunsReport =
        OncallReproRunsReport(
            schemaVersion = dto.schemaVersion,
            generatedAt = dto.generatedAt,
            total = dto.total.coerceAtLeast(0),
            awaitingApproval = dto.awaitingApproval.coerceAtLeast(0),
            approved = dto.approved.coerceAtLeast(0),
            rejected = dto.rejected.coerceAtLeast(0),
            runs = dto.runs.map(::mapOncallReproPlan),
        )

    fun mapOncallReproPlan(dto: OncallReproPlanDto): OncallReproPlan =
        OncallReproPlan(
            schemaVersion = dto.schemaVersion,
            planId = dto.planId,
            createdAt = dto.createdAt,
            updatedAt = dto.updatedAt,
            title = dto.title,
            incidentSummary = dto.incidentSummary,
            surface = ReproSurface.fromWire(dto.surface),
            severity = IncidentSeverity.fromWire(dto.severity),
            baselineRef = dto.baselineRef.ifBlank { CreateOncallReproPlanDraft.DEFAULT_BASELINE_REF },
            targetRef = dto.targetRef.ifBlank { CreateOncallReproPlanDraft.DEFAULT_TARGET_REF },
            affectedRoute = dto.affectedRoute?.takeIf { it.isNotBlank() },
            targetUrl = dto.targetUrl?.takeIf { it.isNotBlank() },
            executionMode = dto.executionMode,
            approvalStatus = ReproApprovalStatus.fromWire(dto.approvalStatus),
            decisionActor = dto.decisionActor?.takeIf { it.isNotBlank() },
            decisionReason = dto.decisionReason?.takeIf { it.isNotBlank() },
            decidedAt = dto.decidedAt?.takeIf { it.isNotBlank() },
            signals = mapSignals(dto.signals),
            steps = dto.steps.map(::mapStep),
            evidenceReceipt = mapReceipt(dto.evidenceReceipt),
        )

    private fun mapSignals(dto: ParsedIncidentSignalsDto): ParsedIncidentSignals =
        ParsedIncidentSignals(
            httpStatuses = dto.httpStatuses,
            errorClasses = dto.errorClasses,
            routes = dto.routes,
            selectors = dto.selectors,
            candidateRefs = dto.candidateRefs,
            featureMapJourneys = dto.featureMapJourneys,
        )

    private fun mapStep(dto: ReproStepSpecDto): ReproStepSpec =
        ReproStepSpec(
            stepIndex = dto.stepIndex.coerceAtLeast(0),
            id = dto.id,
            title = dto.title,
            tool = dto.tool,
            targetRef = dto.targetRef?.takeIf { it.isNotBlank() },
            actionSummary = dto.actionSummary,
            readOnly = dto.readOnly,
            requiresApproval = dto.requiresApproval,
            maxDurationSec = dto.maxDurationSec.coerceAtLeast(0),
        )

    private fun mapReceipt(dto: ReproEvidenceReceiptDto): ReproEvidenceReceipt =
        ReproEvidenceReceipt(
            specSha256 = dto.specSha256,
            redactionApplied = dto.redactionApplied,
            redactedFieldCount = dto.redactedFieldCount.coerceAtLeast(0),
            paidLlmCalls = dto.paidLlmCalls.coerceAtLeast(0),
            autoMutate = dto.autoMutate,
            notAfRunDone = dto.notAfRunDone,
            verifiedScope = dto.verifiedScope,
            unverifiedScope = dto.unverifiedScope,
        )

    fun mapHillClimbRuns(dto: HillClimbRunsResponseDto): HillClimbRunsReport {
        val cap = dto.hardMaxRoundsCap.coerceIn(1, HillClimbRunsReport.HARD_MAX_ROUNDS_CAP)
        return HillClimbRunsReport(
            schemaVersion = dto.schemaVersion,
            generatedAt = dto.generatedAt,
            hardMaxRoundsCap = cap,
            offlineLayerZeroDefault = dto.offlineLayerZeroDefault,
            totalRuns = dto.totalRuns.coerceAtLeast(0),
            passingRuns = dto.passingRuns.coerceAtLeast(0),
            escalatedRuns = dto.escalatedRuns.coerceAtLeast(0),
            runs = dto.runs.map { mapHillClimbRun(it, cap) },
        )
    }

    private fun mapHillClimbRun(dto: HillClimbRunSummaryDto, fallbackCap: Int): HillClimbRunSummary {
        val hardCap = dto.hardMaxRoundsCap.coerceIn(1, HillClimbRunsReport.HARD_MAX_ROUNDS_CAP)
        val maxRounds = dto.maxRounds.coerceIn(1, hardCap)
        return HillClimbRunSummary(
            runId = dto.runId,
            skillId = dto.skillId,
            skillVersion = dto.skillVersion.ifBlank { "1.0.0" },
            rawVerdict = dto.verdict,
            verdict = HillClimbVerdict.fromWire(dto.verdict),
            baselineScore = finiteScore(dto.baselineScore),
            bestScore = finiteScore(dto.bestScore),
            skillLift = finiteScore(dto.skillLift),
            roundsExecuted = dto.roundsExecuted.coerceIn(0, hardCap),
            maxRounds = maxRounds,
            hardMaxRoundsCap = hardCap.coerceAtMost(fallbackCap),
            cumulativeRoundsUsed = dto.cumulativeRoundsUsed.coerceAtLeast(0),
            paidLlmCalls = dto.paidLlmCalls.coerceAtLeast(0),
            benchmarkSha256 = dto.benchmarkSha256?.takeIf { it.isNotBlank() },
            blindAbWinner = dto.blindAbWinner?.takeIf { it.isNotBlank() },
            requiresOwnerApprovalToSwapPin = dto.requiresOwnerApprovalToSwapPin,
            updatedAt = dto.updatedAt?.takeIf { it.isNotBlank() },
            rounds = dto.rounds.take(hardCap).map(::mapHillClimbRound),
        )
    }

    private fun mapHillClimbRound(dto: HillClimbRoundSummaryDto): HillClimbRoundSummary =
        HillClimbRoundSummary(
            roundNumber = dto.roundNumber.coerceAtLeast(0),
            candidateLabel = dto.candidateLabel,
            incumbentScore = finiteScore(dto.incumbentScore),
            candidateScore = finiteScore(dto.candidateScore),
            scoreDelta = finiteScore(dto.scoreDelta),
            accepted = dto.accepted,
            reason = dto.reason,
            estimatedCostUsd = finiteNonNegative(dto.estimatedCostUsd),
        )

    fun toCreateReproRequest(draft: CreateOncallReproPlanDraft): CreateOncallReproPlanRequestDto =
        CreateOncallReproPlanRequestDto(
            title = draft.title.trim(),
            incidentSummary = draft.incidentSummary.trim(),
            errorLog = draft.errorLog.trim().takeIf { it.isNotEmpty() },
            surface = draft.surface.wire,
            baselineRef = draft.baselineRef.trim().ifEmpty { CreateOncallReproPlanDraft.DEFAULT_BASELINE_REF },
            targetRef = draft.targetRef.trim().ifEmpty { CreateOncallReproPlanDraft.DEFAULT_TARGET_REF },
            affectedRoute = draft.affectedRoute.trim().takeIf { it.isNotEmpty() },
        )

    fun translateError(code: String?, status: Int): HealthStudioException {
        val normalized = code?.trim()?.lowercase()
        return when (normalized) {
            "capability_unavailable" -> HealthStudioException(
                kind = HealthStudioFailureKind.CAPABILITY_UNAVAILABLE,
                code = normalized,
                httpStatus = status,
                message = "현재 호스트에서 온콜 자동 재현 기능이 꺼져 있습니다. 데스크톱 설정에서 기능을 켠 뒤 다시 시도해 주세요.",
            )
            "host_boot_hold" -> HealthStudioException(
                kind = HealthStudioFailureKind.BOOT_HOLD,
                code = normalized,
                httpStatus = status,
                message = "호스트가 대기 잠금 상태입니다. 잠금을 해제한 뒤 다시 시도해 주세요.",
            )
            "owner_approval_required" -> HealthStudioException(
                kind = HealthStudioFailureKind.FORBIDDEN,
                code = normalized,
                httpStatus = status,
                message = "맥 데스크톱 소유자 세션에서만 재현 계획을 승인하거나 거절할 수 있습니다.",
            )
            "forbidden" -> HealthStudioException(
                kind = HealthStudioFailureKind.FORBIDDEN,
                code = normalized,
                httpStatus = status,
                message = "이 작업을 수행할 권한이 없습니다.",
            )
            "invalid_git_ref" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "기준 커밋 또는 비교 대상 이름 형식이 올바르지 않습니다.",
            )
            "invalid_target_url" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "허용되지 않거나 올바르지 않은 URL입니다. 로컬 또는 공개 http/https 주소만 입력해 주세요.",
            )
            "empty_incident" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "장애 제목, 요약, 오류 신호 중 하나 이상을 입력해 주세요.",
            )
            "payload_too_large" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "입력 내용이 허용 크기(32KB)를 넘었습니다. 핵심 로그만 추려 다시 입력해 주세요.",
            )
            "already_decided" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "이미 승인 또는 거절 처리가 끝난 계획입니다.",
            )
            "plan_not_found" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "요청한 재현 계획을 찾지 못했습니다. 새로고침해 목록을 확인해 주세요.",
            )
            "repro_queue_full" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "승인 대기 중인 계획이 최대치에 도달했습니다. 기존 계획을 먼저 처리해 주세요.",
            )
            "invalid_window_days" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "집계 기간은 1일에서 90일 사이로 선택해 주세요.",
            )
            "invalid_limit" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "조회 개수 설정이 올바르지 않습니다.",
            )
            "invalid_json" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "요청 데이터 형식이 올바르지 않습니다.",
            )
            "secret_redaction_failed" -> HealthStudioException(
                kind = HealthStudioFailureKind.VALIDATION,
                code = normalized,
                httpStatus = status,
                message = "민감 정보가 남아 있어 안전을 위해 요청을 차단했습니다.",
            )
            else -> when {
                status == 403 -> HealthStudioException(
                    kind = HealthStudioFailureKind.FORBIDDEN,
                    code = normalized,
                    httpStatus = status,
                    message = "현재 기기 권한으로는 이 작업을 수행할 수 없습니다.",
                )
                status >= 500 -> HealthStudioException(
                    kind = HealthStudioFailureKind.SERVER_OR_NETWORK,
                    code = normalized,
                    httpStatus = status,
                    message = "서버에서 요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요.",
                )
                else -> HealthStudioException(
                    kind = HealthStudioFailureKind.VALIDATION,
                    code = normalized,
                    httpStatus = status,
                    message = "요청을 처리하지 못했습니다. 입력 내용을 확인한 뒤 다시 시도해 주세요.",
                )
            }
        }
    }
}

@Singleton
class HealthStudioRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : HealthStudioRepository {

    override suspend fun fetchBotSkillHealthSummary(days: Int): Result<BotSkillHealthSummary> =
        executeGuarded {
            val clampedDays = days.coerceIn(1, 90)
            val response = api.getBotSkillHealthSummary(days = clampedDays)
            val body = requireSuccessBody(response)
            HealthStudioMapper.mapBotSkillHealthSummary(body)
        }

    override suspend fun fetchOncallReproRuns(limit: Int): Result<OncallReproRunsReport> =
        executeGuarded {
            val clampedLimit = limit.coerceIn(1, 100)
            val response = api.getOncallReproRuns(limit = clampedLimit)
            val body = requireSuccessBody(response)
            HealthStudioMapper.mapOncallReproRuns(body)
        }

    override suspend fun createOncallReproPlan(draft: CreateOncallReproPlanDraft): Result<OncallReproPlan> =
        executeGuarded {
            val validationError = HealthStudioValidator.validateReproPlanDraft(draft)
            if (validationError != null) {
                throw HealthStudioException(
                    kind = HealthStudioFailureKind.VALIDATION,
                    code = "client_validation",
                    message = validationError,
                )
            }
            val request = HealthStudioMapper.toCreateReproRequest(draft)
            val response = api.createOncallReproPlan(request)
            val envelope = requireSuccessBody(response)
            val plan = envelope.plan ?: throw HealthStudioException(
                kind = HealthStudioFailureKind.SERVER_OR_NETWORK,
                code = "invalid_response",
                httpStatus = response.code(),
                message = "서버 응답 형식이 올바르지 않습니다.",
            )
            HealthStudioMapper.mapOncallReproPlan(plan)
        }

    override suspend fun fetchHillClimbRuns(limit: Int): Result<HillClimbRunsReport> =
        executeGuarded {
            val clampedLimit = limit.coerceIn(1, 50)
            val response = api.getHillClimbRuns(limit = clampedLimit)
            val body = requireSuccessBody(response)
            HealthStudioMapper.mapHillClimbRuns(body)
        }

    private suspend fun <T> executeGuarded(block: suspend () -> T): Result<T> = try {
        if (hostRepository.activeProfile.value == null) {
            throw HostNotConnectedException()
        }
        Result.success(block())
    } catch (ce: CancellationException) {
        throw ce
    } catch (known: HealthStudioException) {
        Result.failure(known)
    } catch (notConnected: HostNotConnectedException) {
        Result.failure(notConnected)
    } catch (unauthorized: UnauthorizedSessionException) {
        Result.failure(unauthorized)
    } catch (_: IOException) {
        Result.failure(
            HealthStudioException(
                kind = HealthStudioFailureKind.SERVER_OR_NETWORK,
                code = "network_error",
                message = "호스트에 연결하지 못했습니다. 네트워크 상태를 확인한 뒤 다시 시도해 주세요.",
            ),
        )
    } catch (_: SerializationException) {
        Result.failure(
            HealthStudioException(
                kind = HealthStudioFailureKind.SERVER_OR_NETWORK,
                code = "invalid_response",
                message = "서버 응답 형식이 올바르지 않습니다.",
            ),
        )
    } catch (_: Throwable) {
        Result.failure(
            HealthStudioException(
                kind = HealthStudioFailureKind.SERVER_OR_NETWORK,
                message = "요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요.",
            ),
        )
    }

    private fun <T> requireSuccessBody(response: Response<T>): T {
        if (response.code() == 401) {
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val parsed = parseApiError(response.errorBody()?.string())
            if (parsed?.code.equals("unauthorized", ignoreCase = true)) {
                throw UnauthorizedSessionException()
            }
            throw HealthStudioMapper.translateError(parsed?.code, response.code())
        }
        return body
    }
}
