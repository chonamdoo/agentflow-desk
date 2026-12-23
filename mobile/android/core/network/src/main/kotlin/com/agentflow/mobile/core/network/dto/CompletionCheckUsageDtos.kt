package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable

@Serializable
data class CompletionCheckUsageResponseDto(
    val sessionId: String,
    val completionChecks: CompletionCheckUsageDto? = null,
)

@Serializable
data class CompletionCheckUsageDto(
    val turns: Int? = null,
    val usageStatus: String? = null,
    val totals: CompletionCheckUsageTotalsDto? = null,
)

@Serializable
data class CompletionCheckUsageTotalsDto(
    val totalTokens: Long? = null,
    val costUsd: Double? = null,
    val unpricedTurns: Int? = null,
)
