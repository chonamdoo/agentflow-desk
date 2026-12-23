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
)

fun ImmutableList<CompletionCheck>.withUsage(usage: CompletionCheckUsage?): ImmutableList<CompletionCheck> {
    val owner = singleOrNull { it.autoTurnIds.isNotEmpty() }
    if (owner == null || usage == null || usage.turns != owner.autoTurnIds.distinct().size) return this
    return map { if (it.id == owner.id) it.copy(usage = usage) else it }.toImmutableList()
}
