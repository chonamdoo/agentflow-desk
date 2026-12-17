package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

enum class ParallelReviewSlotStatus(
    val labelKo: String,
    val countsAsApproval: Boolean,
    val blocksQuorum: Boolean,
) {
    REQUESTED("요청됨", countsAsApproval = false, blocksQuorum = true),
    IN_PROGRESS("진행 중", countsAsApproval = false, blocksQuorum = true),
    APPROVED("승인", countsAsApproval = true, blocksQuorum = false),
    CHANGES_REQUESTED("수정 요청", countsAsApproval = false, blocksQuorum = true),
    QUOTA_EXHAUSTED("사용량 소진", countsAsApproval = false, blocksQuorum = true),
    INVALIDATED_STALE_SHA("커밋 변경 무효", countsAsApproval = false, blocksQuorum = true),
    INVALIDATED_AUTH_REVOKED("권한 철회 무효", countsAsApproval = false, blocksQuorum = true),
    FAILED("실패", countsAsApproval = false, blocksQuorum = true),
    UNAVAILABLE("미응답", countsAsApproval = false, blocksQuorum = true),
    NOT_STARTED("미시작", countsAsApproval = false, blocksQuorum = true),
}

@Immutable
data class ParallelReviewSlot(
    val slotId: String,
    val provider: String,
    val accountId: String? = null,
    val modelRequested: String? = null,
    val modelObserved: String? = null,
    val effort: String? = null,
    val status: ParallelReviewSlotStatus,
    val verdictRaw: String? = null,
    val reviewedSha: String? = null,
    val reason: String? = null,
    val nextCheckAt: String? = null,
    val seq: Int? = null,
) {
    fun effectiveStatus(currentHeadSha: String?): ParallelReviewSlotStatus {
        val normalizedHead = currentHeadSha?.trim()?.takeIf { it.isNotEmpty() }
        val normalizedReviewed = reviewedSha?.trim()?.takeIf { it.isNotEmpty() }
        if (
            status == ParallelReviewSlotStatus.APPROVED &&
            normalizedHead != null &&
            normalizedReviewed != null &&
            !normalizedReviewed.equals(normalizedHead, ignoreCase = true)
        ) {
            return ParallelReviewSlotStatus.INVALIDATED_STALE_SHA
        }
        return status
    }

    fun displayChipLabel(currentHeadSha: String?): String {
        val eff = effectiveStatus(currentHeadSha)
        val modelPart = when {
            !modelRequested.isNullOrBlank() && !modelObserved.isNullOrBlank() && modelObserved != modelRequested ->
                " $modelRequested→$modelObserved"
            !modelRequested.isNullOrBlank() -> " $modelRequested"
            !modelObserved.isNullOrBlank() -> " $modelObserved"
            else -> ""
        }
        val effortPart = effort?.takeIf { it.isNotBlank() }?.let { " ($it)" }.orEmpty()
        return "$provider$modelPart$effortPart: ${eff.labelKo}"
    }
}

@Immutable
data class ParallelReviewProgress(
    val runId: String,
    val projectId: String,
    val headSha: String? = null,
    val floor: String? = null,
    val requiredQuorum: Int,
    val maxParallel: Int,
    val independence: String? = null,
    val round: Int? = null,
    val maxRounds: Int? = null,
    val slots: List<ParallelReviewSlot> = emptyList(),
) {
    val distinctApprovedProviders: Int
        get() = slots
            .filter { it.effectiveStatus(headSha).countsAsApproval }
            .map { it.provider.trim().lowercase() }
            .filter { it.isNotEmpty() && it != "unknown" }
            .distinct()
            .size

    val hasChangesRequested: Boolean
        get() = slots.any { it.effectiveStatus(headSha) == ParallelReviewSlotStatus.CHANGES_REQUESTED }

    val hasBlockedOrPendingSlots: Boolean
        get() = slots.any { it.effectiveStatus(headSha).blocksQuorum }

    val hasStaleShaInvalidation: Boolean
        get() = slots.any { it.effectiveStatus(headSha) == ParallelReviewSlotStatus.INVALIDATED_STALE_SHA }

    val hasQuotaExhaustion: Boolean
        get() = slots.any { it.effectiveStatus(headSha) == ParallelReviewSlotStatus.QUOTA_EXHAUSTED }

    val hasAuthRevocation: Boolean
        get() = slots.any { it.effectiveStatus(headSha) == ParallelReviewSlotStatus.INVALIDATED_AUTH_REVOKED }

    val isSingleIndependence: Boolean
        get() = independence.equals("single", ignoreCase = true)

    val isQuorumSatisfied: Boolean
        get() {
            if (requiredQuorum < 1 || hasBlockedOrPendingSlots) return false
            val approved = distinctApprovedProviders
            if (approved < requiredQuorum) return false
            return when (independence) {
                "single" -> floor == "single" && approved == 1
                "cross_provider" -> approved >= 2
                else -> false
            }
        }

    fun quorumSummaryLabel(): String = when {
        isQuorumSatisfied -> "정족수 충족 ($distinctApprovedProviders/$requiredQuorum)"
        hasChangesRequested -> "수정 요청 · 정족수 미달 ($distinctApprovedProviders/$requiredQuorum)"
        hasStaleShaInvalidation -> "커밋 변경 무효 · 재검토 필요 ($distinctApprovedProviders/$requiredQuorum)"
        hasAuthRevocation -> "권한 철회 무효 · 재검토 필요 ($distinctApprovedProviders/$requiredQuorum)"
        hasQuotaExhaustion -> "사용량 소진 보류 · 자동 승인 차단 ($distinctApprovedProviders/$requiredQuorum)"
        distinctApprovedProviders >= requiredQuorum -> "승인 미확정 ($distinctApprovedProviders/$requiredQuorum) · 자동 승인 차단"
        else -> "정족수 미달 ($distinctApprovedProviders/$requiredQuorum) · 자동 승인 차단"
    }

    fun concurrencyLabel(): String {
        val roundPart = if (round != null && maxRounds != null) " · 라운드 $round/$maxRounds" else ""
        val running = slots.count { it.effectiveStatus(headSha) == ParallelReviewSlotStatus.IN_PROGRESS }
        return "동시 한도 $maxParallel · 진행 중 $running/${slots.size}$roundPart"
    }
}
