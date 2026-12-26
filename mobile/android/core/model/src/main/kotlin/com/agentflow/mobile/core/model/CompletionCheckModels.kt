package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList

@Immutable
data class CompletionCheckFailure(
    val command: String,
    val exitCode: Int? = null,
    val timedOut: Boolean = false,
)

@Immutable
data class AutomaticReturn(
    val id: String,
    val number: Int? = null,
    val afterMessageId: String? = null,
)

@Immutable
data class CompletionCheckUsage(
    val turns: Int,
    val unknownTurns: Int = 0,
    val totalTokens: Long? = null,
    val costUsd: Double? = null,
)

class CompletionCheckUsageFailure(val reason: String?) : Exception()

@Immutable
data class CompletionCheck(
    val id: String,
    val state: String? = null,
    val status: String? = null,
    val reason: String? = null,
    val stoppedBy: String? = null,
    val stopDetail: String? = null,
    val returnedCount: Int? = null,
    val maxReturns: Int? = null,
    val failures: ImmutableList<CompletionCheckFailure> = persistentListOf(),
    val autoTurnIds: ImmutableList<String> = persistentListOf(),
    val afterMessageId: String? = null,
    val usage: CompletionCheckUsage? = null,
    val isUsageLoading: Boolean = false,
    val usageFailure: String? = null,
)

fun ImmutableList<CompletionCheck>.withUsage(
    usage: CompletionCheckUsage?,
    isLoading: Boolean = false,
    failure: String? = null,
    isPartialHistory: Boolean = false,
): ImmutableList<CompletionCheck> {
    if (isPartialHistory) return this
    val owner = singleOrNull { it.autoTurnIds.isNotEmpty() } ?: return this
    val own = usage?.takeIf { it.turns == owner.autoTurnIds.distinct().size }
    val waits = isLoading && own?.totalTokens == null
    return map { if (it.id == owner.id) it.copy(usage = own, isUsageLoading = waits, usageFailure = failure.takeIf { !isLoading }) else it }.toImmutableList()
}
