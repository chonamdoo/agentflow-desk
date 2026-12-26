package com.agentflow.mobile.ui.screens

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextClearance
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OptionalFieldPatch
import com.agentflow.mobile.core.model.PlanCompositionInfo
import com.agentflow.mobile.core.model.SwarmBatch
import com.agentflow.mobile.core.model.SwarmBatchDecisionOutcome
import com.agentflow.mobile.core.model.SwarmBatchScope
import com.agentflow.mobile.core.model.SwarmBatchState
import com.agentflow.mobile.core.model.SwarmDispatchError
import com.agentflow.mobile.core.model.SwarmPlanException
import com.agentflow.mobile.core.model.SwarmRuntimeConflict
import com.agentflow.mobile.core.model.SwarmScopeDrift
import com.agentflow.mobile.core.model.SwarmSlice
import com.agentflow.mobile.core.model.SwarmSlicePatch
import com.agentflow.mobile.core.model.SwarmSliceStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SwarmBatchRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.viewmodel.SwarmPlanActions
import com.agentflow.mobile.viewmodel.SwarmPlanUiState
import com.agentflow.mobile.viewmodel.SwarmPlanViewModel
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SwarmPlanApprovalTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun host(id: String, scope: String = MobileScope.MOBILE_STANDARD.wire) = HostProfile(
        id = id,
        displayName = id,
        baseUrl = "http://127.0.0.1:19381",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        environmentId = "env-$id",
        scope = scope,
        isActive = true,
        pairedAtEpochMs = 1L,
    )

    private fun sampleBatch(
        state: SwarmBatchState = SwarmBatchState.PROPOSED,
        planSha: String = "abcdef0123456789ffff",
        withComposition: Boolean = true,
        retryable: Boolean = false,
        completion: String? = null,
    ): SwarmBatch = SwarmBatch(
        batchId = "batch-1",
        planSha = planSha,
        state = state,
        baseOid = "base-1",
        slices = persistentListOf(
            SwarmSlice(
                ref = "s1",
                sliceId = "slice-1",
                status = if (retryable) SwarmSliceStatus.FAILED else SwarmSliceStatus.PROPOSED,
                task = "Implement approval UI",
                completion = completion,
                ownedPaths = if (completion == null || completion == "checks") {
                    persistentListOf("mobile/android/app/src/main/kotlin/A.kt")
                } else {
                    persistentListOf()
                },
                acceptanceCommand = if (completion == null || completion == "checks") "gradle test" else "",
                provider = "provider-alpha",
                model = "model-beta",
                effort = "high",
                composition = if (withComposition && (completion == null || completion == "checks")) {
                    PlanCompositionInfo(
                        selector = ".af/workflows/ship.json",
                        label = "Ship Flow",
                        disposition = "strict",
                        sha256 = "0123456789abcdef112233",
                    )
                } else {
                    null
                },
                retryable = retryable,
            ),
        ),
    )

    private class FakeRepo(
        var onList: suspend (String) -> Result<List<SwarmBatch>> = { Result.success(emptyList()) },
        var onApprove: suspend (String, String, Boolean) -> Result<SwarmBatchDecisionOutcome> = { _, _, _ ->
            Result.success(SwarmBatchDecisionOutcome())
        },
        var onReject: suspend (String, String) -> Result<SwarmBatchDecisionOutcome> = { _, _ ->
            Result.success(SwarmBatchDecisionOutcome())
        },
        var onRevise: suspend (String, String, String?, List<SwarmSlicePatch>) -> Result<SwarmBatch> = { _, _, _, _ ->
            Result.failure(IllegalStateException("unused"))
        },
        var onRetry: suspend (String, String, List<String>?) -> Result<SwarmBatchDecisionOutcome> = { _, _, _ ->
            Result.success(SwarmBatchDecisionOutcome())
        },
    ) : SwarmBatchRepository {
        var listCalls = 0
        var approveCalls = 0
        var reviseCalls = 0
        var retryCalls = 0
        val approveShownArgs = mutableListOf<Boolean>()
        val retriedRefArgs = mutableListOf<List<String>?>()

        override suspend fun listBatches(projectId: String, state: String, limit: Int): Result<List<SwarmBatch>> {
            listCalls++
            return onList(projectId)
        }

        override suspend fun inspectBatch(projectId: String, batchId: String): Result<SwarmBatch> =
            Result.failure(IllegalStateException("unused"))

        override suspend fun approveBatch(
            projectId: String,
            batchId: String,
            planSha: String,
            compositionsShown: Boolean,
        ): Result<SwarmBatchDecisionOutcome> {
            approveCalls++
            approveShownArgs.add(compositionsShown)
            return onApprove(batchId, planSha, compositionsShown)
        }

        override suspend fun rejectBatch(
            projectId: String,
            batchId: String,
            planSha: String,
        ): Result<SwarmBatchDecisionOutcome> = onReject(batchId, planSha)

        override suspend fun reviseBatch(
            projectId: String,
            batchId: String,
            planSha: String,
            baseOid: String?,
            slices: List<SwarmSlicePatch>,
        ): Result<SwarmBatch> {
            reviseCalls++
            return onRevise(batchId, planSha, baseOid, slices)
        }

        override suspend fun retryBatch(
            projectId: String,
            batchId: String,
            planSha: String,
            sliceRefs: List<String>?,
        ): Result<SwarmBatchDecisionOutcome> {
            retryCalls++
            retriedRefArgs.add(sliceRefs)
            return onRetry(batchId, planSha, sliceRefs)
        }
    }

    @Test
    fun viewModelDiscardsStaleListResponseAfterHostSwitch() = runTest(testDispatcher) {
        Dispatchers.setMain(testDispatcher)
        val firstGate = CompletableDeferred<Result<List<SwarmBatch>>>()
        val secondBatch = sampleBatch(planSha = "new-sha")
        val repo = FakeRepo(
            onList = { projectId ->
                if (projectId == "proj-a") firstGate.await() else Result.success(listOf(secondBatch))
            },
        )
        val vm = SwarmPlanViewModel(repo)
        vm.bind(host("h1"), "proj-a")
        advanceUntilIdle()
        vm.bind(host("h2"), "proj-b")
        advanceUntilIdle()
        firstGate.complete(Result.success(listOf(sampleBatch(planSha = "stale-sha"))))
        advanceUntilIdle()
        assertEquals("proj-b", vm.state.value.projectId)
        assertEquals(listOf("new-sha"), vm.state.value.batches.map { it.planSha })
    }

    @Test
    fun viewModelRefreshesOnceWithoutAutoRetryOnConflictErrors() = runTest(testDispatcher) {
        Dispatchers.setMain(testDispatcher)
        val batch = sampleBatch()
        for (code in listOf("composition_changed", "composition_not_shown", "plan_sha_mismatch")) {
            val repo = FakeRepo(
                onList = { Result.success(listOf(batch)) },
                onApprove = { _, _, _ ->
                    Result.failure(
                        SwarmPlanException(
                            httpStatus = 409,
                            errorCode = code,
                            message = "conflict-$code",
                        ),
                    )
                },
            )
            val vm = SwarmPlanViewModel(repo)
            vm.bind(host("h1"), "proj-1")
            advanceUntilIdle()
            assertEquals(1, repo.listCalls)

            vm.approve(batch, compositionsShown = true)
            advanceUntilIdle()
            assertEquals(1, repo.approveCalls)
            assertEquals(2, repo.listCalls)
            assertEquals("conflict-$code", vm.state.value.batchErrors[batch.batchId])
        }
    }

    @Test
    fun viewModelSurfacesDispatchErrorAfterApproveSuccess() = runTest(testDispatcher) {
        Dispatchers.setMain(testDispatcher)
        val batch = sampleBatch()
        val repo = FakeRepo(
            onList = { Result.success(listOf(batch)) },
            onApprove = { _, _, _ ->
                Result.success(
                    SwarmBatchDecisionOutcome(
                        dispatchError = SwarmDispatchError("spawn_failed", "runner busy"),
                    ),
                )
            },
        )
        val vm = SwarmPlanViewModel(repo)
        vm.bind(host("h1"), "proj-1")
        advanceUntilIdle()
        vm.approve(batch, compositionsShown = true)
        advanceUntilIdle()
        assertEquals(listOf(true), repo.approveShownArgs)
        assertTrue(vm.state.value.batchErrors[batch.batchId].orEmpty().contains("runner busy"))
        assertEquals(2, repo.listCalls)
    }

    @Test
    fun viewModelClearsStaleStateOn404AndUnauthorizedExpiry() = runTest(testDispatcher) {
        Dispatchers.setMain(testDispatcher)
        val initial = sampleBatch()
        var nextList: Result<List<SwarmBatch>> = Result.success(listOf(initial))
        val repo = FakeRepo(onList = { nextList })
        val expiry = SessionExpiry()
        val activeHost = host("h1")
        val vm = SwarmPlanViewModel(repo, expiry)
        vm.bind(activeHost, "proj-1")
        advanceUntilIdle()
        assertEquals(1, vm.state.value.batches.size)

        nextList = Result.failure(
            SwarmPlanException(404, "project_not_found", "not found"),
        )
        vm.refresh()
        advanceUntilIdle()
        assertTrue(vm.state.value.batches.isEmpty())
        assertEquals(404, vm.state.value.loadErrorHttpStatus)
        assertEquals("project_not_found", vm.state.value.loadErrorCode)

        nextList = Result.success(listOf(initial))
        vm.refresh()
        advanceUntilIdle()
        assertEquals(1, vm.state.value.batches.size)

        nextList = Result.failure(UnauthorizedSessionException())
        vm.refresh()
        advanceUntilIdle()
        assertTrue(expiry.isExpired(activeHost))
        assertTrue(vm.state.value.batches.isEmpty())
        assertEquals(401, vm.state.value.loadErrorHttpStatus)
        assertFalse(vm.state.value.canEdit)
    }

    @Test
    fun viewModelBlocksStaleReviseAndNonRetryableSlices() = runTest(testDispatcher) {
        Dispatchers.setMain(testDispatcher)
        val currentBatch = sampleBatch(planSha = "sha-current", state = SwarmBatchState.PROPOSED)
        val nonRetryableBatch = SwarmBatch(
            batchId = "batch-partial",
            planSha = "sha-partial",
            state = SwarmBatchState.PARTIAL_FAILURE,
            slices = persistentListOf(
                SwarmSlice(ref = "s1", status = SwarmSliceStatus.FAILED, retryable = true),
                SwarmSlice(ref = "s2", status = SwarmSliceStatus.UNKNOWN, retryable = false),
            ),
        )
        val noRetryableBatch = SwarmBatch(
            batchId = "batch-none",
            planSha = "sha-none",
            state = SwarmBatchState.PARTIAL_FAILURE,
            slices = persistentListOf(
                SwarmSlice(ref = "s1", status = SwarmSliceStatus.UNKNOWN, retryable = false),
            ),
        )
        val repo = FakeRepo(onList = { Result.success(listOf(currentBatch, nonRetryableBatch, noRetryableBatch)) })
        val vm = SwarmPlanViewModel(repo)
        vm.bind(host("h1"), "proj-1")
        advanceUntilIdle()

        assertFalse(noRetryableBatch.canRetry)
        assertTrue(nonRetryableBatch.canRetry)

        vm.revise(currentBatch.copy(planSha = "sha-stale"), "base-1", emptyList())
        advanceUntilIdle()
        assertEquals(0, repo.reviseCalls)
        assertNotNull(vm.state.value.batchErrors[currentBatch.batchId])

        vm.retry(nonRetryableBatch, listOf("s2"))
        advanceUntilIdle()
        assertEquals(0, repo.retryCalls)
        assertNotNull(vm.state.value.batchErrors[nonRetryableBatch.batchId])

        vm.retry(noRetryableBatch, null)
        advanceUntilIdle()
        assertEquals(0, repo.retryCalls)
        assertNotNull(vm.state.value.batchErrors[noRetryableBatch.batchId])

        vm.retry(nonRetryableBatch, listOf("s1"))
        advanceUntilIdle()
        assertEquals(1, repo.retryCalls)
        assertEquals(listOf(listOf("s1")), repo.retriedRefArgs)
    }

    @Test
    fun uiDisplaysCompositionDetailsAndPassesShownTrueOnApprove() {
        val batch = sampleBatch(withComposition = true)
        var approvedShown: Boolean? = null
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost {
                    SwarmPlanSection(
                        state = SwarmPlanUiState(
                            hostId = "h1",
                            projectId = "proj-1",
                            canEdit = true,
                            batches = persistentListOf(batch),
                        ),
                        canEdit = true,
                        authExpired = false,
                        isOffline = false,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        actions = SwarmPlanActions(
                            onApprove = { _, shown -> approvedShown = shown },
                        ),
                    )
                }
            }
        }
        composeRule.onNodeWithText("provider-alpha").assertIsDisplayed()
        composeRule.onNodeWithText("model-beta").assertIsDisplayed()
        composeRule.onNodeWithText("작업 흐름: Ship Flow").assertIsDisplayed()
        composeRule.onNodeWithText("strict").assertIsDisplayed()
        composeRule.onNodeWithText("ship.json").assertIsDisplayed()
        composeRule.onNodeWithText("0123456789ab").assertIsDisplayed()

        composeRule.waitForIdle()
        composeRule.onNodeWithTag("swarm-plan-approve-batch-1").assertIsDisplayed().performClick()
        assertEquals(true, approvedShown)
    }

    @Test
    fun uiEditSheetOmitsUnchangedOptionalFieldsSupportsClearAndBlocksBlankSet() {
        val batch = sampleBatch(withComposition = true)
        var savedPatches: List<SwarmSlicePatch>? = null
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost {
                    SwarmPlanSection(
                        state = SwarmPlanUiState(
                            hostId = "h1",
                            projectId = "proj-1",
                            canEdit = true,
                            batches = persistentListOf(batch),
                        ),
                        canEdit = true,
                        authExpired = false,
                        isOffline = false,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        actions = SwarmPlanActions(
                            onRevise = { _, _, slices, onSuccess ->
                                savedPatches = slices
                                onSuccess()
                            },
                        ),
                    )
                }
            }
        }
        composeRule.onNodeWithTag("swarm-plan-edit-batch-1").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("swarm-plan-edit-sheet").assertIsDisplayed()

        composeRule.onNodeWithTag("swarm-plan-edit-effort-s1-set")
            .performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("swarm-plan-edit-effort-s1-input").performTextClearance()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("수정 저장").assertIsNotEnabled()

        composeRule.onNodeWithTag("swarm-plan-edit-effort-s1-keep")
            .performSemanticsAction(SemanticsActions.OnClick)
        composeRule.onNodeWithTag("swarm-plan-edit-composition-s1-clear")
            .performSemanticsAction(SemanticsActions.OnClick)
        composeRule.onNodeWithText("수정 저장")
            .performSemanticsAction(SemanticsActions.OnClick)

        val patch = savedPatches?.single()
        assertNotNull(patch)
        assertEquals(OptionalFieldPatch.Unchanged, patch?.effortChange)
        assertEquals(OptionalFieldPatch.Clear, patch?.compositionChange)
    }

    @Test
    fun uiEditSheetHidesCodingOnlyFieldsForNonChecksSliceAndBlocksStalePlanSha() {
        val nonCodingBatch = sampleBatch(withComposition = false, completion = "human_choice")
        var currentState by mutableStateOf(
            SwarmPlanUiState(
                hostId = "h1",
                projectId = "proj-1",
                canEdit = true,
                batches = persistentListOf(nonCodingBatch),
            ),
        )
        var savedPatches: List<SwarmSlicePatch>? = null
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost {
                    SwarmPlanSection(
                        state = currentState,
                        canEdit = true,
                        authExpired = false,
                        isOffline = false,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        actions = SwarmPlanActions(
                            onRevise = { _, _, slices, onSuccess ->
                                savedPatches = slices
                                onSuccess()
                            },
                        ),
                    )
                }
            }
        }
        composeRule.onNodeWithTag("swarm-plan-edit-batch-1").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("swarm-plan-edit-paths-s1").assertDoesNotExist()
        composeRule.onNodeWithTag("swarm-plan-edit-acceptance-s1").assertDoesNotExist()
        composeRule.onNodeWithTag("swarm-plan-edit-composition-s1-keep").assertDoesNotExist()

        composeRule.runOnIdle {
            currentState = currentState.copy(
                batches = persistentListOf(nonCodingBatch.copy(planSha = "sha-updated-remotely")),
            )
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("swarm-plan-edit-stale").assertIsDisplayed()
        composeRule.onNodeWithText("수정 저장").assertIsNotEnabled()
        assertNull(savedPatches)

        composeRule.runOnIdle {
            currentState = currentState.copy(batches = persistentListOf(nonCodingBatch))
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("수정 저장").performSemanticsAction(SemanticsActions.OnClick)
        val patch = savedPatches?.single()
        assertNotNull(patch)
        assertEquals(emptyList<String>(), patch?.ownedPaths)
        assertEquals("", patch?.acceptanceCommand)
        assertEquals(OptionalFieldPatch.Unchanged, patch?.compositionChange)
    }

    @Test
    fun uiRejectUsesNaraAlertConfirmAndCancel() {
        val proposed = sampleBatch(state = SwarmBatchState.PROPOSED)
        var rejectedId: String? = null
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost {
                    SwarmPlanSection(
                        state = SwarmPlanUiState(
                            hostId = "h1",
                            projectId = "proj-1",
                            canEdit = true,
                            batches = persistentListOf(proposed),
                        ),
                        canEdit = true,
                        authExpired = false,
                        isOffline = false,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        actions = SwarmPlanActions(
                            onReject = { rejectedId = it.batchId },
                        ),
                    )
                }
            }
        }
        composeRule.onNodeWithTag("swarm-plan-reject-batch-1").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("nara-part-alert").assertIsDisplayed()
        composeRule.onNodeWithText("계획을 거절할까요?").assertIsDisplayed()
        composeRule.onNode(
            hasAnyAncestor(hasTestTag("nara-part-alert")) and hasText("취소"),
        ).performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        assertEquals(null, rejectedId)

        composeRule.onNodeWithTag("swarm-plan-reject-batch-1").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        composeRule.onNode(
            hasAnyAncestor(hasTestTag("nara-part-alert")) and hasText("거절"),
        ).performSemanticsAction(SemanticsActions.OnClick)
        assertEquals("batch-1", rejectedId)
    }

    @Test
    fun uiRetryButtonInvokesActionWithRetryableSliceRefsAndHidesWhenNoneRetryable() {
        val retryBatch = sampleBatch(state = SwarmBatchState.PARTIAL_FAILURE, retryable = true)
        val nonRetryableBatch = sampleBatch(state = SwarmBatchState.PARTIAL_FAILURE, retryable = false)
            .copy(batchId = "batch-2")
        var retriedRefs: List<String>? = null
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost {
                    SwarmPlanSection(
                        state = SwarmPlanUiState(
                            hostId = "h1",
                            projectId = "proj-1",
                            canEdit = true,
                            batches = persistentListOf(retryBatch, nonRetryableBatch),
                        ),
                        canEdit = true,
                        authExpired = false,
                        isOffline = false,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        actions = SwarmPlanActions(
                            onRetry = { _, refs -> retriedRefs = refs },
                        ),
                    )
                }
            }
        }
        composeRule.onNodeWithTag("swarm-plan-retry-batch-1").assertIsDisplayed().performClick()
        assertEquals(listOf("s1"), retriedRefs)
        composeRule.onNodeWithTag("swarm-plan-retry-batch-2").assertDoesNotExist()
    }

    @Test
    fun uiReadOnlyAndLoadErrorShowClearReasons() {
        val retryBatch = sampleBatch(state = SwarmBatchState.PARTIAL_FAILURE, retryable = true)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost {
                    SwarmPlanSection(
                        state = SwarmPlanUiState(
                            hostId = "h1",
                            projectId = "proj-1",
                            canEdit = false,
                            loadError = "보기만 권한(mobile:readonly)이거나 권한이 없어 계획을 변경할 수 없습니다 (HTTP 403).",
                            batches = persistentListOf(retryBatch),
                        ),
                        canEdit = false,
                        authExpired = false,
                        isOffline = false,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        actions = SwarmPlanActions(),
                    )
                }
            }
        }
        composeRule.onNodeWithTag("swarm-plan-load-error").assertIsDisplayed()
        composeRule.onNodeWithTag("swarm-plan-blocked-note").assertIsDisplayed()
        composeRule.onNodeWithTag("swarm-plan-retry-batch-1").assertIsNotEnabled()
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun captureSwarmPlanScreenshotsWhenRequested() {
        val dirPath = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val outDir = File(dirPath)
        val batch = sampleBatch().copy(
            scope = SwarmBatchScope(
                conflicts = persistentListOf(
                    SwarmRuntimeConflict("run-1", "run-2", persistentListOf("a.kt")),
                ),
                scopeDrift = persistentListOf(
                    SwarmScopeDrift("run-1", "slice-1", "src/extra.kt", "outside_owned_paths"),
                ),
                completionWithheld = true,
                degraded = "git_timeout",
            ),
        )
        var darkTheme by mutableStateOf(false)
        var hostView: View? = null
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                ProvideNaraSheetHost {
                    hostView = LocalView.current
                    Box(
                        modifier = Modifier
                            .background(AgentFlowTokens.colors.bg)
                            .padding(AgentFlowSpacing.s3u),
                    ) {
                        SwarmPlanSection(
                            state = SwarmPlanUiState(
                                hostId = "h1",
                                projectId = "proj-1",
                                canEdit = true,
                                batches = persistentListOf(batch),
                            ),
                            canEdit = true,
                            authExpired = false,
                            isOffline = false,
                            estopActive = false,
                            hostMode = HostMode.NORMAL,
                            actions = SwarmPlanActions(),
                        )
                    }
                }
            }
        }
        savePng(renderView { hostView }, File(outDir, "swarm-plan-light-320.png"))
        composeRule.runOnIdle { darkTheme = true }
        savePng(renderView { hostView }, File(outDir, "swarm-plan-dark-320.png"))
    }

    private fun renderView(provider: () -> View?): Bitmap {
        composeRule.waitForIdle()
        val view = requireNotNull(provider()).rootView
        val bitmap = Bitmap.createBitmap(
            view.width.coerceAtLeast(1),
            view.height.coerceAtLeast(1),
            Bitmap.Config.ARGB_8888,
        )
        view.draw(Canvas(bitmap))
        return bitmap
    }

    private fun savePng(bitmap: Bitmap, target: File) {
        target.parentFile?.mkdirs()
        FileOutputStream(target).use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }
}
