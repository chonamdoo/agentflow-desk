package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.runtime.collectAsState
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ReviewAttemptSignal
import com.agentflow.mobile.core.model.ReviewCandidate
import com.agentflow.mobile.core.model.ReviewConfigStatus
import com.agentflow.mobile.core.model.ReviewModelOption
import com.agentflow.mobile.core.model.ReviewPolicyDraft
import com.agentflow.mobile.core.model.ReviewPolicyDrafts
import com.agentflow.mobile.core.model.ReviewPolicySlot
import com.agentflow.mobile.core.model.ReviewUnit
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.ReviewConfigContext
import com.agentflow.mobile.domain.repository.ReviewConfigOverview
import com.agentflow.mobile.domain.repository.ReviewConfigRepository
import com.agentflow.mobile.domain.repository.ReviewProjectOption
import com.agentflow.mobile.domain.repository.ReviewSaveOutcome
import com.agentflow.mobile.ui.screens.CodeReviewSettingsScreen
import com.agentflow.mobile.ui.screens.SettingsArea
import com.agentflow.mobile.ui.screens.SettingsIndex
import com.agentflow.mobile.ui.screens.SettingsPage
import com.agentflow.mobile.viewmodel.ReviewConfigViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class CodeReviewSettingsScreenTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private val host = HostProfile(
        id = "h1",
        displayName = "desk.local",
        baseUrl = "https://desk.tail.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
    )

    private val claude = ReviewUnit("claude", usable = true, loggedIn = true, accountCount = 2, accountIds = listOf("acc-c1", "acc-c2"), accountLabels = listOf("Claude 개인", "Claude 팀"))
    private val codex = ReviewUnit("codex", usable = true, loggedIn = true, accountCount = 1, accountLabels = listOf("default"))

    private fun status(
        units: List<ReviewUnit> = listOf(claude, codex),
        revision: String? = "rev-1",
        policy: ReviewPolicyDraft? = null,
        supportsPolicyConfig: Boolean = true,
        effective: Int = 1,
    ) = ReviewConfigStatus(
        projectId = "p1",
        supportsReviewConfig = true,
        supportsPolicyConfig = supportsPolicyConfig,
        usableCount = units.count { it.usable },
        runnerMaxParallelCap = 3,
        effectiveMaxParallel = effective,
        independentProviderCount = policy?.slots?.map { it.primary.provider }?.distinct()?.size ?: 0,
        revision = revision,
        policy = policy,
        units = units,
        availableModels = mapOf("claude" to listOf(ReviewModelOption("opus", "Opus", listOf("low", "high"), "high"))),
        supportsEffort = mapOf("claude" to true),
    )

    private class FakeRepo(
        var capability: Boolean = true,
        var statuses: ArrayDeque<ReviewConfigStatus>,
        var outcomes: ArrayDeque<ReviewSaveOutcome> = ArrayDeque(),
        val attempts: List<ReviewAttemptSignal> = emptyList(),
    ) : ReviewConfigRepository {
        val loads = mutableListOf<Pair<String, Boolean>>()
        val saves = mutableListOf<ReviewPolicyDraft>()
        override suspend fun overview(host: HostProfile) = Result.success(
            ReviewConfigOverview(capability, if (capability) null else "disabled", listOf(ReviewProjectOption("p1", "Alpha")), mapOf("p1" to attempts)),
        )
        override suspend fun load(host: HostProfile, projectId: String, refresh: Boolean): Result<ReviewConfigContext> {
            loads += projectId to refresh
            val next = if (statuses.size > 1) statuses.removeFirst() else statuses.first()
            return Result.success(ReviewConfigContext(next))
        }
        override suspend fun save(host: HostProfile, projectId: String, draft: ReviewPolicyDraft): Result<ReviewSaveOutcome> {
            saves += draft
            return Result.success(outcomes.removeFirst())
        }
    }

    private fun render(repo: FakeRepo, writable: Boolean = true): ReviewConfigViewModel {
        val vm = ReviewConfigViewModel(repo)
        vm.bind(host, writable)
        composeRule.setContent {
            AgentFlowTheme {
                val state by vm.state.collectAsState()
                CodeReviewSettingsScreen(state, vm, connected = true, onBack = {}, onOpenPairing = {})
            }
        }
        composeRule.waitForIdle()
        return vm
    }

    private fun scrollTo(tag: String) {
        composeRule.onNodeWithTag("code-review-settings").performScrollToNode(hasTestTag(tag))
    }

    @Test
    fun settingsIndexListsCodeReviewUnderWorkspace() {
        var opened: SettingsPage? = null
        composeRule.setContent { AgentFlowTheme { SettingsIndex("", {}, {}, { opened = it }) } }
        composeRule.onNodeWithTag("code-review-settings", useUnmergedTree = true).assertDoesNotExist()
        composeRule.onNode(hasScrollAction()).performScrollToNode(hasText("코드 리뷰"))
        composeRule.onNodeWithText("코드 리뷰").performClick()
        assertEquals(SettingsPage.REVIEW, opened)
        assertEquals(SettingsArea.WORKSPACE, SettingsPage.REVIEW.area)
    }

    @Test
    fun capabilityOffLocksScreenWithoutReadingOrWritingPolicy() {
        val repo = FakeRepo(capability = false, statuses = ArrayDeque(listOf(status())))
        render(repo)
        composeRule.onNodeWithTag("code-review-capability-locked").assertIsDisplayed()
        composeRule.onNodeWithText("af.parallel_review", substring = true).assertIsDisplayed()
        composeRule.onNodeWithTag("code-review-save").assertDoesNotExist()
        composeRule.onNodeWithTag("code-review-parallel").assertDoesNotExist()
        assertTrue(repo.loads.isEmpty())
        assertTrue(repo.saves.isEmpty())
    }

    @Test
    fun singleSubscriptionShowsSingleSlotConcurrencyOneAndQuorumFromServer() {
        render(FakeRepo(statuses = ArrayDeque(listOf(status(units = listOf(codex))))))
        composeRule.onNodeWithTag("code-review-subscription-single", useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithText("1 (실행기 상한 3)").assertIsDisplayed()
        composeRule.onNodeWithText("독립 제공자 0 / 정족수 2 (교차 제공자 하한)").assertIsDisplayed()
        scrollTo("code-review-concurrency-note")
        composeRule.onNodeWithText("실제 동시성 1로 실행됩니다", substring = true).assertIsDisplayed()
        composeRule.onNodeWithTag("code-review-parallel").assertIsOff()
    }

    @Test
    fun oldKitAndZeroSubscriptionsLockEditingAndNeverReportSaved() {
        val unusable = ReviewUnit("agy", usable = false, reason = "not_pinned")
        val repo = FakeRepo(statuses = ArrayDeque(listOf(status(units = listOf(unusable), supportsPolicyConfig = false))))
        val vm = render(repo)
        composeRule.onNodeWithTag("code-review-subscription-zero", useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithTag("code-review-lock-reasons").assertIsDisplayed()
        composeRule.onNodeWithText("afdesk/9", substring = true).assertIsDisplayed()
        scrollTo("code-review-parallel")
        composeRule.onNodeWithTag("code-review-parallel").assertIsNotEnabled()
        vm.setParallel(true)
        vm.addSlot()
        vm.save()
        assertTrue(repo.saves.isEmpty())
        scrollTo("code-review-save")
        composeRule.onNodeWithTag("code-review-save").assertIsNotEnabled()
        composeRule.onNodeWithTag("code-review-saved").assertDoesNotExist()
        scrollTo("code-review-unit-agy")
        composeRule.onNodeWithText("사용 불가").assertIsDisplayed()
    }

    @Test
    fun multiSubscriptionEditsParallelRoundsSlotsAndOrderedBackupsThenSavesServerResult() {
        val savedPolicy = ReviewPolicyDraft(
            "rev-2", true, 2,
            listOf(
                ReviewPolicySlot("slot-1", ReviewCandidate("claude", "acc-c1", "opus", "high"), listOf(ReviewCandidate("codex", "default"), ReviewCandidate("claude", "acc-c2", "opus", "high"))),
                ReviewPolicySlot("slot-2", ReviewCandidate("codex", "default")),
            ),
        )
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status())),
            outcomes = ArrayDeque(listOf(ReviewSaveOutcome.Saved(status(revision = "rev-2", policy = savedPolicy, effective = 2)))),
            attempts = listOf(ReviewAttemptSignal("codex", "failover", null)),
        )
        val vm = render(repo)
        composeRule.onNodeWithTag("code-review-subscription-multi", useUnmergedTree = true).assertIsDisplayed()
        scrollTo("code-review-parallel")
        composeRule.onNodeWithTag("code-review-parallel").performClick()
        composeRule.onNodeWithTag("code-review-parallel").assertIsOn()
        composeRule.onNodeWithTag("code-review-max-rounds").performClick()
        composeRule.onNodeWithTag("code-review-option-2").performClick()
        composeRule.onNodeWithText("2회 · 리뷰어 수와 별도 (1~3)").assertIsDisplayed()
        scrollTo("code-review-add-slot")
        composeRule.onNodeWithTag("code-review-add-slot").performClick()
        scrollTo("code-review-add-slot")
        composeRule.onNodeWithTag("code-review-add-slot").performClick()
        assertEquals(3, vm.state.value.draft?.slots?.size)
        scrollTo("code-review-slot-2-remove")
        composeRule.onNodeWithTag("code-review-slot-2-remove").performClick()
        scrollTo("code-review-slot-0-add-backup")
        composeRule.onNodeWithTag("code-review-slot-0-add-backup").performClick()
        scrollTo("code-review-slot-0-add-backup")
        composeRule.onNodeWithTag("code-review-slot-0-add-backup").performClick()
        assertEquals(listOf("claude:acc-c2", "codex:default"), vm.state.value.draft!!.slots[0].backups.map { "${it.provider}:${it.accountId}" })
        vm.moveBackup(0, 1, com.agentflow.mobile.core.model.ReviewDirection.UP)
        composeRule.waitForIdle()
        scrollTo("code-review-slot-0-backup-0-account")
        composeRule.onNodeWithTag("code-review-slot-0-backup-0-provider").assertIsDisplayed()
        scrollTo("code-review-unit-codex")
        composeRule.onNodeWithText("대체 중").assertIsDisplayed()
        scrollTo("code-review-save")
        composeRule.onNodeWithTag("code-review-save").assertIsEnabled().performClick()
        composeRule.waitForIdle()

        val sent = repo.saves.single()
        assertEquals("rev-1", sent.revision)
        assertTrue(sent.parallel)
        assertEquals(2, sent.maxRounds)
        assertEquals(listOf("slot-1", "slot-2"), sent.slots.map { it.id })
        assertEquals(listOf("codex", "claude"), sent.slots[0].backups.map { it.provider })
        assertEquals("codex", sent.slots[1].primary.provider)
        val state = vm.state.value
        assertEquals("rev-2", state.savedRevision)
        assertEquals(ReviewPolicyDrafts.fromStatus(state.context!!.status), state.draft)
        assertTrue(!state.dirty)
        scrollTo("code-review-effective-parallel")
        composeRule.onNodeWithText("2 (실행기 상한 3)").assertIsDisplayed()
        scrollTo("code-review-saved")
        composeRule.onNodeWithText("서버가 확인한 정책 판: rev-2").assertIsDisplayed()
    }

    @Test
    fun revisionConflictKeepsDraftUntilOwnerReloadsLatest() {
        val latest = ReviewPolicyDraft("rev-9", false, 1, listOf(ReviewPolicySlot("remote", ReviewCandidate("codex", "default"))))
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status(), status(revision = "rev-9", policy = latest))),
            outcomes = ArrayDeque(listOf(ReviewSaveOutcome.Rejected(ReviewPolicyDrafts.describeError("review_revision_conflict", "rev-1 != rev-9")))),
        )
        val vm = render(repo)
        vm.setParallel(true)
        vm.setMaxRounds(1)
        vm.save()
        composeRule.waitForIdle()
        assertEquals(1, repo.saves.size)
        val kept = vm.state.value.draft!!
        assertTrue(kept.parallel)
        assertEquals("rev-1", kept.revision)
        assertNull(vm.state.value.savedRevision)
        scrollTo("code-review-save-error")
        composeRule.onNodeWithText("다른 기기나 세션에서 리뷰 정책이 먼저 변경되었습니다").assertIsDisplayed()
        vm.save()
        assertEquals(1, repo.saves.size)
        scrollTo("code-review-reload-latest")
        composeRule.onNodeWithTag("code-review-reload-latest").performClick()
        composeRule.waitForIdle()
        assertEquals(listOf("p1" to false, "p1" to true), repo.loads)
        assertEquals(latest, vm.state.value.draft)
        assertNull(vm.state.value.saveError)
    }

    @Test
    fun readOnlyDeviceShowsPolicyWithoutWriteControls() {
        val repo = FakeRepo(statuses = ArrayDeque(listOf(status())))
        val vm = render(repo, writable = false)
        composeRule.onNodeWithTag("code-review-read-only").assertIsDisplayed()
        scrollTo("code-review-parallel")
        composeRule.onNodeWithTag("code-review-parallel").assertIsNotEnabled()
        vm.addSlot()
        vm.save()
        assertEquals(1, vm.state.value.draft?.slots?.size)
        assertTrue(repo.saves.isEmpty())
        composeRule.onNodeWithTag("code-review-settings").performScrollToNode(hasText("리뷰어 상태"))
        composeRule.onNodeWithTag("code-review-save").assertDoesNotExist()
    }
}
