package com.agentflow.mobile.core.model

import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ReviewPolicyDraftsTest {
    private val directory = ProviderDirectory(
        persistentListOf(
            ProviderEntry(ProviderId("claude"), "Claude", persistentListOf("claude-code")),
            ProviderEntry(ProviderId("aurora"), "오로라", persistentListOf("aurora-cli")),
        ),
    )
    private val claude = ReviewUnit("claude", usable = true, accountCount = 2, accountIds = listOf("acc-c1", "acc-c2"), accountLabels = listOf("Claude 개인", "Claude 팀"))
    private val codex = ReviewUnit("codex", usable = true, accountCount = 1, accountIds = listOf("default"), accountLabels = emptyList())
    private val agy = ReviewUnit("agy", usable = false, reason = "not_pinned")

    private fun status(
        units: List<ReviewUnit> = listOf(claude, codex, agy),
        policy: ReviewPolicyDraft? = null,
        supportsPolicyConfig: Boolean = true,
    ) = ReviewConfigStatus(
        projectId = "p1",
        supportsReviewConfig = true,
        supportsPolicyConfig = supportsPolicyConfig,
        floor = "cross_provider",
        required = 2,
        usableCount = units.count { it.usable },
        runnerMaxParallelCap = 3,
        effectiveMaxParallel = 1,
        independentProviderCount = 0,
        minRoundsCap = 1,
        maxRoundsCap = 3,
        revision = "rev-1",
        policy = policy,
        units = units,
        availableModels = mapOf(
            "claude" to listOf(ReviewModelOption("opus", "Opus", listOf("low", "medium", "high"), "high"), ReviewModelOption("haiku", "Haiku", emptyList())),
            "codex" to listOf(ReviewModelOption("astra", "Astra", listOf("medium", "high"), "medium")),
        ),
        supportsEffort = mapOf("claude" to true, "codex" to true, "agy" to false),
    )

    private fun seeded(s: ReviewConfigStatus = status()) = ReviewPolicyDrafts.addSlot(ReviewPolicyDrafts.fromStatus(s), s)

    @Test
    fun emptyStatusInventsNoSlotAndOwnerAddsFirstUsableAccountExplicitly() {
        val baseline = ReviewPolicyDrafts.fromStatus(status())
        assertEquals("rev-1", baseline.revision)
        assertFalse(baseline.parallel)
        assertEquals(3, baseline.maxRounds)
        assertEquals(emptyList<ReviewPolicySlot>(), baseline.slots)
        assertEquals(ReviewCandidate("claude", "acc-c1", "opus", "high"), seeded().slots.single().primary)
        val unknownCaps = status().copy(minRoundsCap = null, maxRoundsCap = null)
        assertEquals(0, ReviewPolicyDrafts.fromStatus(unknownCaps).maxRounds)
        assertEquals(emptyList<Int>(), ReviewPolicyDrafts.roundOptions(unknownCaps))
    }

    @Test
    fun declaredSlotsPickAccountOnlyWhenServerAllowsExactlyOne() {
        val s = status().copy(declaredSlots = listOf(ReviewDeclaredSlot("claude"), ReviewDeclaredSlot("codex")))
        assertEquals(listOf("", "default"), ReviewPolicyDrafts.fromStatus(s).slots.map { it.primary.accountId })
    }

    @Test
    fun existingPolicyIsReturnedWithServerRevisionAndClampedRounds() {
        val saved = ReviewPolicyDraft("rev-old", true, 9, listOf(ReviewPolicySlot("a", ReviewCandidate("codex", "default"))))
        val draft = ReviewPolicyDrafts.fromStatus(status(policy = saved))
        assertEquals("rev-1", draft.revision)
        assertEquals(3, draft.maxRounds)
        assertTrue(draft.parallel)
        assertEquals("a", draft.slots.single().id)
    }

    @Test
    fun maxRoundsIsIndependentOfReviewerCountAndClampedToServerCaps() {
        val s = status()
        val draft = seeded(s)
        assertEquals(1, ReviewPolicyDrafts.setMaxRounds(draft, s, 0).maxRounds)
        assertEquals(2, ReviewPolicyDrafts.setMaxRounds(draft, s, 2).maxRounds)
        assertEquals(3, ReviewPolicyDrafts.setMaxRounds(draft, s, 4).maxRounds)
        assertEquals(1, ReviewPolicyDrafts.setMaxRounds(draft, s, 2).slots.size)
    }

    @Test
    fun lockReasonsCoverOldKitZeroSubscriptionsStackConflictAndParseError() {
        val reasons = ReviewPolicyDrafts.lockReasons(
            status(units = listOf(agy), supportsPolicyConfig = false).copy(usableCount = 0, stackConflict = true, policyParseError = "missing slots"),
        )
        assertEquals(4, reasons.size)
        assertTrue(reasons[0].contains("afdesk/9"))
        assertTrue(reasons[3].contains("missing slots"))
        assertEquals(emptyList<String>(), ReviewPolicyDrafts.lockReasons(status()))
        val missing = ReviewPolicyDrafts.lockReasons(status().copy(parseIssues = listOf("required 값이 없습니다")))
        assertTrue(missing.single().contains("required 값이 없습니다"))
        assertEquals("독립 제공자 미확인 / 정족수 미확인 (하한 미확인)", ReviewPolicyDrafts.quorumLabel(status().copy(floor = null, required = null, independentProviderCount = null)))
    }

    @Test
    fun aNewProviderIsMatchedByTheAliasTheServerGives() {
        val aurora = ReviewUnit("aurora", usable = true, accountCount = 2, accountIds = listOf("a1", "a2"))
        val models = listOf(ReviewModelOption("north", "North", listOf("low"), "low"))
        val bare = status(units = listOf(aurora, codex)).copy(availableModels = mapOf("aurora" to models), supportsEffort = mapOf("aurora" to true))
        val known = bare.copy(providers = directory)
        assertEquals(aurora, ReviewPolicyDrafts.unitFor(known, "Aurora-CLI"))
        assertEquals(models, ReviewPolicyDrafts.modelsFor(known, "aurora-cli"))
        assertEquals(null, ReviewPolicyDrafts.unitFor(bare, "aurora-cli"))
        val lost = listOf(ReviewAccountState("a1", "aurora-cli", true, false, "needs_login"))
        fun kinds(providers: ProviderDirectory) = ReviewPolicyDrafts.lifecycleBadges(aurora, lost, emptyList(), emptyList(), providers).map { it.kind }
        assertEquals(listOf(ReviewLifecycleKind.AUTH_LOST), kinds(directory))
        assertEquals(listOf(ReviewLifecycleKind.RESUME), kinds(ProviderDirectory()))
    }
}
