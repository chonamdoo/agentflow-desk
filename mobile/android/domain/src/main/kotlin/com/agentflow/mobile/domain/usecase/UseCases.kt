package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalPromptText
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostValidationResult
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.PairingSas
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.model.TailscaleHostValidator
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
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
                    detail = "${actionClass.wireName} 작업은 자동 실행 불가 (매번 확인 필수)",
                ),
            )
        }
        val enrichedDecision = decision.copy(
            cardId = decision.cardId?.takeIf { it.isNotBlank() } ?: item.cardId.ifBlank { "apr:${item.approvalId}" },
            payloadSha256 = decision.payloadSha256.ifBlank { item.descriptor.payloadSha256 },
            policyEpoch = if (decision.policyEpoch > 0) decision.policyEpoch else item.descriptor.policyEpoch,
            biometricPrompt = ApprovalPromptText.subtitle(item, decision.scope),
            needsBiometricChallenge = decision.scope != ApprovalScopeChoice.REJECT && actionClass.requiresBiometric,
        )
        return approvalRepository.resolveApproval(enrichedDecision)
    }
}

class ToggleGlobalHaltUseCase @Inject constructor(
    private val estopRepository: EstopRepository,
    private val signer: BiometricSigner,
) {
    suspend fun engage(reason: String): Result<EstopState> =
        estopRepository.engage(reason.ifBlank { "mobile_global_estop" })

    /**
     * Release: step-one confirmation, then the host's challenge, then one biometric prompt that signs it,
     * then the release request. A cancelled prompt sends nothing.
     */
    suspend fun release(releaseStepOneConfirmed: Boolean, prompt: String, reason: String): Result<EstopState> {
        if (!releaseStepOneConfirmed) {
            return Result.failure(IllegalStateException("전체 봇 멈춤 해제는 1단계 확인이 필요합니다"))
        }
        val challenge = estopRepository.requestReleaseChallenge().getOrElse { return Result.failure(it) }
        if (challenge.signingPayload.isBlank()) {
            return Result.failure(IllegalStateException("서버가 서명할 내용을 보내지 않아 멈춤을 유지합니다"))
        }
        val signature = signer.sign(BiometricSignRequest("지문 인증", prompt, challenge.signingPayload))
            .getOrElse { return Result.failure(IllegalStateException("${it.message ?: "지문 인증을 마치지 못했습니다"} · 전체 봇 멈춤을 유지합니다")) }
        return estopRepository.release(challenge.id, signature, reason.ifBlank { "mobile_estop_release" })
    }
}

class ConnectRemoteHostUseCase @Inject constructor(
    private val hostRepository: HostConnectionRepository,
) {
    suspend fun connectManual(
        displayName: String,
        rawEndpoint: String,
        bearerToken: String?,
        deviceLabel: String = "Android",
    ): Result<HostProfile> {
        val trimmedToken = bearerToken?.trim()?.takeIf { it.isNotEmpty() }
        if (trimmedToken != null && isPairingCode(trimmedToken)) {
            val payload = manualPairingPayload(rawEndpoint, trimmedToken).getOrElse { return Result.failure(it) }
            return hostRepository.pairFromPayload(payload, deviceLabel)
        }
        val validated = when (
            val result = TailscaleHostValidator.validateEndpoint(
                rawInput = rawEndpoint,
                requiresBearerAuth = trimmedToken != null,
            )
        ) {
            is HostValidationResult.Valid -> result
            is HostValidationResult.Invalid -> return Result.failure(IllegalArgumentException(result.reason))
        }
        val normalizedHostId = validated.host.trim('[', ']').replace(".", "-").replace(":", "-")
        val profile = HostProfile(
            id = "host-$normalizedHostId-${validated.port}",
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

    fun manualPairingPayload(rawEndpoint: String, pairingCode: String): Result<PairingPayload> {
        val code = pairingCode.trim()
        if (!isPairingCode(code)) {
            return Result.failure(IllegalArgumentException("연결 코드(afp_…)를 입력해 주세요"))
        }
        val validated = when (
            val result = TailscaleHostValidator.validateEndpoint(rawInput = rawEndpoint, requiresBearerAuth = true)
        ) {
            is HostValidationResult.Valid -> result
            is HostValidationResult.Invalid -> return Result.failure(IllegalArgumentException(result.reason))
        }
        val isLan = validated.transportKind == TailscaleTransportKind.LAN_FALLBACK
        return Result.success(
            PairingPayload(
                primaryBaseUrl = validated.normalizedBaseUrl,
                tailscaleHost = validated.normalizedBaseUrl.takeUnless { isLan },
                lanHost = validated.normalizedBaseUrl.takeIf { isLan },
                pairingCodeOrToken = code,
                environmentId = null,
                scope = PairingSas.STANDARD_SCOPE,
                serverVersion = null,
                agUiTemplate = TailscaleHostValidator.DEFAULT_AG_UI_TEMPLATE,
                transportKind = validated.transportKind,
                isExchangeCode = true,
            ),
        )
    }

    companion object {
        private const val PAIRING_CODE_PREFIX = "afp_"

        fun isPairingCode(credential: String): Boolean = credential.trim().startsWith(PAIRING_CODE_PREFIX)
    }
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
