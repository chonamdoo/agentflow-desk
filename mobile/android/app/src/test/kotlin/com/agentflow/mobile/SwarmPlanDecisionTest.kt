package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SwarmPlan
import com.agentflow.mobile.core.model.SwarmPlanOutcome
import com.agentflow.mobile.core.model.SwarmPlanSlice
import com.agentflow.mobile.core.model.SwarmPlanSliceEdit
import com.agentflow.mobile.core.model.SwarmPlanWorkflow
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SwarmPlanRepository
import com.agentflow.mobile.ui.screens.SwarmPlanCard
import com.agentflow.mobile.viewmodel.SWARM_PLAN_READ_ONLY
import com.agentflow.mobile.viewmodel.SwarmPlanViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SwarmPlanDecisionTest {
    @get:Rule
    val compose = createComposeRule()

    private val host = HostProfile(
        id = "host-1",
        displayName = "Host",
        baseUrl = "http://127.0.0.1:19390",
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        scope = MobileScope.MOBILE_STANDARD.wire,
        isActive = true,
        pairedAtEpochMs = 1L,
    )

    private fun slice(ref: String, status: String) = SwarmPlanSlice(
        ref = ref,
        task = "Update $ref",
        provider = "never-seen-provider",
        model = "never-seen-model",
        effort = null,
        workflow = SwarmPlanWorkflow("bugfix", "Bugfix", "pr", "0123456789abcdef"),
        ownedPaths = persistentListOf("src/$ref"),
        acceptanceCommand = "test",
        status = status,
        retryable = true,
        attemptCount = 1,
    )

    private fun plan(state: String = "proposed", sha: String = "sha-1", vararg statuses: String = arrayOf("proposed")) =
        SwarmPlan("batch-1", sha, state, statuses.mapIndexed { index, status -> slice("ab"[index].toString(), status) }.toImmutableList())

    private class Plans(first: SwarmPlan) : SwarmPlanRepository {
        var listing = Result.success(listOf(first))
        var approval: suspend () -> Result<SwarmPlanOutcome> = { Result.success(SwarmPlanOutcome(started = 1)) }
        var approvals = 0

        override suspend fun plans(host: HostProfile, projectId: String) = listing

        override suspend fun approve(
            host: HostProfile,
            projectId: String,
            plan: SwarmPlan,
            compositionsShown: Boolean,
        ): Result<SwarmPlanOutcome> {
            approvals += 1
            return approval()
        }

        override suspend fun reject(host: HostProfile, projectId: String, plan: SwarmPlan) = approval()

        override suspend fun retry(host: HostProfile, projectId: String, plan: SwarmPlan, sliceRef: String) = approval()

        override suspend fun revise(host: HostProfile, projectId: String, plan: SwarmPlan, edits: List<SwarmPlanSliceEdit>) =
            Result.success(Unit)
    }

    private fun onMain(body: suspend TestScope.() -> Unit) = runTest {
        Dispatchers.setMain(UnconfinedTestDispatcher(testScheduler))
        try {
            body()
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun aLostResponseIsNeverApprovedAgainWithoutAFreshPlan() = onMain {
        val plan = plan()
        val repository = Plans(plan)
        val viewModel = SwarmPlanViewModel(repository)
        val response = CompletableDeferred<Result<SwarmPlanOutcome>>()
        val lost = ParityFailureException("network_error", "lost")
        repository.approval = { response.await() }
        viewModel.bind(host, "p1")

        viewModel.approve(plan, true)
        viewModel.approve(plan, true)
        viewModel.bind(null, null)
        viewModel.bind(host, "p1")
        viewModel.approve(plan, true)
        assertEquals(1, repository.approvals)
        assertEquals(setOf(plan.batchId), viewModel.state.value.busyBatchIds)

        repository.listing = Result.failure(lost)
        response.complete(Result.failure(lost))
        viewModel.approve(plan, true)
        assertEquals(1, repository.approvals)
        assertTrue(viewModel.state.value.notice!!.isError)

        repository.listing = Result.success(listOf(plan))
        viewModel.refresh()
        assertTrue(viewModel.state.value.busyBatchIds.isEmpty())
        assertEquals(1, repository.approvals)
    }

    @Test
    fun onlyThePlanOnScreenCanBeDecidedAndARefusalSaysWhy() = onMain {
        val old = plan()
        val repository = Plans(old)
        val viewModel = SwarmPlanViewModel(repository)
        viewModel.bind(host, "p1")

        val revised = plan(sha = "sha-2")
        repository.listing = Result.success(listOf(revised))
        viewModel.refresh()
        viewModel.approve(old, true)
        assertEquals(0, repository.approvals)

        repository.approval = { Result.failure(ParityFailureException("forbidden", "no", httpStatus = 403)) }
        viewModel.approve(revised, true)
        assertEquals(SWARM_PLAN_READ_ONLY, viewModel.state.value.notice?.text)
        assertEquals(listOf(revised), viewModel.state.value.plans)

        repository.listing = Result.success(listOf(plan(state = "completed")))
        viewModel.refresh()
        assertTrue(viewModel.state.value.plans.isEmpty())

        repository.listing = Result.success(listOf(revised))
        viewModel.refresh()
        repository.listing = Result.failure(ParityFailureException("project_not_found", "no", httpStatus = 404))
        viewModel.refresh()
        assertTrue(viewModel.state.value.plans.isEmpty())
        assertTrue(viewModel.state.value.loadError != null)
    }

    @Test
    fun theCardDecidesAnUnknownProviderPlanAndOffersOnlyWhatItsStateAllows() {
        var shown by mutableStateOf(plan())
        var shownWorkflows: Boolean? = null
        var rejected = 0
        val retried = mutableListOf<String>()
        compose.setContent {
            AgentFlowTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    SwarmPlanCard(
                        plan = shown,
                        busy = false,
                        blockedReason = null,
                        onApprove = { shownWorkflows = it },
                        onReject = { rejected += 1 },
                        onRevise = {},
                        onRetry = { retried += it },
                    )
                }
            }
        }

        compose.onNodeWithTag("swarm-plan-approve").performScrollTo().performClick()
        assertEquals(true, shownWorkflows)
        compose.onNodeWithTag("swarm-plan-reject").performScrollTo().performClick()
        assertEquals(0, rejected)
        compose.onNodeWithTag("swarm-plan-reject-confirm").performClick()
        assertEquals(1, rejected)

        shown = plan("partial_failure", "sha-1", "failed", "running")
        compose.onNodeWithTag("swarm-plan-approve").assertDoesNotExist()
        compose.onNodeWithTag("swarm-retry-b").assertDoesNotExist()
        compose.onNodeWithTag("swarm-retry-a").performScrollTo().performClick()
        assertEquals(listOf("a"), retried)
    }
}
