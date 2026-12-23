package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.CompletionCheckUsageDto
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.collections.immutable.toImmutableList

internal suspend fun ProjectSessionDetail.withCompletionCheckUsage(
    hostRepository: HostConnectionRepository,
    api: AgentFlowApiService,
    sessionId: String,
): ProjectSessionDetail {
    val owner = completionChecks.singleOrNull { it.autoTurnIds.isNotEmpty() } ?: return this
    val host = hostRepository.activeProfile.value
    val response = try {
        api.getCompletionCheckUsage(sessionId)
    } catch (e: CancellationException) {
        throw e
    } catch (_: Throwable) {
        return this
    }
    if (hostRepository.activeProfile.value != host) return this
    val usage = response.takeIf { it.isSuccessful }?.body()?.takeIf { it.sessionId == sessionId }?.completionChecks
    if (usage == null || usage.turns != owner.autoTurnIds.distinct().size) return this
    val checks = completionChecks.map { if (it.id == owner.id) it.copy(usage = knownUsage(usage)) else it }
    return copy(completionChecks = checks.toImmutableList())
}

private fun knownUsage(dto: CompletionCheckUsageDto): CompletionCheckUsage {
    val totals = dto.totals?.takeIf { dto.usageStatus == "observed" }
    return CompletionCheckUsage(
        totalTokens = totals?.totalTokens?.takeIf { it >= 0 },
        costUsd = totals?.costUsd?.takeIf { it.isFinite() && it >= 0.0 && totals?.unpricedTurns == 0 },
    )
}
