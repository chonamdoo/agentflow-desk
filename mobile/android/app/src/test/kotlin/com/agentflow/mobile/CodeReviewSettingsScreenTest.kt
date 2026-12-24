package com.agentflow.mobile

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.test.junit4.StateRestorationTester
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
import com.agentflow.mobile.ui.screens.CodeReviewSettingsRoute
import com.agentflow.mobile.ui.screens.CodeReviewSettingsScreen
import com.agentflow.mobile.ui.screens.SettingsArea
import com.agentflow.mobile.ui.screens.SettingsIndex
import com.agentflow.mobile.ui.screens.SettingsPage
import com.agentflow.mobile.viewmodel.ReviewConfigViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withContext
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
    private val codex = ReviewUnit("codex", usable = true, loggedIn = true, accountCount = 1, accountIds = listOf("default"))
    private val seeded = ReviewPolicyDraft("rev-1", false, 3, listOf(ReviewPolicySlot("slot-1", ReviewCandidate("claude", "acc-c1", "opus", "high"))))

    private fun status(
        units: List<ReviewUnit> = listOf(claude, codex),
        revision: String? = "rev-1",
        policy: ReviewPolicyDraft? = seeded,
        supportsPolicyConfig: Boolean = true,
        effective: Int = 1,
        projectId: String = "p1",
    ) = ReviewConfigStatus(
        projectId = projectId,
        supportsReviewConfig = true,
        supportsPolicyConfig = supportsPolicyConfig,
        floor = "cross_provider",
        required = 2,
        usableCount = units.count { it.usable },
        runnerMaxParallelCap = 3,
        effectiveMaxParallel = effective,
        minRoundsCap = 1,
        maxRoundsCap = 3,
        independentProviderCount = policy?.slots?.map { it.primary.provider }?.distinct()?.size ?: 0,
        revision = revision,
        policy = policy,
        units = units,
        availableModels = mapOf("claude" to listOf(ReviewModelOption("opus", "Opus", listOf("low", "high"), "high"))),
        supportsEffort = mapOf("claude" to true),
    )

    private class FakeRepo(
        var capability: Boolean? = true,
        var statuses: ArrayDeque<ReviewConfigStatus>,
        var outcomes: ArrayDeque<ReviewSaveOutcome> = ArrayDeque(),
        val attempts: List<ReviewAttemptSignal> = emptyList(),
        val projects: List<ReviewProjectOption> = listOf(ReviewProjectOption("p1", "Alpha")),
    ) : ReviewConfigRepository {
        val loads = mutableListOf<Pair<String, Boolean>>()
        val saves = mutableListOf<ReviewPolicyDraft>()
        var overviews = 0
        var loadGate: CompletableDeferred<Unit>? = null
        var saveGate: CompletableDeferred<Unit>? = null
        var saveIgnoresCancel = false
        override suspend fun overview(host: HostProfile): Result<ReviewConfigOverview> {
            overviews += 1
            val available = capability ?: return Result.failure(IllegalStateException("snapshot 확인 실패"))
            return Result.success(
                ReviewConfigOverview(available, if (available) null else "disabled", projects, projects.associate { it.id to attempts }, testProviders),
            )
        }
        override suspend fun load(host: HostProfile, projectId: String, refresh: Boolean): Result<ReviewConfigContext> {
            loads += projectId to refresh
            loadGate?.await()
            val next = if (statuses.size > 1) statuses.removeFirst() else statuses.first()
            return Result.success(ReviewConfigContext(next.copy(projectId = projectId)))
        }
        override suspend fun save(host: HostProfile, projectId: String, draft: ReviewPolicyDraft): Result<ReviewSaveOutcome> {
            saves += draft
            val gate = saveGate
            if (saveIgnoresCancel) withContext(NonCancellable) { gate?.await() } else gate?.await()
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
    fun expiredConnectionShowsOneLineInsteadOfTheReviewCards() {
        val vm = ReviewConfigViewModel(FakeRepo(capability = null, statuses = ArrayDeque(listOf(status()))))
        vm.bind(host, true)
        composeRule.setContent {
            AgentFlowTheme {
                val state by vm.state.collectAsState()
                CodeReviewSettingsScreen(state, vm, connected = true, onBack = {}, onOpenPairing = {}, onReconnectExpired = {})
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("연결이 만료됐어요. 다시 연결해 주세요.").assertIsDisplayed()
        composeRule.onNodeWithTag("code-review-load-error").assertDoesNotExist()
        composeRule.onNodeWithTag("code-review-capability-unknown").assertDoesNotExist()
    }

    @Test
    fun aNewProviderKeepsItsServerNameAndIdAsReviewer() {
        val aurora = ReviewUnit("aurora", usable = true, loggedIn = true, accountCount = 1, accountIds = listOf("a1"))
        val policy = ReviewPolicyDraft("rev-1", false, 3, listOf(ReviewPolicySlot("slot-1", ReviewCandidate("aurora-cli", "a1"))))
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status(units = listOf(aurora, codex), policy = policy))),
            outcomes = ArrayDeque(listOf(ReviewSaveOutcome.Saved(status(units = listOf(aurora, codex), revision = "rev-2", policy = policy)))),
        )
        val vm = render(repo)
        scrollTo("code-review-unit-aurora")
        composeRule.onNode(hasText("오로라") and hasAnyAncestor(hasTestTag("code-review-unit-aurora"))).assertIsDisplayed()
        vm.setMaxRounds(2)
        composeRule.waitForIdle()
        scrollTo("code-review-save")
        composeRule.onNodeWithTag("code-review-save").performClick()
        composeRule.waitForIdle()
        assertEquals("aurora-cli", repo.saves.single().slots.single().primary.provider)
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
        val single = ReviewPolicyDraft("rev-1", false, 3, listOf(ReviewPolicySlot("slot-1", ReviewCandidate("codex", "default"))))
        render(FakeRepo(statuses = ArrayDeque(listOf(status(units = listOf(codex), policy = single)))))
        composeRule.onNodeWithTag("code-review-subscription-single", useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithText("1 (실행기 상한 3)").assertIsDisplayed()
        composeRule.onNodeWithText("독립 제공자 1 / 정족수 2 (교차 제공자 하한)").assertIsDisplayed()
        scrollTo("code-review-concurrency-note")
        composeRule.onNodeWithText("실제 동시성 1로 실행됩니다", substring = true).assertIsDisplayed()
        composeRule.onNodeWithTag("code-review-parallel").assertIsOff()
    }

    @Test
    fun oldKitAndZeroSubscriptionsLockEditingAndNeverReportSaved() {
        val unusable = ReviewUnit("agy", usable = false, reason = "not_pinned")
        val repo = FakeRepo(statuses = ArrayDeque(listOf(status(units = listOf(unusable), supportsPolicyConfig = false, policy = null))))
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

    @Test
    fun reloadInFlightLocksEditingAndLateResultNeverOverwritesSavedRevision() {
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status(), status(revision = "rev-stale"))),
            outcomes = ArrayDeque(listOf(ReviewSaveOutcome.Saved(status(revision = "rev-2", policy = seeded.copy(parallel = true, revision = "rev-2"))))),
        )
        val vm = render(repo)
        val gate = CompletableDeferred<Unit>()
        repo.loadGate = gate
        vm.reload()
        composeRule.waitForIdle()
        assertTrue(vm.state.value.loading)
        assertFalse(vm.state.value.editable)
        vm.setParallel(true)
        vm.save()
        assertFalse(vm.state.value.draft!!.parallel)
        assertTrue(repo.saves.isEmpty())
        scrollTo("code-review-parallel")
        composeRule.onNodeWithTag("code-review-parallel").assertIsNotEnabled()
        gate.complete(Unit)
        composeRule.waitForIdle()
        repo.loadGate = null
        assertEquals("rev-stale", vm.state.value.context?.status?.revision)
        vm.setParallel(true)
        vm.save()
        composeRule.waitForIdle()
        assertEquals(1, repo.saves.size)
        assertEquals("rev-2", vm.state.value.savedRevision)
        assertEquals("rev-2", vm.state.value.context?.status?.revision)
    }

    @Test
    fun projectSwitchDiscardsResponsesForThePreviousProject() {
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status(), status(revision = "rev-p2"))),
            projects = listOf(ReviewProjectOption("p1", "Alpha"), ReviewProjectOption("p2", "Beta")),
        )
        val vm = render(repo)
        val gate = CompletableDeferred<Unit>()
        repo.loadGate = gate
        vm.reload()
        repo.loadGate = null
        vm.selectProject("p2")
        composeRule.waitForIdle()
        gate.complete(Unit)
        composeRule.waitForIdle()
        assertEquals("p2", vm.state.value.selectedProjectId)
        assertEquals("p2", vm.state.value.context?.status?.projectId)
        assertEquals("rev-p2", vm.state.value.context?.status?.revision)
        assertEquals(listOf("p1" to false, "p1" to true, "p2" to false), repo.loads)
    }

    @Test
    fun capabilityIsRecheckedBeforeSaveAndReloadAndFailsClosed() {
        val repo = FakeRepo(statuses = ArrayDeque(listOf(status())), outcomes = ArrayDeque(listOf(ReviewSaveOutcome.Saved(status()))))
        val vm = render(repo)
        vm.setParallel(true)
        repo.capability = false
        vm.save()
        composeRule.waitForIdle()
        assertTrue(repo.saves.isEmpty())
        assertEquals(false, vm.state.value.capabilityAvailable)
        composeRule.onNodeWithTag("code-review-capability-locked").assertIsDisplayed()

        repo.capability = null
        val loadsBefore = repo.loads.size
        vm.reload()
        composeRule.waitForIdle()
        assertNull(vm.state.value.capabilityAvailable)
        assertEquals(loadsBefore, repo.loads.size)
        assertFalse(vm.state.value.editable)
        composeRule.onNodeWithTag("code-review-capability-unknown").assertIsDisplayed()
        composeRule.onNodeWithTag("code-review-load-error").assertIsDisplayed()
        composeRule.onNodeWithTag("code-review-save").assertDoesNotExist()
    }

    @Test
    fun stackConflictAllowsResavingTheUnchangedWholePolicy() {
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status().copy(stackConflict = true))),
            outcomes = ArrayDeque(listOf(ReviewSaveOutcome.Rejected(ReviewPolicyDrafts.describeError("stack_conflict", "x")), ReviewSaveOutcome.Saved(status(revision = "rev-2", policy = seeded.copy(revision = "rev-2"))))),
        )
        val vm = render(repo)
        assertFalse(vm.state.value.dirty)
        scrollTo("code-review-save")
        composeRule.onNodeWithTag("code-review-save").assertIsEnabled().performClick()
        composeRule.waitForIdle()
        assertEquals("stack_conflict", vm.state.value.saveError?.code)
        assertTrue(vm.state.value.canSave)
        vm.save()
        composeRule.waitForIdle()
        assertEquals(2, repo.saves.size)
        assertEquals(seeded, repo.saves.last())
        assertEquals("rev-2", vm.state.value.savedRevision)
    }

    @Test
    fun parallelCannotBeTurnedOnWithoutUsableSubscription() {
        val unusable = ReviewUnit("agy", usable = false, reason = "not_pinned", accountIds = emptyList())
        val vm = render(FakeRepo(statuses = ArrayDeque(listOf(status(units = listOf(unusable))))))
        assertTrue(vm.state.value.editable)
        assertFalse(vm.state.value.parallelSelectable)
        scrollTo("code-review-parallel")
        composeRule.onNodeWithTag("code-review-parallel").assertIsNotEnabled()
        vm.setParallel(true)
        assertFalse(vm.state.value.draft!!.parallel)
    }

    private fun renderRoute(
        repo: FakeRepo,
        changingConfigurations: Boolean = false,
        stacked: Boolean = false,
    ): Pair<ReviewConfigViewModel, androidx.compose.runtime.MutableState<Boolean>> {
        val vm = ReviewConfigViewModel(repo)
        val shown = mutableStateOf(true)
        val restoration = StateRestorationTester(composeRule)
        restorationTester = restoration
        restoration.setContent {
            AgentFlowTheme {
                val stack = rememberSaveableStateHolder()
                val route: @Composable () -> Unit = {
                    CodeReviewSettingsRoute(
                        host,
                        writable = true,
                        onBack = {},
                        onOpenPairing = {},
                        viewModel = vm,
                        changingConfigurations = { changingConfigurations },
                    )
                }
                if (shown.value) {
                    if (stacked) stack.SaveableStateProvider("settings", route) else route()
                }
            }
        }
        composeRule.waitForIdle()
        return vm to shown
    }

    private var restorationTester: StateRestorationTester? = null

    private fun leaveAndReturn(shown: androidx.compose.runtime.MutableState<Boolean>) {
        shown.value = false
        composeRule.waitForIdle()
        shown.value = true
        composeRule.waitForIdle()
    }

    @Test
    fun configurationChangeKeepsUnsavedDraftWithoutReloading() {
        val repo = FakeRepo(statuses = ArrayDeque(listOf(status(), status(revision = "rev-remote"))))
        val (vm, _) = renderRoute(repo, changingConfigurations = true)
        vm.setParallel(true)
        requireNotNull(restorationTester).emulateSavedInstanceStateRestore()
        composeRule.waitForIdle()
        assertEquals(listOf("p1" to false), repo.loads)
        assertEquals(1, repo.overviews)
        assertTrue(vm.state.value.draft!!.parallel)
        assertEquals("rev-1", vm.state.value.context?.status?.revision)
        assertFalse(vm.state.value.serverMayHaveChanged)
    }

    @Test
    fun leavingAndReturningRefreshesCleanStateFromServer() {
        val repo = FakeRepo(statuses = ArrayDeque(listOf(status(), status(revision = "rev-remote"))))
        val (vm, shown) = renderRoute(repo)
        leaveAndReturn(shown)
        assertEquals(listOf("p1" to false, "p1" to true), repo.loads)
        assertEquals(2, repo.overviews)
        assertEquals("rev-remote", vm.state.value.context?.status?.revision)
        assertFalse(vm.state.value.serverMayHaveChanged)
    }

    @Test
    fun leavingAndReturningWithUnsavedDraftKeepsItAndOffersReload() {
        val repo = FakeRepo(statuses = ArrayDeque(listOf(status(), status(revision = "rev-remote"))))
        val (vm, shown) = renderRoute(repo)
        vm.setParallel(true)
        leaveAndReturn(shown)
        assertEquals(listOf("p1" to false), repo.loads)
        assertTrue(vm.state.value.draft!!.parallel)
        assertTrue(vm.state.value.serverMayHaveChanged)
        composeRule.onNodeWithTag("code-review-server-may-have-changed").assertIsDisplayed()
        composeRule.onNodeWithTag("code-review-reload-after-return").performClick()
        composeRule.waitForIdle()
        assertEquals(listOf("p1" to false, "p1" to true), repo.loads)
        assertEquals("rev-remote", vm.state.value.context?.status?.revision)
        assertFalse(vm.state.value.serverMayHaveChanged)
        assertFalse(vm.state.value.draft!!.parallel)
    }

    @Test
    fun returningFromStackedDestinationRestoresEntryButStillRefreshes() {
        val repo = FakeRepo(statuses = ArrayDeque(listOf(status(), status(revision = "rev-remote"))))
        val (vm, shown) = renderRoute(repo, stacked = true)
        leaveAndReturn(shown)
        assertEquals(listOf("p1" to false, "p1" to true), repo.loads)
        assertEquals("rev-remote", vm.state.value.context?.status?.revision)
        assertFalse(vm.state.value.serverMayHaveChanged)
    }

    @Test
    fun conflictAfterReturningShowsOneReloadAction() {
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status())),
            outcomes = ArrayDeque(listOf(ReviewSaveOutcome.Rejected(ReviewPolicyDrafts.describeError("review_revision_conflict", "rev-1 != rev-9")))),
        )
        val (vm, shown) = renderRoute(repo)
        vm.setParallel(true)
        leaveAndReturn(shown)
        composeRule.onNodeWithTag("code-review-reload-after-return").assertIsDisplayed()
        vm.save()
        composeRule.waitForIdle()
        assertTrue(vm.state.value.serverMayHaveChanged)
        assertTrue(vm.state.value.requiresReload)
        composeRule.onNodeWithTag("code-review-server-may-have-changed").assertIsDisplayed()
        composeRule.onNodeWithTag("code-review-reload-after-return").assertDoesNotExist()
        scrollTo("code-review-reload-latest")
        composeRule.onNodeWithTag("code-review-reload-latest").assertIsDisplayed()
    }

    @Test
    fun staleSaveFinishingLateNeverReleasesTheNewerSave() {
        val newer = ReviewSaveOutcome.Saved(status(revision = "rev-2", policy = seeded.copy(parallel = true, revision = "rev-2")))
        val repo = FakeRepo(statuses = ArrayDeque(listOf(status())), outcomes = ArrayDeque(listOf(newer, newer)))
        repo.saveIgnoresCancel = true
        val vm = render(repo)
        val stale = CompletableDeferred<Unit>()
        repo.saveGate = stale
        vm.setParallel(true)
        vm.save()
        vm.bind(host.copy(id = "h2"), writable = true)
        composeRule.waitForIdle()
        val fresh = CompletableDeferred<Unit>()
        repo.saveGate = fresh
        vm.setParallel(true)
        vm.save()
        assertTrue(vm.state.value.saving)
        stale.complete(Unit)
        composeRule.waitForIdle()
        assertTrue(vm.state.value.saving)
        assertFalse(vm.state.value.editable)
        fresh.complete(Unit)
        composeRule.waitForIdle()
        assertFalse(vm.state.value.saving)
        assertEquals("rev-2", vm.state.value.savedRevision)
        assertEquals(2, repo.saves.size)
    }

    @Test
    fun staleSaveReturningToSameHostAndProjectNeverOverwritesTheNewerSave() {
        val staleOutcome = ReviewSaveOutcome.Saved(status(revision = "rev-9", policy = seeded.copy(parallel = true, revision = "rev-9")))
        val newer = ReviewSaveOutcome.Saved(status(revision = "rev-2", policy = seeded.copy(parallel = true, revision = "rev-2")))
        val repo = FakeRepo(statuses = ArrayDeque(listOf(status())), outcomes = ArrayDeque(listOf(staleOutcome, newer)))
        repo.saveIgnoresCancel = true
        val vm = render(repo)
        val stale = CompletableDeferred<Unit>()
        repo.saveGate = stale
        vm.setParallel(true)
        vm.save()
        vm.bind(host.copy(id = "h2"), writable = true)
        vm.bind(host, writable = true)
        composeRule.waitForIdle()
        val fresh = CompletableDeferred<Unit>()
        repo.saveGate = fresh
        vm.setParallel(true)
        vm.save()
        assertTrue(vm.state.value.saving)
        stale.complete(Unit)
        composeRule.waitForIdle()
        assertTrue(vm.state.value.saving)
        assertNull(vm.state.value.savedRevision)
        assertEquals("rev-1", vm.state.value.context?.status?.revision)
        fresh.complete(Unit)
        composeRule.waitForIdle()
        assertFalse(vm.state.value.saving)
        assertEquals("rev-2", vm.state.value.savedRevision)
    }

    @Test
    fun rebindingSameHostDuringSaveStillFinishesTheSave() {
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status())),
            outcomes = ArrayDeque(listOf(ReviewSaveOutcome.Saved(status(revision = "rev-2", policy = seeded.copy(parallel = true, revision = "rev-2"))))),
        )
        val vm = render(repo)
        val gate = CompletableDeferred<Unit>()
        repo.saveGate = gate
        vm.setParallel(true)
        vm.save()
        assertTrue(vm.state.value.saving)
        vm.bind(host.copy(isActive = false, pairedAtEpochMs = 42), writable = true, entry = "returned")
        assertTrue(vm.state.value.serverMayHaveChanged)
        gate.complete(Unit)
        composeRule.waitForIdle()
        assertFalse(vm.state.value.saving)
        assertEquals("rev-2", vm.state.value.savedRevision)
        assertFalse(vm.state.value.serverMayHaveChanged)
        assertEquals(listOf("p1" to false), repo.loads)
    }

    @Test
    fun switchingHostDuringSaveReleasesSavingAndDropsTheResult() {
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status())),
            outcomes = ArrayDeque(listOf(ReviewSaveOutcome.Saved(status(revision = "rev-2", policy = seeded.copy(parallel = true, revision = "rev-2"))))),
        )
        val vm = render(repo)
        val gate = CompletableDeferred<Unit>()
        repo.saveGate = gate
        vm.setParallel(true)
        vm.save()
        vm.bind(host.copy(id = "h2"), writable = true)
        gate.complete(Unit)
        composeRule.waitForIdle()
        assertEquals("h2", vm.state.value.hostId)
        assertFalse(vm.state.value.saving)
        assertNull(vm.state.value.savedRevision)
    }

    @Test
    fun missingPolicyAndServerValuesAreShownUnknownAndNeverFabricated() {
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status(policy = null).copy(effectiveMaxParallel = null, required = null, parseIssues = listOf("required 값이 없습니다")))),
        )
        val vm = render(repo)
        assertEquals(emptyList<ReviewPolicySlot>(), vm.state.value.draft?.slots)
        assertFalse(vm.state.value.editable)
        composeRule.onNodeWithText("미확인 (실행기 상한 3)").assertIsDisplayed()
        composeRule.onNodeWithText("독립 제공자 0 / 정족수 미확인 (교차 제공자 하한)").assertIsDisplayed()
        composeRule.onNodeWithText("required 값이 없습니다", substring = true).assertIsDisplayed()
        scrollTo("code-review-no-policy")
        composeRule.onNodeWithTag("code-review-no-policy").assertIsDisplayed()
    }

    @Test
    fun saveResponseWithoutPolicyIsNotReportedAsSaved() {
        val repo = FakeRepo(
            statuses = ArrayDeque(listOf(status())),
            outcomes = ArrayDeque(listOf(ReviewSaveOutcome.Saved(status(revision = "rev-2", policy = null)))),
        )
        val vm = render(repo)
        vm.setParallel(true)
        vm.save()
        composeRule.waitForIdle()
        assertNull(vm.state.value.savedRevision)
        assertEquals("saved_policy_unconfirmed", vm.state.value.saveError?.code)
        assertTrue(vm.state.value.draft!!.parallel)
        assertFalse(vm.state.value.canSave)
        composeRule.onNodeWithTag("code-review-saved").assertDoesNotExist()
        scrollTo("code-review-reload-latest")
        composeRule.onNodeWithTag("code-review-reload-latest").assertIsDisplayed()
    }

    @Test
    fun backupControlsAnnounceWhichCandidateTheyMove() {
        val policy = ReviewPolicyDraft("rev-1", true, 3, listOf(ReviewPolicySlot("slot-1", ReviewCandidate("claude", "acc-c1"), listOf(ReviewCandidate("codex", "default"), ReviewCandidate("claude", "acc-c2")))))
        render(FakeRepo(statuses = ArrayDeque(listOf(status(policy = policy)))))
        scrollTo("code-review-slot-0-backup-1-up")
        composeRule.onNodeWithContentDescription("slot-1 대체 #2 위로").assertIsEnabled()
        composeRule.onNodeWithContentDescription("slot-1 대체 #1 아래로").assertIsEnabled()
        composeRule.onNodeWithContentDescription("slot-1 대체 #2 제거").assertIsEnabled()
        composeRule.onNodeWithContentDescription("slot-1 대체 #1 위로").assertIsNotEnabled()
    }
}
