package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList

private val SHOWN_PLAN_STATES = setOf("proposed", "active", "partial_failure", "conflict")
private val RETRY_SLICE_STATUSES = setOf("failed", "withdrawn", "unknown")

@Immutable
data class SwarmPlanWorkflow(
    val selector: String,
    val label: String,
    val disposition: String?,
    val sha256: String,
)

@Immutable
data class SwarmPlanSlice(
    val ref: String,
    val task: String?,
    val provider: String,
    val model: String,
    val effort: String?,
    val workflow: SwarmPlanWorkflow?,
    val ownedPaths: ImmutableList<String>,
    val acceptanceCommand: String,
    val status: String,
    val retryable: Boolean,
    val attemptCount: Int,
) {
    val canRetry: Boolean get() = retryable && status in RETRY_SLICE_STATUSES && ref.isNotBlank()
}

@Immutable
data class SwarmPlan(
    val batchId: String,
    val planSha: String,
    val state: String,
    val slices: ImmutableList<SwarmPlanSlice>,
) {
    val isProposed: Boolean get() = state == "proposed"
    val isShown: Boolean get() = state in SHOWN_PLAN_STATES
    val hasWorkflow: Boolean get() = slices.any { it.workflow != null }
    val hasMissingTask: Boolean get() = slices.any { it.task.isNullOrBlank() }
}

@Immutable
data class SwarmPlanSliceEdit(
    val ref: String,
    val task: String,
    val provider: String,
    val model: String,
    val effort: String,
    val removeWorkflow: Boolean,
) {
    val isComplete: Boolean get() = task.isNotBlank() && provider.isNotBlank() && model.isNotBlank()

    fun changes(slice: SwarmPlanSlice): Boolean =
        task.trim() != slice.task.orEmpty().trim() ||
            provider.trim() != slice.provider ||
            model.trim() != slice.model ||
            effort.trim() != slice.effort.orEmpty() ||
            (removeWorkflow && slice.workflow != null)

    companion object {
        fun of(slice: SwarmPlanSlice) = SwarmPlanSliceEdit(
            ref = slice.ref,
            task = slice.task.orEmpty(),
            provider = slice.provider,
            model = slice.model,
            effort = slice.effort.orEmpty(),
            removeWorkflow = false,
        )
    }
}

@Immutable
data class SwarmPlanOutcome(
    val started: Int = 0,
    val preserved: Int = 0,
    val unknown: Int = 0,
    val failureCode: String? = null,
    val failureMessage: String? = null,
)
