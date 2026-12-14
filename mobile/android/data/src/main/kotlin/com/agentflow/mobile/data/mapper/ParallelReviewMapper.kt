package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ParallelReviewProgress
import com.agentflow.mobile.core.model.ParallelReviewSlot
import com.agentflow.mobile.core.model.ParallelReviewSlotStatus
import com.agentflow.mobile.core.network.dto.AfBoardRunReviewDto
import com.agentflow.mobile.core.network.dto.AfBoardRunReviewSlotDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import java.time.Instant
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.longOrNull

object ParallelReviewMapper {

    const val PARALLEL_REVIEW_CAPABILITY_ID = "af.parallel_review"

    fun isParallelReviewAvailable(capabilities: CapabilitiesSnapshotDto?): Boolean =
        capabilities
            ?.takeIf { it.schema == 1 }
            ?.items
            ?.get(PARALLEL_REVIEW_CAPABILITY_ID)
            ?.state
            ?.trim()
            ?.equals("available", ignoreCase = true) == true

    fun mapRunReview(
        runId: String,
        projectId: String,
        headSha: String?,
        dto: AfBoardRunReviewDto?,
        parallelReviewAvailable: Boolean,
    ): ParallelReviewProgress? {
        if (!parallelReviewAvailable || dto == null) return null
        val resolvedHeadSha = headSha?.trim()?.takeIf { it.isNotEmpty() }
            ?: dto.headSha?.trim()?.takeIf { it.isNotEmpty() }
            ?: dto.sha?.trim()?.takeIf { it.isNotEmpty() }
        val floor = dto.floor?.trim()?.takeIf { it.isNotEmpty() }
        val requiredQuorum = dto.required?.takeIf { it > 0 }
            ?: if (floor.equals("single", ignoreCase = true)) 1 else 2
        val slots = dto.slots.mapIndexed { idx, slot ->
            mapSlot(slot, idx, resolvedHeadSha)
        }
        val maxParallel = dto.maxParallel?.takeIf { it > 0 }
            ?: 1
        return ParallelReviewProgress(
            runId = runId,
            projectId = projectId,
            headSha = resolvedHeadSha,
            floor = floor,
            requiredQuorum = requiredQuorum,
            maxParallel = maxParallel,
            independence = dto.independence?.trim()?.takeIf { it.isNotEmpty() },
            round = dto.round?.takeIf { it > 0 },
            maxRounds = dto.maxRounds?.takeIf { it > 0 },
            slots = slots,
        )
    }

    private fun mapSlot(
        dto: AfBoardRunReviewSlotDto,
        index: Int,
        currentHeadSha: String?,
    ): ParallelReviewSlot {
        val provider = dto.provider?.trim()?.takeIf { it.isNotEmpty() }
            ?: dto.reviewer.trim().takeIf { it.isNotEmpty() }
            ?: "unknown"
        val slotId = dto.slotId?.trim()?.takeIf { it.isNotEmpty() }
            ?: dto.id?.trim()?.takeIf { it.isNotEmpty() }
            ?: "$provider-${dto.seq ?: index}"
        val reviewedSha = dto.headSha?.trim()?.takeIf { it.isNotEmpty() }
            ?: dto.sha?.trim()?.takeIf { it.isNotEmpty() }
        val status = resolveSlotStatus(dto, currentHeadSha, reviewedSha)
        return ParallelReviewSlot(
            slotId = slotId,
            provider = provider,
            accountId = dto.accountId?.trim()?.takeIf { it.isNotEmpty() },
            modelRequested = dto.modelRequested?.trim()?.takeIf { it.isNotEmpty() },
            modelObserved = dto.modelObserved?.trim()?.takeIf { it.isNotEmpty() },
            effort = dto.effort?.trim()?.takeIf { it.isNotEmpty() },
            status = status,
            verdictRaw = dto.verdict?.trim()?.takeIf { it.isNotEmpty() },
            reviewedSha = reviewedSha,
            reason = dto.reason?.trim()?.takeIf { it.isNotEmpty() },
            nextCheckAt = dto.nextCheckAt?.trim()?.takeIf { it.isNotEmpty() }
                ?: formatRetryAt(dto.retryAt),
            seq = dto.seq,
        )
    }

    private fun formatRetryAt(raw: JsonPrimitive?): String? {
        if (raw == null || raw is JsonNull || raw.booleanOrNull != null) return null
        if (raw.isString) return raw.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
        val epoch = raw.longOrNull ?: raw.doubleOrNull?.toLong() ?: return null
        if (epoch <= 0L) return null
        return Instant.ofEpochMilli(DeskMappers.normalizeEpochMs(epoch)).toString()
    }

    private fun resolveSlotStatus(
        dto: AfBoardRunReviewSlotDto,
        currentHeadSha: String?,
        reviewedSha: String?,
    ): ParallelReviewSlotStatus {
        val rawStatus = dto.status?.trim()?.lowercase().orEmpty()
        val rawVerdict = dto.verdict?.trim()?.lowercase().orEmpty()
        val rawReason = dto.reason?.trim()?.lowercase().orEmpty()
        if (dto.invalidated) {
            return when {
                rawStatus.contains("auth") || rawStatus.contains("revok") || rawReason.contains("auth") || rawReason.contains("revok") ->
                    ParallelReviewSlotStatus.INVALIDATED_AUTH_REVOKED
                else -> ParallelReviewSlotStatus.INVALIDATED_STALE_SHA
            }
        }
        val mapped = classifyToken(rawStatus) ?: classifyToken(rawVerdict) ?: ParallelReviewSlotStatus.UNAVAILABLE
        if (
            mapped == ParallelReviewSlotStatus.APPROVED &&
            currentHeadSha != null &&
            reviewedSha != null &&
            !reviewedSha.equals(currentHeadSha, ignoreCase = true)
        ) {
            return ParallelReviewSlotStatus.INVALIDATED_STALE_SHA
        }
        return mapped
    }

    private fun classifyToken(token: String): ParallelReviewSlotStatus? = when (token) {
        "", "completed", "done" -> null
        "pass", "approved", "approve", "ok" -> ParallelReviewSlotStatus.APPROVED
        "changes", "changes_requested", "request-changes", "request_changes", "reject", "rejected", "fail_changes" -> ParallelReviewSlotStatus.CHANGES_REQUESTED
        "requested", "queued", "pending" -> ParallelReviewSlotStatus.REQUESTED
        "running", "in_progress", "reviewing", "active" -> ParallelReviewSlotStatus.IN_PROGRESS
        "quota_exhausted", "rate_limited", "limit_exhausted", "exhausted", "provider_backoff" -> ParallelReviewSlotStatus.QUOTA_EXHAUSTED
        "stale_sha", "sha_mismatch", "invalidated_sha", "superseded" -> ParallelReviewSlotStatus.INVALIDATED_STALE_SHA
        "auth_revoked", "revoked", "credential_lost", "unauthorized", "invalidated_auth" -> ParallelReviewSlotStatus.INVALIDATED_AUTH_REVOKED
        "not_started", "unstarted", "skipped" -> ParallelReviewSlotStatus.NOT_STARTED
        "failed", "error", "timed_out", "timeout" -> ParallelReviewSlotStatus.FAILED
        "unavailable", "no_response", "abstain", "unknown" -> ParallelReviewSlotStatus.UNAVAILABLE
        else -> ParallelReviewSlotStatus.UNAVAILABLE
    }
}
