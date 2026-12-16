package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ReviewPolicyDraftsTest {

    private val claude = ReviewUnit("claude", usable = true, accountCount = 2, accountIds = listOf("acc-c1", "acc-c2"), accountLabels = listOf("Claude 개인", "Claude 팀"))
    private val codex = ReviewUnit("codex", usable = true, accountCount = 1, accountIds = null, accountLabels = listOf("default"))
    private val agy = ReviewUnit("agy", usable = false, reason = "not_pinned")

    private fun status(
        units: List<ReviewUnit> = listOf(claude, codex, agy),
        policy: ReviewPolicyDraft? = null,
        supportsPolicyConfig: Boolean = true,
    ) = ReviewConfigStatus(
        projectId = "p1",
        supportsReviewConfig = true,
        supportsPolicyConfig = supportsPolicyConfig,
        usableCount = units.count { it.usable },
        runnerMaxParallelCap = 3,
        revision = "rev-1",
        policy = policy,
        units = units,
        availableModels = mapOf(
            "claude" to listOf(ReviewModelOption("opus", "Opus", listOf("low", "medium", "high"), "high"), ReviewModelOption("haiku", "Haiku", emptyList())),
            "codex" to listOf(ReviewModelOption("astra", "Astra", listOf("medium", "high"), "medium")),
        ),
        supportsEffort = mapOf("claude" to true, "codex" to true, "agy" to false),
    )

    @Test
    fun emptyStatusSeedsOneSequentialSlotWithThreeRoundsAndFirstUsableAccount() {
        val draft = ReviewPolicyDrafts.fromStatus(status())
        assertEquals("rev-1", draft.revision)
        assertFalse(draft.parallel)
        assertEquals(3, draft.maxRounds)
        assertEquals(1, draft.slots.size)
        assertEquals(ReviewCandidate("claude", "acc-c1", "opus", "high"), draft.slots.single().primary)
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
    fun addSlotPrefersUnusedProviderAndRemoveNeverDropsLastSlot() {
        val s = status()
        val two = ReviewPolicyDrafts.addSlot(ReviewPolicyDrafts.fromStatus(s), s)
        assertEquals(listOf("slot-1", "slot-2"), two.slots.map { it.id })
        assertEquals("codex", two.slots[1].primary.provider)
        assertEquals("default", two.slots[1].primary.accountId)
        val three = ReviewPolicyDrafts.addSlot(two, s)
        assertEquals("claude", three.slots[2].primary.provider)
        assertEquals("acc-c2", three.slots[2].primary.accountId)
        val one = ReviewPolicyDrafts.removeSlot(ReviewPolicyDrafts.removeSlot(three, 2), 1)
        assertEquals(1, one.slots.size)
        assertEquals(one, ReviewPolicyDrafts.removeSlot(one, 0))
    }

    @Test
    fun backupsKeepExplicitOwnerOrderAndSkipAlreadyUsedCandidates() {
        val s = status()
        val base = ReviewPolicyDrafts.fromStatus(s)
        val withTwo = ReviewPolicyDrafts.addBackup(ReviewPolicyDrafts.addBackup(base, 0, s), 0, s)
        assertEquals(listOf("claude:acc-c2", "codex:default"), withTwo.slots[0].backups.map { "${it.provider}:${it.accountId}" })
        val moved = ReviewPolicyDrafts.moveBackup(withTwo, 0, 1, ReviewDirection.UP)
        assertEquals(listOf("codex", "claude"), moved.slots[0].backups.map { it.provider })
        assertEquals(moved, ReviewPolicyDrafts.moveBackup(moved, 0, 0, ReviewDirection.UP))
        val removed = ReviewPolicyDrafts.removeBackup(moved, 0, 0)
        assertEquals(listOf("claude"), removed.slots[0].backups.map { it.provider })
    }

    @Test
    fun changingProviderResetsCandidateAndUnsupportedEffortIsDropped() {
        val s = status()
        val primary = ReviewPolicyDrafts.fromStatus(s).slots[0].primary
        val switched = ReviewPolicyDrafts.patchCandidate(primary, s, provider = "codex")
        assertEquals(ReviewCandidate("codex", "default", "astra", "medium"), switched)
        val noEffortModel = ReviewPolicyDrafts.patchCandidate(primary, s, model = "haiku")
        assertEquals(ReviewCandidate("claude", "acc-c1", "haiku", null), noEffortModel)
        val accountOnly = ReviewPolicyDrafts.patchCandidate(primary, s, accountId = "acc-c2")
        assertEquals(ReviewCandidate("claude", "acc-c2", "opus", "high"), accountOnly)
        assertEquals(primary.copy(effort = null), ReviewPolicyDrafts.patchCandidate(primary, s, effort = "ultra"))
        assertEquals(emptyList<String>(), ReviewPolicyDrafts.effortsFor(s, "agy", null))
    }

    @Test
    fun maxRoundsIsIndependentOfReviewerCountAndClampedToServerCaps() {
        val s = status()
        val draft = ReviewPolicyDrafts.fromStatus(s)
        assertEquals(1, ReviewPolicyDrafts.setMaxRounds(draft, s, 0).maxRounds)
        assertEquals(2, ReviewPolicyDrafts.setMaxRounds(draft, s, 2).maxRounds)
        assertEquals(3, ReviewPolicyDrafts.setMaxRounds(draft, s, 4).maxRounds)
        assertEquals(1, ReviewPolicyDrafts.setMaxRounds(draft, s, 2).slots.size)
    }

    @Test
    fun subscriptionTiersCountAccountsNotProviders() {
        assertEquals(ReviewSubscriptionTier.ZERO, ReviewPolicyDrafts.subscriptionSummary(ReviewPolicyDrafts.usableSubscriptionCount(status(units = listOf(agy)))).tier)
        assertEquals(ReviewSubscriptionTier.SINGLE, ReviewPolicyDrafts.subscriptionSummary(ReviewPolicyDrafts.usableSubscriptionCount(status(units = listOf(codex, agy)))).tier)
        assertEquals(3, ReviewPolicyDrafts.usableSubscriptionCount(status()))
        assertEquals(ReviewSubscriptionTier.MULTI, ReviewPolicyDrafts.subscriptionSummary(3).tier)
        assertEquals(0, ReviewPolicyDrafts.usableSubscriptionCount(status(units = listOf(claude.copy(accountIds = emptyList())))))
    }

    @Test
    fun singleSlotConcurrencyNoteSaysOneRegardlessOfParallelToggle() {
        val draft = ReviewPolicyDrafts.setParallel(ReviewPolicyDrafts.fromStatus(status()), true)
        assertTrue(ReviewPolicyDrafts.concurrencyNote(draft).contains("실제 동시성 1"))
        val two = ReviewPolicyDrafts.addSlot(draft, status())
        assertFalse(ReviewPolicyDrafts.concurrencyNote(two).contains("실제 동시성 1"))
        assertTrue(ReviewPolicyDrafts.concurrencyNote(two.copy(parallel = false)).contains("순차"))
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
    }

    @Test
    fun accountBlockersFlagExplicitEmptyAllowlistAndBlankAccount() {
        val s = status(units = listOf(claude.copy(accountIds = emptyList(), accountCount = 0)))
        val draft = ReviewPolicyDrafts.fromStatus(s)
        assertEquals("", draft.slots[0].primary.accountId)
        assertEquals(listOf("slot-1 (claude)"), ReviewPolicyDrafts.accountBlockers(draft, s))
        assertEquals(emptyList<String>(), ReviewPolicyDrafts.accountBlockers(ReviewPolicyDrafts.fromStatus(status()), status()))
    }

    @Test
    fun lifecycleBadgesDistinguishLimitsCancelAuthLossFailoverHoldReauthAndResume() {
        fun kinds(
            unit: ReviewUnit = claude,
            accounts: List<ReviewAccountState> = emptyList(),
            windows: List<ReviewLimitWindow> = emptyList(),
            attempts: List<ReviewAttemptSignal> = emptyList(),
        ) = ReviewPolicyDrafts.lifecycleBadges(unit, accounts, windows, attempts).map { it.kind }

        assertEquals(listOf(ReviewLifecycleKind.RESUME), kinds())
        assertEquals(
            listOf(ReviewLifecycleKind.QUOTA_5H, ReviewLifecycleKind.QUOTA_WEEKLY),
            kinds(windows = listOf(
                ReviewLimitWindow("claude", "five_hour", "limited", 100.0, "2026-12-16T05:00:00Z"),
                ReviewLimitWindow("claude", "weekly", "warning", 85.0),
                ReviewLimitWindow("claude", "weekly_opus", "limited", stale = true),
                ReviewLimitWindow("codex", "5h", "limited"),
            )),
        )
        assertEquals(listOf(ReviewLifecycleKind.CANCELLED), kinds(accounts = listOf(ReviewAccountState("acc-c1", "claude", enabled = true, archived = true))))
        assertEquals(listOf(ReviewLifecycleKind.AUTH_LOST), kinds(unit = claude.copy(loggedIn = false, usable = false, reason = "logged_out")))
        assertEquals(listOf(ReviewLifecycleKind.AUTH_LOST), kinds(accounts = listOf(ReviewAccountState("acc-c1", "claude-code", true, false, "needs_login"))))
        assertEquals(listOf(ReviewLifecycleKind.REAUTH), kinds(accounts = listOf(ReviewAccountState("acc-c1", "claude", true, false, "expiring"))))
        assertEquals(listOf(ReviewLifecycleKind.FAILING_OVER), kinds(attempts = listOf(ReviewAttemptSignal("claude", "failover", null))))
        assertEquals(listOf(ReviewLifecycleKind.HELD), kinds(attempts = listOf(ReviewAttemptSignal("claude", null, "hold_quota"))))
        assertEquals(listOf(ReviewLifecycleKind.CANCELLED), kinds(attempts = listOf(ReviewAttemptSignal("claude", "cancelled", null))))
        assertEquals(listOf(ReviewLifecycleKind.RESUME), kinds(attempts = listOf(ReviewAttemptSignal("codex", "failover", null))))
        val unavailable = ReviewPolicyDrafts.lifecycleBadges(agy, emptyList(), emptyList(), emptyList()).single()
        assertEquals(ReviewLifecycleKind.UNAVAILABLE, unavailable.kind)
        assertTrue(unavailable.detail.contains("고정되지 않아"))
    }

    @Test
    fun errorsSeparateConflictsFromOldKitAndKeepServerMessage() {
        val conflict = ReviewPolicyDrafts.describeError("review_revision_conflict", "rev-1 != rev-2")
        assertTrue(conflict.isConflict)
        assertTrue(conflict.detail.contains("덮어쓰지 않고"))
        val stack = ReviewPolicyDrafts.describeError("stack_conflict", "x")
        assertTrue(stack.isConflict)
        val old = ReviewPolicyDrafts.describeError("kit_too_old", "Project kit lacks afdesk/9")
        assertTrue(old.isKitTooOld)
        assertFalse(old.isConflict)
        assertTrue(old.detail.contains("Project kit lacks afdesk/9"))
        assertTrue(ReviewPolicyDrafts.describeError("review_policy_required", "m").isKitTooOld)
        assertEquals("리뷰 정책을 저장하지 못했습니다", ReviewPolicyDrafts.describeError("weird", "m").title)
    }
}
