package com.agentflow.mobile.core.model

enum class LimitLevel { OK, WARNING, LIMITED }

data class LimitWindowRow(
    val label: String,
    val usedPercent: Int?,
    val level: LimitLevel,
    val resetsAtEpochMs: Long?,
    val stale: Boolean,
    val key: String = "",
)

enum class BudgetLevel(val labelKo: String) {
    OK("정상"),
    WARNING("한도 근접"),
    EXCEEDED("한도 초과"),
}

data class BudgetRow(
    val label: String,
    val periodLabel: String,
    val warnAtPercent: Int,
    val level: BudgetLevel,
    val spentUsd: Double,
    val limitUsd: Double,
)

data class UsageSnapshot(
    val rangeLabel: String,
    val timezone: String,
    val totalCostUsd: Double?,
    val perDayUsd: Double?,
    val estimatedCostUsd: Double?,
    val billingLabel: String,
    val isApiEquivalent: Boolean,
    /** Last 14 local days, oldest first. */
    val dailyCostUsd: List<Double>,
    val dailyLabels: List<String>,
    val windows: List<LimitWindowRow>,
    val budgets: List<BudgetRow>,
)

data class IncidentDraftRow(
    val draftId: String,
    val contractId: String,
    val reasonCode: String,
    val ownerRepoLabel: String,
    val occurrenceCount: Int?,
    val statusLabel: String,
    val linkedIssue: String?,
    val isPrivate: Boolean,
)

data class IncidentOverview(
    val shareable: List<IncidentDraftRow>,
    val privateDrafts: List<IncidentDraftRow>,
    val unobservedCount: Int,
    val envOnlyCount: Int,
    /** Whether the host can publish to an external tracker; the phone only reads either way. */
    val publishSupported: Boolean,
)
