package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AfActionAnswer
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.AfActRequestDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.AfActionRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import javax.inject.Inject
import javax.inject.Singleton

@Singleton
class AfActionRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : AfActionRepository {

    override suspend fun act(
        target: EvidenceTarget,
        action: AfActionRef,
        answer: AfActionAnswer,
    ): Result<ApprovalOutcome> = runSuspendCatching {
        hostRepository.requireHost()
        val key = requireNotNull(action.actionKey) { "이 앱이 모르는 조치라 보낼 수 없어요." }
        val response = api.actOnRun(
            AfActRequestDto(
                project = target.projectId,
                run = target.runId,
                op = action.op,
                index = action.index,
                actionKey = key,
                choice = answer.choice?.label,
                choiceKey = answer.choice?.choiceKey,
                text = answer.text,
            ),
        )
        val body = response.body()
        if (response.isSuccessful && body != null) {
            val outcome = DeskMappers.mapAfExit(target.runId, body.code, body.timedOut)
            return@runSuspendCatching outcome.copy(
                awaitingSnapshot = outcome.awaitingSnapshot || outcome.exitCode == AfExitCode.REMOTE_UNREACHABLE,
            )
        }
        val detail = when (response.code()) {
            403 -> "이 기기의 권한으로는 실행할 수 없어요 (HTTP 403)"
            409 -> "작업 상태가 바뀌어 실행하지 않았어요. 새 상태를 확인해 주세요."
            504 -> "시간 안에 결과를 받지 못했어요. 접수됐을 수 있으니 새 상태를 확인해 주세요."
            else -> parseApiError(response.errorBody()?.string())?.message ?: "전송 오류 (HTTP ${response.code()})"
        }
        val exit = if (response.code() == 403 || response.code() == 409) AfExitCode.REFUSED else AfExitCode.IO_OR_CORRUPT
        ApprovalOutcome(target.runId, false, exit, awaitingSnapshot = response.code() == 409 || response.code() == 504, detail = detail)
    }
}
