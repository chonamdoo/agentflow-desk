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
    fun accountOptionsNeverInventDefaultAndOnlyUseLabelsWhenAligned() {
        assertEquals(emptyList<ReviewAccountOption>(), ReviewPolicyDrafts.accountOptions(null))
        assertEquals(emptyList<ReviewAccountOption>(), ReviewPolicyDrafts.accountOptions(claude.copy(accountIds = null)))
        assertEquals(listOf("Claude 개인", "Claude 팀"), ReviewPolicyDrafts.accountOptions(claude).map { it.label })
        val partial = claude.copy(accountIds = listOf("acc-c1", "acc-c2"), accountLabels = listOf("Claude 팀"))
        assertEquals(listOf(ReviewAccountOption("acc-c1", "acc-c1"), ReviewAccountOption("acc-c2", "acc-c2")), ReviewPolicyDrafts.accountOptions(partial))
        val absent = status(units = listOf(claude.copy(accountIds = null)))
        val draft = ReviewPolicyDrafts.addSlot(ReviewPolicyDrafts.fromStatus(absent), absent)
        assertEquals("", draft.slots.single().primary.accountId)
        assertEquals(listOf("slot-1 (claude)"), ReviewPolicyDrafts.accountBlockers(draft, absent))
        val revoked = ReviewPolicyDraft("rev-1", false, 3, listOf(ReviewPolicySlot("a", ReviewCandidate("claude", "acc-gone"))))
        assertEquals(listOf("a (claude)"), ReviewPolicyDrafts.accountBlockers(revoked, status()))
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
        val two = ReviewPolicyDrafts.addSlot(seeded(s), s)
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
        val base = seeded(s)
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
        val primary = seeded(s).slots[0].primary
        val switched = ReviewPolicyDrafts.patchCandidate(primary, s, provider = "codex")
        assertEquals(ReviewCandidate("codex", "default", "astra", "medium"), switched)
        val noEffortModel = ReviewPolicyDrafts.patchCandidate(primary, s, model = "haiku")
        assertEquals(ReviewCandidate("claude", "acc-c1", "haiku", null), noEffortModel)
        val accountOnly = ReviewPolicyDrafts.patchCandidate(primary, s, accountId = "acc-c2")
        assertEquals(ReviewCandidate("claude", "acc-c2", "opus", "high"), accountOnly)
        assertEquals(primary.copy(effort = null), ReviewPolicyDrafts.patchCandidate(primary, s, effort = "ultra"))
        assertEquals(emptyList<String>(), ReviewPolicyDrafts.effortsFor(s, "agy", null))
        assertEquals(emptyList<String>(), ReviewPolicyDrafts.effortsFor(s, "claude", "unknown-model"))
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
    fun subscriptionTiersCountAccountsNotProviders() {
        assertEquals(ReviewSubscriptionTier.ZERO, ReviewPolicyDrafts.subscriptionSummary(ReviewPolicyDrafts.usableSubscriptionCount(status(units = listOf(agy)))).tier)
        assertEquals(ReviewSubscriptionTier.SINGLE, ReviewPolicyDrafts.subscriptionSummary(ReviewPolicyDrafts.usableSubscriptionCount(status(units = listOf(codex, agy)))).tier)
        assertEquals(3, ReviewPolicyDrafts.usableSubscriptionCount(status()))
        assertEquals(ReviewSubscriptionTier.MULTI, ReviewPolicyDrafts.subscriptionSummary(3).tier)
        assertEquals(0, ReviewPolicyDrafts.usableSubscriptionCount(status(units = listOf(claude.copy(accountIds = emptyList())))))
        assertEquals(0, ReviewPolicyDrafts.usableSubscriptionCount(status(units = listOf(claude.copy(accountIds = null)))))
        assertFalse(ReviewPolicyDrafts.parallelSelectable(status(units = listOf(agy))))
        assertTrue(ReviewPolicyDrafts.parallelSelectable(status(units = listOf(codex))))
    }

    @Test
    fun singleSlotConcurrencyNoteSaysOneRegardlessOfParallelToggle() {
        val draft = ReviewPolicyDrafts.setParallel(seeded(), true)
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
        val missing = ReviewPolicyDrafts.lockReasons(status().copy(parseIssues = listOf("required 값이 없습니다")))
        assertTrue(missing.single().contains("required 값이 없습니다"))
        assertEquals("독립 제공자 미확인 / 정족수 미확인 (하한 미확인)", ReviewPolicyDrafts.quorumLabel(status().copy(floor = null, required = null, independentProviderCount = null)))
    }

    @Test
    fun accountBlockersFlagExplicitEmptyAllowlistAndBlankAccount() {
        val s = status(units = listOf(claude.copy(accountIds = emptyList(), accountCount = 0)))
        val draft = seeded(s)
        assertEquals("", draft.slots[0].primary.accountId)
        assertEquals(listOf("slot-1 (claude)"), ReviewPolicyDrafts.accountBlockers(draft, s))
        assertEquals(emptyList<String>(), ReviewPolicyDrafts.accountBlockers(seeded(), status()))
    }

    @Test
    fun lifecycleBadgesDistinguishLimitsCancelAuthLossFailoverHoldReauthAndResume() {
        fun kinds(
            unit: ReviewUnit = claude,
            accounts: List<ReviewAccountState> = emptyList(),
            windows: List<ReviewLimitWindow> = emptyList(),
            attempts: List<ReviewAttemptSignal> = emptyList(),
        ) = ReviewPolicyDrafts.lifecycleBadges(unit, accounts, windows, attempts, directory).map { it.kind }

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

    @Test
    fun windowBadgesClassifyEveryServerWindowStatus() {
        fun badge(status: String, stale: Boolean = false) = ReviewPolicyDrafts.windowBadge(ReviewLimitWindow("claude", "five_hour", status, 90.0, stale = stale))
        assertEquals(null, badge("ok"))
        assertEquals("5시간 한도 소진" to StatusTone.FAILED, badge("limited")?.let { it.label to it.tone })
        assertEquals("5시간 한도 제한" to StatusTone.FAILED, badge("restricted")?.let { it.label to it.tone })
        assertEquals("5시간 한도 임박" to StatusTone.NEEDS, badge("warning")?.let { it.label to it.tone })
        assertEquals("5시간 정보 만료" to StatusTone.IDLE, badge("expired")?.let { it.label to it.tone })
        assertEquals("5시간 정보 오래됨" to StatusTone.IDLE, badge("limited", stale = true)?.let { it.label to it.tone })
        assertEquals("5시간 정보 오래됨" to StatusTone.IDLE, badge("ok", stale = true)?.let { it.label to it.tone })
        assertEquals("5시간 한도 상태 미확인" to StatusTone.IDLE, badge("mystery")?.let { it.label to it.tone })
        assertEquals("주간 한도 제한", ReviewPolicyDrafts.windowBadge(ReviewLimitWindow("claude", "weekly", "restricted"))?.label)
        assertEquals(null, ReviewPolicyDrafts.windowBadge(ReviewLimitWindow("claude", "monthly", "limited")))
    }

    @Test
    fun errorsSeparateConflictsFromOldKitAndHideTheEnglishServerMessage() {
        val conflict = ReviewPolicyDrafts.describeError("review_revision_conflict", "rev-1 != rev-2")
        assertTrue(conflict.isConflict)
        assertTrue(conflict.detail.contains("덮어쓰지 않고"))
        val stack = ReviewPolicyDrafts.describeError("stack_conflict", "x")
        assertTrue(stack.isConflict)
        val old = ReviewPolicyDrafts.describeError("kit_too_old", "Project kit lacks afdesk/9")
        assertTrue(old.isKitTooOld)
        assertFalse(old.isConflict)
        assertEquals("프로젝트 kit에 afdesk/9 지원이 필요합니다.", old.detail)
        assertTrue(ReviewPolicyDrafts.describeError("review_policy_required", "m").isKitTooOld)
        assertEquals("리뷰 정책을 저장하지 못했습니다", ReviewPolicyDrafts.describeError("weird", "m").title)
    }
}
