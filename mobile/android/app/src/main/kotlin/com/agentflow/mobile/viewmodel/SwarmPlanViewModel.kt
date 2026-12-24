package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SwarmPlan
import com.agentflow.mobile.core.model.SwarmPlanOutcome
import com.agentflow.mobile.core.model.SwarmPlanSliceEdit
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SwarmPlanRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableSet
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

internal const val SWARM_PLAN_READ_ONLY = "보기 전용 휴대폰에서는 계획을 결정할 수 없습니다."
private const val PROJECT_NOT_ALLOWED = "이 휴대폰에 허용되지 않은 프로젝트입니다. 컴퓨터에서 허용 프로젝트를 확인해 주세요."
private const val RESPONSE_LOST = "응답을 받지 못했습니다. 자동으로 다시 보내지 않습니다. 계획 상태를 확인해 주세요."

private val RESPONSE_LOST_CODES = setOf("network_error", "invalid_response", "empty_response")

private val PLAN_REFUSALS = mapOf(
    "composition_changed" to "계획을 만든 뒤 작업 흐름이 바뀌었거나 지워져 시작하지 않았습니다. PM에게 새 계획을 요청해 주세요.",
    "composition_not_shown" to "이 앱이 계획에 든 작업 흐름을 보여 주지 못해 승인하지 않았습니다. 앱을 새로고침하거나 업데이트한 뒤 다시 승인해 주세요.",
    "composition_not_found" to "계획에 적힌 작업 흐름을 찾지 못했습니다. PM에게 새 계획을 요청해 주세요.",
    "composition_invalid" to "계획에 적힌 작업 흐름을 지금은 쓸 수 없습니다. PM에게 새 계획을 요청해 주세요.",
    "composition_needs_managed" to "이 작업 흐름은 관리 모드로만 시작할 수 있습니다. PM에게 다른 흐름으로 새 계획을 요청해 주세요.",
    "plan_sha_mismatch" to "그 사이 계획이 바뀌었습니다. 새 내용을 확인한 뒤 다시 결정해 주세요.",
    "plan_already_consumed" to "다른 기기에서 이미 답한 계획입니다.",
    "batch_not_proposed" to "지금은 결정할 수 있는 계획이 아닙니다.",
    "batch_rejected" to "거절한 계획은 다시 시도할 수 없습니다.",
    "plan_not_found" to "계획을 찾을 수 없습니다.",
    "forbidden" to SWARM_PLAN_READ_ONLY,
    "readonly_forbidden" to SWARM_PLAN_READ_ONLY,
    "owner_required" to "이 기기에서는 계획을 결정할 수 없습니다.",
    "project_not_found" to PROJECT_NOT_ALLOWED,
    "slice_already_succeeded" to "이미 실행 중이거나 끝난 작업입니다.",
    "slice_status_unknown" to "실행 여부를 확인할 수 없는 요청이 남아 있어 다시 시도하지 않았습니다.",
    "nothing_to_retry" to "다시 시도할 작업이 없습니다.",
    "scope_rejected" to "다른 작업이 잡고 있는 파일이나 바꿀 수 없는 파일과 겹쳐 처리하지 않았습니다.",
    "unsupported_af_coding_provider" to "이 프로바이더에는 코딩 작업을 맡길 수 없습니다. 수정에서 프로바이더를 바꿔 주세요.",
)

@Immutable
data class SwarmPlanNotice(val text: String, val isError: Boolean = false)

@Immutable
data class SwarmPlanUiState(
    val projectId: String = "",
    val plans: ImmutableList<SwarmPlan> = persistentListOf(),
    val loadError: String? = null,
    val notice: SwarmPlanNotice? = null,
    val busyBatchIds: ImmutableSet<String> = persistentSetOf(),
)

@HiltViewModel
class SwarmPlanViewModel @Inject constructor(
    private val repository: SwarmPlanRepository,
) : ViewModel() {
    private data class Target(val host: HostProfile, val projectId: String)

    private data class Decision(val hostId: String, val batchId: String)

    private val mutableState = MutableStateFlow(SwarmPlanUiState())
    val state: StateFlow<SwarmPlanUiState> = mutableState.asStateFlow()

    private var target: Target? = null
    private var loadCount = 0L
    private val pending = mutableMapOf<Decision, Long?>()

    fun bind(host: HostProfile?, projectId: String?) {
        val clean = projectId?.trim().orEmpty()
        val next = if (host != null && clean.isNotEmpty()) Target(host, clean) else null
        if (next != target) {
            target = next
            mutableState.value = SwarmPlanUiState(projectId = next?.projectId.orEmpty(), busyBatchIds = busyFor(next))
        }
        refresh()
    }

    fun refresh() {
        val current = target ?: return
        viewModelScope.launch { load(current) }
    }

    fun approve(plan: SwarmPlan, compositionsShown: Boolean) = decide(plan) { current ->
        repository.approve(current.host, current.projectId, plan, compositionsShown).map(::approvedNotice)
    }

    fun reject(plan: SwarmPlan) = decide(plan) { current ->
        repository.reject(current.host, current.projectId, plan).map { SwarmPlanNotice("계획을 거절했습니다.") }
    }

    fun retry(plan: SwarmPlan, sliceRef: String) = decide(plan) { current ->
        repository.retry(current.host, current.projectId, plan, sliceRef).map(::retriedNotice)
    }

    fun revise(plan: SwarmPlan, edits: List<SwarmPlanSliceEdit>) = decide(plan) { current ->
        repository.revise(current.host, current.projectId, plan, edits)
            .map { SwarmPlanNotice("계획을 수정했습니다. 다시 확인한 뒤 승인해 주세요.") }
    }

    private fun decide(plan: SwarmPlan, send: suspend (Target) -> Result<SwarmPlanNotice>) {
        val current = target ?: return
        val decision = Decision(current.host.id, plan.batchId)
        val shown = mutableState.value
        if (shown.loadError != null || decision in pending) return
        if (shown.plans.none { it.batchId == plan.batchId && it.planSha == plan.planSha }) return
        pending[decision] = null
        mutableState.update { it.copy(notice = null, busyBatchIds = busyFor(current)) }
        viewModelScope.launch {
            val result = send(current)
            pending[decision] = loadCount + 1
            if (target != current) return@launch
            mutableState.update { it.copy(notice = result.getOrElse(::refusal)) }
            load(current)
        }
    }

    private suspend fun load(requested: Target) {
        val ticket = ++loadCount
        val result = repository.plans(requested.host, requested.projectId)
        if (requested != target || ticket != loadCount) return
        result.fold(
            onSuccess = { plans ->
                pending.entries.removeAll { (decision, releaseAt) ->
                    decision.hostId == requested.host.id && releaseAt != null && releaseAt <= ticket
                }
                mutableState.update {
                    it.copy(
                        plans = plans.filter(SwarmPlan::isShown).toImmutableList(),
                        loadError = null,
                        busyBatchIds = busyFor(requested),
                    )
                }
            },
            onFailure = { error ->
                val code = (error as? ParityFailureException)?.code
                mutableState.update {
                    it.copy(
                        plans = if (code == "project_not_found") persistentListOf() else it.plans,
                        loadError = loadFailure(error),
                    )
                }
            },
        )
    }

    private fun busyFor(current: Target?): ImmutableSet<String> =
        pending.keys.filter { it.hostId == current?.host?.id }.map { it.batchId }.toImmutableSet()

    private fun approvedNotice(outcome: SwarmPlanOutcome): SwarmPlanNotice {
        val started = if (outcome.started > 0) "워커 ${outcome.started}개 시작" else null
        if (outcome.failureCode != null) return failedDispatch(outcome, started)
        return SwarmPlanNotice(started ?: "계획을 승인했습니다.")
    }

    private fun retriedNotice(outcome: SwarmPlanOutcome): SwarmPlanNotice {
        val summary = "재시도 ${outcome.started}건, 기존 유지 ${outcome.preserved}건, 미상 ${outcome.unknown}건"
        if (outcome.failureCode != null) return failedDispatch(outcome, summary)
        return SwarmPlanNotice(summary)
    }

    private fun failedDispatch(outcome: SwarmPlanOutcome, summary: String?): SwarmPlanNotice {
        val reason = PLAN_REFUSALS[outcome.failureCode] ?: outcome.failureMessage
        return SwarmPlanNotice(
            listOfNotNull("일부 작업을 시작하지 못했습니다.", summary, reason).joinToString("\n"),
            isError = true,
        )
    }

    private fun refusal(error: Throwable): SwarmPlanNotice {
        val failure = error as? ParityFailureException
        val text = when {
            error is UnauthorizedSessionException -> "기기 인증이 만료됐거나 해제됐습니다. 기기를 다시 연결해 주세요."
            failure == null -> "계획을 처리하지 못했습니다."
            failure.code in RESPONSE_LOST_CODES -> RESPONSE_LOST
            else -> PLAN_REFUSALS[failure.code] ?: failure.message
        }
        return SwarmPlanNotice(text, isError = true)
    }

    private fun loadFailure(error: Throwable): String {
        val failure = error as? ParityFailureException
        return when {
            failure?.code == "project_not_found" -> PROJECT_NOT_ALLOWED
            failure == null || failure.code in RESPONSE_LOST_CODES -> "계획을 불러오지 못했습니다. 연결을 확인해 주세요."
            else -> "계획을 불러오지 못했습니다. ${failure.message}"
        }
    }
}
