package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ParallelReviewSlotStatus
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.AfBoardRunReviewDto
import com.agentflow.mobile.core.network.dto.AfBoardRunReviewSlotDto
import com.agentflow.mobile.core.network.dto.AfPrDto
import com.agentflow.mobile.core.network.dto.AfProjectStateDto
import com.agentflow.mobile.core.network.dto.AfRunDto
import com.agentflow.mobile.core.network.dto.AfStateDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.CapabilityEntryDto
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ParallelReviewMapperTest {

    private fun sampleAfState(review: AfBoardRunReviewDto, prSha: String = "abc1234"): AfStateDto = AfStateDto(
        projects = listOf(
            AfProjectStateDto(
                id = "proj-1",
                runs = listOf(AfRunDto(run = "run-c24", project = "proj-1", cardState = "PR_OPEN", review = review)),
                prs = listOf(AfPrDto(run = "run-c24", sha = prSha, url = "https://example.test/pr/1")),
            ),
        ),
    )

    @Test
    fun rejectsMissingAndUnknownSchemasEvenWithAvailableReview() {
        val missing = CapabilitiesSnapshotDto(
            items = mapOf("af.parallel_review" to CapabilityEntryDto(state = "available")),
        )
        assertFalse(ParallelReviewMapper.isParallelReviewAvailable(missing))
        assertFalse(ParallelReviewMapper.isParallelReviewAvailable(missing.copy(schema = 2)))
        assertTrue(ParallelReviewMapper.isParallelReviewAvailable(missing.copy(schema = 1)))
    }

    @Test
    fun hidesParallelReviewWhenCapabilityUnavailableOrAbsent() {
        assertFalse(ParallelReviewMapper.isParallelReviewAvailable(null))
        assertFalse(
            ParallelReviewMapper.isParallelReviewAvailable(
                CapabilitiesSnapshotDto(
                    schema = 1,
                    items = mapOf("af.parallel_review" to CapabilityEntryDto(state = "unavailable", reason = "disabled")),
                ),
            ),
        )
        assertTrue(
            ParallelReviewMapper.isParallelReviewAvailable(
                CapabilitiesSnapshotDto(
                    schema = 1,
                    items = mapOf("af.parallel_review" to CapabilityEntryDto(state = "available")),
                ),
            ),
        )

        val reviewDto = AfBoardRunReviewDto(
            floor = "cross_provider",
            independence = "cross_provider",
            required = 2,
            maxParallel = 2,
            slots = listOf(
                AfBoardRunReviewSlotDto(reviewer = "claude", verdict = "pass", sha = "abc1234"),
                AfBoardRunReviewSlotDto(reviewer = "codex", verdict = "pass", sha = "abc1234"),
            ),
        )
        val af = sampleAfState(reviewDto)

        val hiddenCards = DeskMappers.mapBoard(af, emptyList(), nowMs = 1_000L, parallelReviewAvailable = false)
        assertNull(hiddenCards.single().parallelReview)
        val hiddenTargets = DeskMappers.mapEvidenceTargets(af, emptyList(), parallelReviewAvailable = false)
        assertNull(hiddenTargets.single().parallelReview)

        val visibleCards = DeskMappers.mapBoard(af, emptyList(), nowMs = 1_000L, parallelReviewAvailable = true)
        assertNotNull(visibleCards.single().parallelReview)
        assertTrue(visibleCards.single().parallelReview!!.isQuorumSatisfied)
    }

    @Test
    fun boardAndEvidenceRequireAcceptedReviewEvenWhenEverySlotApproves() {
        val review = AfBoardRunReviewDto(
            floor = "cross_provider",
            required = 2,
            slots = listOf(
                AfBoardRunReviewSlotDto(reviewer = "claude", verdict = "approve"),
                AfBoardRunReviewSlotDto(reviewer = "codex", verdict = "approve"),
            ),
        )
        for (decision in listOf(null, "unknown", "single", "cross_provider")) {
            val af = sampleAfState(review.copy(independence = decision))
            val board = DeskMappers.mapBoard(af, emptyList(), 1_000L, parallelReviewAvailable = true)
            val detail = DeskMappers.mapEvidenceTargets(af, emptyList(), parallelReviewAvailable = true)
            val progress = requireNotNull(board.single().parallelReview)
            assertEquals(progress, detail.single().parallelReview)
            assertEquals(2, progress.distinctApprovedProviders)
            assertEquals("independence=$decision", decision == "cross_provider", progress.isQuorumSatisfied)
            val expected = if (decision == "cross_provider") "정족수 충족" else "승인 미확정"
            assertTrue(progress.quorumSummaryLabel().startsWith(expected))
        }
    }

    @Test
    fun singleReviewerRequiresAnAcceptedSingleReview() {
        val dto = AfBoardRunReviewDto(
            floor = "single",
            required = 1,
            slots = listOf(AfBoardRunReviewSlotDto(reviewer = "agy", verdict = "approve")),
        )
        val progress = requireNotNull(ParallelReviewMapper.mapRunReview("r", "p", "head", dto, true))
        assertFalse(progress.isQuorumSatisfied)
        assertTrue(progress.copy(independence = "single").isQuorumSatisfied)
        assertFalse(progress.copy(independence = "cross_provider").isQuorumSatisfied)
    }

    @Test
    fun enforcesThreeProviderSeparationSameProviderDedupStaleShaAndQuotaNeverAutoApprove() {
        val mixed = ParallelReviewMapper.mapRunReview(
            runId = "run-1",
            projectId = "proj-1",
            headSha = "new9999",
            dto = AfBoardRunReviewDto(
                floor = "cross_provider",
                required = 2,
                maxParallel = 3,
                round = 2,
                maxRounds = 3,
                slots = listOf(
                    AfBoardRunReviewSlotDto(reviewer = "claude", accountId = "acct-c1", modelRequested = "opus-5.5", verdict = "pass", sha = "old1111"),
                    AfBoardRunReviewSlotDto(reviewer = "codex", accountId = "acct-x1", modelRequested = "gpt-5.4", status = "quota_exhausted", reason = "5h_limit", nextCheckAt = "14:00"),
                    AfBoardRunReviewSlotDto(reviewer = "agy", accountId = "acct-a1", modelRequested = "gemini-4-neon", status = "in_progress"),
                ),
            ),
            parallelReviewAvailable = true,
        )!!

        assertEquals(3, mixed.slots.size)
        assertEquals("동시 한도 3 · 진행 중 1/3 · 라운드 2/3", mixed.concurrencyLabel())
        assertEquals(ParallelReviewSlotStatus.INVALIDATED_STALE_SHA, mixed.slots[0].effectiveStatus(mixed.headSha))
        assertEquals(ParallelReviewSlotStatus.QUOTA_EXHAUSTED, mixed.slots[1].effectiveStatus(mixed.headSha))
        assertEquals(ParallelReviewSlotStatus.IN_PROGRESS, mixed.slots[2].effectiveStatus(mixed.headSha))
        assertEquals(0, mixed.distinctApprovedProviders)
        assertTrue(mixed.hasStaleShaInvalidation)
        assertTrue(mixed.hasQuotaExhaustion)
        assertFalse(mixed.isQuorumSatisfied)

        val sameProviderTwice = ParallelReviewMapper.mapRunReview(
            runId = "run-2",
            projectId = "proj-1",
            headSha = "sha2222",
            dto = AfBoardRunReviewDto(
                floor = "cross_provider",
                required = 2,
                maxParallel = 2,
                slots = listOf(
                    AfBoardRunReviewSlotDto(reviewer = "claude", accountId = "acct-1", verdict = "pass", sha = "sha2222"),
                    AfBoardRunReviewSlotDto(reviewer = "claude", accountId = "acct-2", verdict = "pass", sha = "sha2222"),
                ),
            ),
            parallelReviewAvailable = true,
        )!!
        assertEquals(1, sameProviderTwice.distinctApprovedProviders)
        assertFalse(sameProviderTwice.isQuorumSatisfied)

        val revokedAndUnavailable = ParallelReviewMapper.mapRunReview(
            runId = "run-3",
            projectId = "proj-1",
            headSha = "sha3333",
            dto = AfBoardRunReviewDto(
                floor = "cross_provider",
                required = 2,
                slots = listOf(
                    AfBoardRunReviewSlotDto(reviewer = "claude", verdict = "pass", sha = "sha3333", invalidated = true, reason = "auth_revoked"),
                    AfBoardRunReviewSlotDto(reviewer = "codex", status = "unavailable"),
                ),
            ),
            parallelReviewAvailable = true,
        )!!
        assertEquals(ParallelReviewSlotStatus.INVALIDATED_AUTH_REVOKED, revokedAndUnavailable.slots[0].effectiveStatus("sha3333"))
        assertEquals(ParallelReviewSlotStatus.UNAVAILABLE, revokedAndUnavailable.slots[1].effectiveStatus("sha3333"))
        assertEquals(0, revokedAndUnavailable.distinctApprovedProviders)
        assertFalse(revokedAndUnavailable.isQuorumSatisfied)
    }

    @Test
    fun respectsExplicitChangesAndCompletedVerdicts() {
        val dto = AfBoardRunReviewDto(
            floor = "single",
            slots = listOf(
                AfBoardRunReviewSlotDto(reviewer = "a", status = "completed", verdict = "request-changes"),
                AfBoardRunReviewSlotDto(reviewer = "b", status = "request_changes"),
                AfBoardRunReviewSlotDto(reviewer = "c", status = "done", verdict = "pass"),
                AfBoardRunReviewSlotDto(reviewer = "d", status = "failed", verdict = "pass"),
                AfBoardRunReviewSlotDto(reviewer = "e", status = "unexpected", verdict = "pass"),
            ),
        )
        val review = ParallelReviewMapper.mapRunReview("r", "p", "head", dto, true)!!
        assertEquals(ParallelReviewSlotStatus.CHANGES_REQUESTED, review.slots[0].status)
        assertEquals(ParallelReviewSlotStatus.CHANGES_REQUESTED, review.slots[1].status)
        assertEquals(ParallelReviewSlotStatus.APPROVED, review.slots[2].status)
        assertEquals(ParallelReviewSlotStatus.FAILED, review.slots[3].status)
        assertEquals(ParallelReviewSlotStatus.UNAVAILABLE, review.slots[4].status)
        assertFalse(review.isQuorumSatisfied)
    }

    @Test
    fun missingProviderNeverContributesToQuorum() {
        val dto = AfBoardRunReviewDto(
            floor = "single",
            slots = listOf(
                AfBoardRunReviewSlotDto(reviewer = "", verdict = "pass"),
                AfBoardRunReviewSlotDto(reviewer = "Unknown", verdict = "pass"),
            ),
        )
        val review = ParallelReviewMapper.mapRunReview("r", "p", "head", dto, true)!!
        assertEquals(0, review.distinctApprovedProviders)
        assertFalse(review.isQuorumSatisfied)
        assertFalse(review.isSingleIndependence)
        assertFalse(review.copy(independence = "cross_provider").isSingleIndependence)
        assertTrue(review.copy(independence = "single").isSingleIndependence)
        assertEquals(1, review.maxParallel)
    }

    @Test
    fun deserializesNumericAndStringRetryAtWithoutFailingSnapshotDecode() {
        val json = NetworkModule.provideJson()
        val payload = """
            {
              "floor": "cross_provider",
              "required": 2,
              "max_parallel": 2,
              "slots": [
                {"reviewer": "codex", "status": "quota_exhausted", "retry_at": 1765588000},
                {"reviewer": "claude", "status": "quota_exhausted", "retry_at": 1765588000000},
                {"reviewer": "agy", "status": "quota_exhausted", "retry_at": "15:30"},
                {"reviewer": "codex", "status": "quota_exhausted", "retry_at": null}
              ]
            }
        """.trimIndent()
        val dto = json.decodeFromString(AfBoardRunReviewDto.serializer(), payload)
        val review = ParallelReviewMapper.mapRunReview("r-retry", "p-1", "sha1", dto, true)!!
        assertEquals("2025-12-13T01:06:40Z", review.slots[0].nextCheckAt)
        assertEquals("2025-12-13T01:06:40Z", review.slots[1].nextCheckAt)
        assertEquals("15:30", review.slots[2].nextCheckAt)
        assertNull(review.slots[3].nextCheckAt)
    }
}
