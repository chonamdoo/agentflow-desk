package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostValidationResult
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.model.TailscaleHostValidator
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.EstopRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import javax.inject.Inject
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.runningFold

class OrderApprovalsNarrowFirstUseCase @Inject constructor() {
    operator fun invoke(items: List<BotApprovalItem>): List<BotApprovalItem> =
        items.sortedWith(
            compareByDescending<BotApprovalItem> { it.descriptor.actionClass.requiresBiometric }
                .thenBy { it.descriptor.reversible }
                .thenByDescending { it.descriptor.tainted }
                .thenBy { it.expiresAtEpochMs }
                .thenBy { it.approvalId },
        )
}

class LoadHomeDashboardUseCase @Inject constructor(
    private val snapshotRepository: DeskSnapshotRepository,
    private val orderApprovals: OrderApprovalsNarrowFirstUseCase,
) {
    suspend operator fun invoke(): Result<DeskSnapshot> =
        snapshotRepository.fetchSnapshot().map { snapshot ->
            snapshot.copy(approvals = orderApprovals(snapshot.approvals))
        }
}

class ResolveApprovalUseCase @Inject constructor(
    private val approvalRepository: ApprovalRepository,
) {
    suspend operator fun invoke(
        item: BotApprovalItem,
        decision: ApprovalDecision,
    ): Result<ApprovalOutcome> {
        val actionClass = item.descriptor.actionClass
        if (decision.scope == ApprovalScopeChoice.ALWAYS && !actionClass.allowsAlwaysPromotion) {
            return Result.success(
                ApprovalOutcome(
                    approvalId = item.approvalId,
                    accepted = false,
                    exitCode = AfExitCode.REFUSED,
                    awaitingSnapshot = false,
                    detail = "${actionClass.wireName} 작업은 항상 허용으로 승격할 수 없습니다",
                ),
            )
        }
        if (!decision.biometricVerified) {
            val detail = if (decision.scope != ApprovalScopeChoice.REJECT && actionClass.requiresBiometric) {
                "${actionClass.wireName} 승인은 생체 인증이 필요합니다"
            } else {
                "원격 모바일 봇 승인 티켓 발급에는 생체 인증이 필요합니다"
            }
            return Result.success(
                ApprovalOutcome(
                    approvalId = item.approvalId,
                    accepted = false,
                    exitCode = AfExitCode.REFUSED,
                    awaitingSnapshot = false,
                    detail = detail,
                ),
            )
        }
        val enrichedDecision = decision.copy(
            cardId = decision.cardId?.takeIf { it.isNotBlank() } ?: item.cardId.ifBlank { "apr:${item.approvalId}" },
            payloadSha256 = decision.payloadSha256.ifBlank { item.descriptor.payloadSha256 },
            policyEpoch = if (decision.policyEpoch > 0) decision.policyEpoch else item.descriptor.policyEpoch,
        )
        return approvalRepository.resolveApproval(enrichedDecision)
    }
}

class ToggleGlobalHaltUseCase @Inject constructor(
    private val estopRepository: EstopRepository,
) {
    suspend operator fun invoke(
        currentlyActive: Boolean,
        releaseStepOneConfirmed: Boolean,
        biometricVerified: Boolean,
        reason: String,
    ): Result<EstopState> {
        if (!currentlyActive) {
            return estopRepository.setGlobalHalt(active = true, reason = reason.ifBlank { "mobile_global_estop" })
        }
        if (!releaseStepOneConfirmed) {
            return Result.failure(IllegalStateException("전역 정지 해제는 1단계 의사 확인이 필요합니다"))
        }
        if (!biometricVerified) {
            return Result.failure(IllegalStateException("전역 정지 해제는 생체 인증이 필요합니다"))
        }
        return estopRepository.setGlobalHalt(active = false, reason = reason.ifBlank { "mobile_estop_release" })
    }
}

class ConnectRemoteHostUseCase @Inject constructor(
    private val hostRepository: HostConnectionRepository,
) {
    suspend fun connectManual(
        displayName: String,
        rawEndpoint: String,
        bearerToken: String?,
    ): Result<HostProfile> {
        val trimmedToken = bearerToken?.trim()?.takeIf { it.isNotEmpty() }
        val validated = when (
            val result = TailscaleHostValidator.validateEndpoint(
                rawInput = rawEndpoint,
                requiresBearerAuth = trimmedToken != null,
            )
        ) {
            is HostValidationResult.Valid -> result
            is HostValidationResult.Invalid -> return Result.failure(IllegalArgumentException(result.reason))
        }
        val profile = HostProfile(
            id = "host-${validated.host.replace(".", "-")}",
            displayName = displayName.trim().ifEmpty { validated.host },
            baseUrl = validated.normalizedBaseUrl,
            tailscaleHost = if (validated.transportKind.name.startsWith("TAILSCALE")) validated.normalizedBaseUrl else null,
            lanHost = if (validated.transportKind.name == "LAN_FALLBACK") validated.normalizedBaseUrl else null,
            transportKind = validated.transportKind,
            isActive = true,
        )
        hostRepository.saveAndActivateProfile(profile, trimmedToken)
        return Result.success(profile)
    }

    suspend fun connectFromPairingPayload(
        rawPayload: String,
        deviceLabel: String,
    ): Result<HostProfile> {
        val parsed = when (val result = PairingUriParser.parse(rawPayload)) {
            is PairingParseResult.Success -> result.payload
            is PairingParseResult.Failure -> return Result.failure(IllegalArgumentException(result.reason))
        }
        return hostRepository.pairFromPayload(parsed, deviceLabel)
    }

    suspend fun connectParsedPairingPayload(
        payload: PairingPayload,
        deviceLabel: String,
    ): Result<HostProfile> = hostRepository.pairFromPayload(payload, deviceLabel)
}

class ObserveBotLiveRunUseCase @Inject constructor(
    private val botStreamRepository: BotStreamRepository,
) {
    operator fun invoke(botId: String, runId: String? = null): Flow<AgUiStreamState> =
        botStreamRepository.observeBotStream(botId, runId).runningFold(AgUiStreamState()) { state, signal ->
            when (signal) {
                is AgUiStreamSignal.ConnectionChanged -> state.copy(connectionStatus = signal.status)
                is AgUiStreamSignal.EventReceived -> AgUiStateReducer.reduce(state, signal.event)
                is AgUiStreamSignal.StreamError -> state.copy(
                    connectionStatus = if (signal.willRetry) AgUiConnectionStatus.RECONNECTING else AgUiConnectionStatus.FAILED,
                    lastError = signal.message,
                )
            }
        }
}
