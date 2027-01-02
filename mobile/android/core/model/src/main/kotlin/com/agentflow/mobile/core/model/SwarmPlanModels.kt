package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

enum class SwarmBatchState(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    PROPOSED("proposed", "승인 대기", StatusTone.NEEDS),
    ACTIVE("active", "실행 중", StatusTone.RUNNING),
    PARTIAL_FAILURE("partial_failure", "일부 실패", StatusTone.FAILED),
    CONFLICT("conflict", "범위 충돌", StatusTone.FAILED),
    COMPLETED("completed", "완료", StatusTone.DONE),
    REJECTED("rejected", "거절됨", StatusTone.IDLE),
    UNKNOWN("unknown", "확인 필요", StatusTone.IDLE);

    companion object {
        fun fromWire(raw: String?): SwarmBatchState {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: UNKNOWN
        }
    }
}

enum class SwarmSliceStatus(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    PROPOSED("proposed", "대기", StatusTone.NEEDS),
    RUNNING("running", "실행 중", StatusTone.RUNNING),
    DONE("done", "완료", StatusTone.DONE),
    MERGED("merged", "병합됨", StatusTone.DONE),
    FAILED("failed", "실패", StatusTone.FAILED),
    WITHDRAWN("withdrawn", "철회됨", StatusTone.IDLE),
    CANCELLED("cancelled", "취소됨", StatusTone.IDLE),
    UNKNOWN("unknown", "상태 미확인", StatusTone.NEEDS);

    companion object {
        fun fromWire(raw: String?): SwarmSliceStatus {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: UNKNOWN
        }
    }
}

@Immutable
data class PlanCompositionInfo(
    val selector: String,
    val label: String,
    val disposition: String? = null,
    val sha256: String = "",
) {
    val sha256Short: String
        get() = sha256.trim().take(12)

    val fileName: String?
        get() {
            val trimmed = selector.trim()
            if (trimmed.isEmpty()) return null
            val last = trimmed.substringAfterLast('/').substringAfterLast('\\')
            val hasPathSeparator = trimmed.contains('/') || trimmed.contains('\\')
            val hasFileExt = last.endsWith(".json", ignoreCase = true) ||
                last.endsWith(".yaml", ignoreCase = true) ||
                last.endsWith(".yml", ignoreCase = true) ||
                last.endsWith(".toml", ignoreCase = true)
            return if (hasPathSeparator || hasFileExt) last.takeIf { it.isNotBlank() } else null
        }
}

@Immutable
data class SwarmScopeDrift(
    val runId: String,
    val sliceId: String? = null,
    val path: String,
    val kind: String,
)

@Immutable
data class SwarmRuntimeConflict(
    val runA: String,
    val runB: String,
    val overlappingPaths: ImmutableList<String> = persistentListOf(),
    val declaredOverlaps: ImmutableList<Pair<String, String>> = persistentListOf(),
)

@Immutable
data class SwarmPlanWarning(
    val code: String,
    val message: String,
    val unblock: WorkTaskUnblockTarget? = null,
)

@Immutable
data class SwarmSliceBlocked(
    val code: String,
    val message: String,
)

@Immutable
data class SwarmSlice(
    val ref: String,
    val sliceId: String = ref,
    val attemptCount: Int = 0,
    val state: String = "",
    val status: SwarmSliceStatus = SwarmSliceStatus.PROPOSED,
    val task: String = "",
    val title: String? = null,
    val kind: String? = null,
    val completion: String? = null,
    val dependsOn: ImmutableList<String> = persistentListOf(),
    val ownedPaths: ImmutableList<String> = persistentListOf(),
    val acceptanceCommand: String = "",
    val provider: String = "",
    val model: String = "",
    val observedModel: String? = null,
    val modelObservationStatus: String = "",
    val effort: String? = null,
    val composition: PlanCompositionInfo? = null,
    val afRunId: String? = null,
    val boardProvider: String? = null,
    val boardCardState: String? = null,
    val boardDesired: String? = null,
    val completedAt: String? = null,
    val declaredOwnedPaths: ImmutableList<String> = persistentListOf(),
    val actualChangedPaths: ImmutableList<String> = persistentListOf(),
    val scopeMatchesApproved: Boolean? = null,
    val scopeDrift: ImmutableList<SwarmScopeDrift> = persistentListOf(),
    val includedInIntegration: Boolean = false,
    val retryable: Boolean = false,
    val startable: Boolean? = null,
    val blocked: SwarmSliceBlocked? = null,
) {
    val effectiveCompletion: String
        get() = completion?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: "checks"

    val usesChecks: Boolean
        get() = effectiveCompletion == "checks"

    val isUnknownStatus: Boolean
        get() = status == SwarmSliceStatus.UNKNOWN

    val isKnownFailedRetryable: Boolean
        get() = retryable &&
            ref.isNotBlank() &&
            (status == SwarmSliceStatus.FAILED || status == SwarmSliceStatus.WITHDRAWN)

    val isRetryEligible: Boolean
        get() = isKnownFailedRetryable || (retryable && ref.isNotBlank() && isUnknownStatus)
}

fun matchWorkTaskForSlice(
    tasks: List<WorkTaskItem>?,
    batchId: String,
    slice: SwarmSlice,
): WorkTaskItem? {
    if (tasks.isNullOrEmpty()) return null
    return tasks.firstOrNull { it.id == slice.sliceId }
        ?: tasks.firstOrNull { it.batchId == batchId && it.ref == slice.ref }
}

fun isWorkTaskBlockingSwarmRetry(task: WorkTaskItem?): Boolean {
    if (task == null) return false
    if (task.status == WorkTaskStatus.DONE ||
        task.status == WorkTaskStatus.RUNNING
    ) {
        return true
    }
    val tone = task.displayStatusTone
    return tone == StatusTone.DONE || tone == StatusTone.RUNNING
}

fun isSwarmSliceRetryAllowed(
    slice: SwarmSlice,
    matchedTask: WorkTaskItem?,
    hasWorkTaskResume: Boolean = true,
): Boolean {
    if (isWorkTaskBlockingSwarmRetry(matchedTask)) return false
    if (slice.ref.isBlank()) return false
    if (matchedTask != null) {
        if (matchedTask.canResume && (hasWorkTaskResume || slice.isRetryEligible)) return true
        if (matchedTask.status == WorkTaskStatus.NEEDS_REVIEW) return false
        return matchedTask.status == WorkTaskStatus.FAILED && slice.isRetryEligible
    }
    return slice.isRetryEligible
}

fun isEffectiveUnknownSwarmSlice(
    slice: SwarmSlice,
    matchedTask: WorkTaskItem?,
): Boolean = if (matchedTask != null) {
    matchedTask.status == WorkTaskStatus.UNKNOWN
} else {
    slice.isUnknownStatus
}

fun effectiveKnownFailedRetryRefs(
    batch: SwarmBatch,
    sharedTasks: List<WorkTaskItem>?,
): List<String> = batch.slices
    .filter { slice ->
        val matchedTask = matchWorkTaskForSlice(sharedTasks, batch.batchId, slice)
        if (matchedTask != null && matchedTask.status != WorkTaskStatus.FAILED) {
            false
        } else {
            slice.isKnownFailedRetryable && isSwarmSliceRetryAllowed(slice, matchedTask, hasWorkTaskResume = false)
        }
    }
    .map { it.ref.trim() }
    .filter { it.isNotEmpty() }

fun effectiveUnknownSwarmSliceCount(
    batch: SwarmBatch,
    sharedTasks: List<WorkTaskItem>?,
): Int {
    val fromSlices = batch.slices.count { slice ->
        val matchedTask = matchWorkTaskForSlice(sharedTasks, batch.batchId, slice)
        isEffectiveUnknownSwarmSlice(slice, matchedTask)
    }
    val fromIntegration = batch.integration.unknownSliceIds.count { sliceId ->
        val slice = batch.slices.firstOrNull { it.sliceId == sliceId || it.ref == sliceId }
        val matchedTask = if (slice != null) {
            matchWorkTaskForSlice(sharedTasks, batch.batchId, slice)
        } else {
            sharedTasks?.firstOrNull { it.id == sliceId }
        }
        if (matchedTask != null) {
            matchedTask.status == WorkTaskStatus.UNKNOWN
        } else {
            slice == null || slice.isUnknownStatus
        }
    }
    return maxOf(fromSlices, fromIntegration)
}

@Immutable
data class SwarmBatchScope(
    val conflicts: ImmutableList<SwarmRuntimeConflict> = persistentListOf(),
    val scopeDrift: ImmutableList<SwarmScopeDrift> = persistentListOf(),
    val completionWithheld: Boolean = false,
    val degraded: String? = null,
)

@Immutable
data class SwarmBatchIntegration(
    val ready: Boolean = false,
    val completionWithheld: Boolean = false,
    val includedSliceIds: ImmutableList<String> = persistentListOf(),
    val excludedCancelledSliceIds: ImmutableList<String> = persistentListOf(),
    val runningSliceIds: ImmutableList<String> = persistentListOf(),
    val failedSliceIds: ImmutableList<String> = persistentListOf(),
    val unknownSliceIds: ImmutableList<String> = persistentListOf(),
)

@Immutable
data class SwarmBatch(
    val batchId: String,
    val planSha: String,
    val previousPlanSha: String? = null,
    val state: SwarmBatchState = SwarmBatchState.PROPOSED,
    val baseOid: String? = null,
    val boardAvailable: Boolean = true,
    val approvedAt: String? = null,
    val consumedAt: String? = null,
    val createdAt: String? = null,
    val updatedAt: String? = null,
    val slices: ImmutableList<SwarmSlice> = persistentListOf(),
    val warnings: ImmutableList<SwarmPlanWarning> = persistentListOf(),
    val scope: SwarmBatchScope = SwarmBatchScope(),
    val integration: SwarmBatchIntegration = SwarmBatchIntegration(),
) {
    val compositionKey: String
        get() = "$batchId:$planSha"

    val hasAnyComposition: Boolean
        get() = slices.any { it.composition != null }

    val hasUnstartableSlice: Boolean
        get() = slices.any { it.startable == false }

    val hasApprovablePlan: Boolean
        get() = slices.isNotEmpty() && slices.all { PlanApprovalGuard.hasNonEmptyPlanText(it.task) }

    val retryableSliceRefs: List<String>
        get() = slices.filter { it.retryable }.map { it.ref }

    val canApproveOrReviseOrReject: Boolean
        get() = state == SwarmBatchState.PROPOSED

    val canRetry: Boolean
        get() = state != SwarmBatchState.PROPOSED &&
            state != SwarmBatchState.REJECTED &&
            state != SwarmBatchState.COMPLETED &&
            retryableSliceRefs.isNotEmpty()
}

@Immutable
data class SwarmDispatchError(
    val code: String,
    val message: String,
)

@Immutable
data class SwarmBatchDecisionOutcome(
    val slices: ImmutableList<SwarmSlice> = persistentListOf(),
    val dispatchError: SwarmDispatchError? = null,
    val retried: ImmutableList<SwarmSlice> = persistentListOf(),
    val preserved: ImmutableList<SwarmSlice> = persistentListOf(),
    val unknown: ImmutableList<SwarmSlice> = persistentListOf(),
    val excludedCancelled: ImmutableList<SwarmSlice> = persistentListOf(),
)

sealed interface OptionalFieldPatch<out T> {
    data object Unchanged : OptionalFieldPatch<Nothing>
    data object Clear : OptionalFieldPatch<Nothing>
    data class Set<T>(val value: T) : OptionalFieldPatch<T>
}

data class SwarmSlicePatch(
    val ref: String,
    val task: String,
    val ownedPaths: List<String>,
    val acceptanceCommand: String,
    val provider: String,
    val model: String,
    val effortChange: OptionalFieldPatch<String> = OptionalFieldPatch.Unchanged,
    val compositionChange: OptionalFieldPatch<String> = OptionalFieldPatch.Unchanged,
)

class SwarmPlanException(
    val httpStatus: Int,
    val errorCode: String? = null,
    override val message: String,
    val needsRefresh: Boolean = swarmPlanNeedsRefresh(errorCode),
) : IllegalStateException(message)

private val SWARM_PLAN_REFRESH_ERROR_CODES = setOf(
    "composition_changed",
    "composition_not_shown",
    "plan_sha_mismatch",
    "plan_already_consumed",
)

fun swarmPlanNeedsRefresh(errorCode: String?): Boolean =
    errorCode?.trim()?.lowercase() in SWARM_PLAN_REFRESH_ERROR_CODES

fun swarmPlanErrorMessageKo(
    httpStatus: Int,
    errorCode: String?,
    fallbackMessage: String?,
): String {
    val cleanCode = errorCode?.trim()?.lowercase().orEmpty()
    return when (cleanCode) {
        "composition_changed" ->
            "계획에 든 작업 흐름이 바뀌었거나 사라졌습니다. 최신 상태를 다시 불러왔으니 확인 후 다시 진행해 주세요."
        "composition_not_shown" ->
            "계획에 든 작업 흐름이 화면에 모두 표시되지 않아 승인하지 않았습니다. 최신 상태를 다시 확인해 주세요."
        "plan_sha_mismatch" ->
            "다른 기기에서 계획이 수정되어 버전이 다릅니다. 최신 계획을 다시 불러왔습니다."
        "plan_already_consumed" ->
            "이미 처리된 계획입니다. 최신 상태를 다시 확인해 주세요."
        "plan_not_found" ->
            "계획을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요."
        "project_not_found" ->
            "이 프로젝트에 접근할 수 없거나 찾을 수 없습니다 (HTTP 404)."
        "forbidden", "mobile_readonly", "readonly_forbidden" ->
            "보기만 권한(mobile:readonly)이거나 권한이 없어 계획을 변경할 수 없습니다 (HTTP 403)."
        "owner_required" ->
            "사람 소유자만 계획을 승인·거절·수정·재시도할 수 있습니다 (HTTP 403)."
        "estop_active" ->
            "전체 정지가 켜져 있어 계획을 실행할 수 없습니다."
        "host_boot_hold", "boot_hold_active" ->
            "컴퓨터가 재개 대기 상태라 지금은 승인·수정·재시도할 수 없습니다."
        "global_hold_active" ->
            "전역 보류 상태라 지금은 계획을 처리할 수 없습니다."
        "safe_read_only" ->
            "컴퓨터가 안전 읽기 전용 모드라 계획을 변경할 수 없습니다."
        "scope_rejected" ->
            "파일 소유 범위 규칙에 맞지 않아 처리하지 못했습니다."
        "protected_path" ->
            "보호된 경로가 포함되어 실행할 수 없습니다."
        "composition_not_found" ->
            "지정한 작업 흐름을 찾을 수 없습니다."
        "composition_invalid" ->
            "지정한 작업 흐름의 검증을 통과하지 못했습니다."
        "composition_needs_managed" ->
            "이 작업 흐름은 관리형 실행 전용이라 PM 계획에서 바로 시작할 수 없습니다."
        "composition_required" ->
            "개발 작업에는 작업 흐름을 지정해야 시작할 수 있습니다."
        "workflow_check_unavailable" ->
            "작업 흐름을 확인하지 못했습니다. 잠시 후 다시 시도해 주세요."
        "spec_unavailable" ->
            "작업별 SPEC 파일을 준비하지 못해 시작하지 않았습니다."
        "provider_not_selected" ->
            "작업을 실행할 프로바이더가 선택되지 않았습니다."
        "unknown_provider" ->
            "알 수 없는 프로바이더가 지정되었습니다."
        "provider_disabled" ->
            "지정한 프로바이더가 비활성화되어 있습니다."
        "worker_permission" ->
            "작업자가 혼자 일할 권한이 부족해 시작하지 못했습니다."
        "unsupported_af_coding_provider" ->
            "지원하지 않는 코딩 프로바이더가 지정되었습니다."
        "nothing_to_retry" ->
            "다시 시도할 실패 작업이 없습니다."
        "slice_status_unknown" ->
            "작업 상태를 확인하지 못해 자동으로 다시 시도하지 않았습니다."
        "slice_already_succeeded" ->
            "이미 완료된 작업은 다시 시도할 수 없습니다."
        "batch_not_consumed" ->
            "아직 승인되지 않은 계획은 다시 시도할 수 없습니다."
        "batch_rejected" ->
            "거절된 계획은 다시 시도할 수 없습니다."
        "invalid_slice_ref" ->
            "잘못된 작업 참조입니다."
        "af_board_unavailable" ->
            "작업 보드를 사용할 수 없어 지금은 처리할 수 없습니다."
        "capability_unavailable" ->
            "컴퓨터에서 이 기능이 꺼져 있습니다."
        "scope_measurement_degraded" ->
            "변경 범위 측정이 불안정해 지금은 처리할 수 없습니다."
        else -> {
            serverErrorMessageKo(errorCode, fallbackMessage)
                ?: serverErrorReasonKo(cleanCode)
                ?: fallbackMessage?.trim()?.takeIf { it.isNotEmpty() }
                ?: when (httpStatus) {
                    403 -> "권한이 없어 계획을 변경할 수 없습니다 (HTTP 403)."
                    404 -> "대상을 찾을 수 없습니다 (HTTP 404)."
                    409 -> "계획 상태가 바뀌어 처리하지 못했습니다. 최신 상태를 확인해 주세요 (HTTP 409)."
                    else -> "계획 요청을 처리하지 못했습니다 (HTTP $httpStatus)."
                }
        }
    }
}
