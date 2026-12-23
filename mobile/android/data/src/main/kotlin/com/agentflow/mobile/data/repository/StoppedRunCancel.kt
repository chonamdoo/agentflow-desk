package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalDispatchOutcomeKind
import com.agentflow.mobile.core.model.ApprovalLifecycleState
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.StoppedRunTarget
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.CancelStoppedRunRequestDto
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import kotlinx.coroutines.CancellationException

internal suspend fun cancelStoppedRun(
    api: AgentFlowApiService,
    ledger: ApprovalDispatchLedger,
    decision: ApprovalDecision,
    target: StoppedRunTarget,
): Result<ApprovalOutcome> {
    val id = decision.approvalId
    fun refused(exitCode: AfExitCode, detail: String) = ApprovalOutcome(
        approvalId = id,
        accepted = false,
        exitCode = exitCode,
        awaitingSnapshot = false,
        detail = detail,
    )
    if (decision.scope != ApprovalScopeChoice.REJECT) {
        return Result.success(refused(AfExitCode.REFUSED, "거부 — 멈춘 실행은 취소만 할 수 있습니다"))
    }
    val generation = ledger.tryBeginFlightForGeneration(id)
        ?: return Result.success(refused(AfExitCode.BUSY, "거부 — 이미 처리 중인 요청입니다 (중복 전송 차단)"))
    val recordId = ledger.beginNetworkDispatchForGeneration(id, "deny", generation)
        ?: return Result.success(refused(AfExitCode.REFUSED, "거부 — 호스트 세션이 초기화되어 보내지 않았습니다"))
    fun settle(outcome: ApprovalDispatchOutcomeKind, status: Int?, code: String?, next: ApprovalLifecycleState) =
        ledger.completeNetworkDispatch(recordId, id, outcome, status, code, next, generation)
    return try {
        val response = api.cancelStoppedRun(CancelStoppedRunRequestDto(target.botId, target.runId))
        if (response.isSuccessful && response.body()?.ok == true) {
            settle(ApprovalDispatchOutcomeKind.ACCEPTED, response.code(), null, ApprovalLifecycleState.ACCEPTED_AWAITING_SNAPSHOT)
            Result.success(
                ApprovalOutcome(
                    approvalId = id,
                    accepted = true,
                    exitCode = AfExitCode.OK,
                    awaitingSnapshot = true,
                    detail = "접수됨 · 다음 스냅샷 대기",
                ),
            )
        } else {
            val error = parseApiError(response.errorBody()?.string())
            settle(ApprovalDispatchOutcomeKind.REJECTED_BY_SERVER, response.code(), error?.code, ApprovalLifecycleState.REFUSED)
            val exitCode = if (response.code() == 423 || response.code() == 429) AfExitCode.BUSY else AfExitCode.REFUSED
            val reason = error?.message?.trim()?.takeIf { it.isNotEmpty() }
                ?: "요청한 일은 실행되지 않았습니다 (HTTP ${response.code()})"
            Result.success(refused(exitCode, reason))
        }
    } catch (cancelled: CancellationException) {
        settle(ApprovalDispatchOutcomeKind.AMBIGUOUS_NETWORK_ERROR, null, "cancelled_after_dispatch", ApprovalLifecycleState.REFUSED)
        throw cancelled
    } catch (failure: Throwable) {
        settle(
            ApprovalDispatchOutcomeKind.AMBIGUOUS_NETWORK_ERROR,
            null,
            failure::class.simpleName ?: "network_error",
            ApprovalLifecycleState.REFUSED,
        )
        Result.failure(failure)
    }
}
