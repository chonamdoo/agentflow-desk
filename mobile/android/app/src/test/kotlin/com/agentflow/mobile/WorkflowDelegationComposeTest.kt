package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkflowDelegationProgress
import com.agentflow.mobile.core.model.WorkflowRunStatus
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.BotFlow
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.ChannelPairingsOverview
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.CompactionChange
import com.agentflow.mobile.domain.repository.CompactionPolicy
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1200dp-xhdpi")
class WorkflowDelegationComposeTest {
    @get:Rule
    val compose = createComposeRule()

    private class FakeWorkspace(
        private val runs: List<WorkflowRunSummary>,
    ) : TestWorkspace {
        override suspend fun flowRuns(host: HostProfile): Result<List<WorkflowRunSummary>> = Result.success(runs)
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
            Result.failure(UnsupportedOperationException())
        override suspend fun catalog(host: HostProfile): Result<List<CatalogTool>> = Result.success(emptyList())
        override suspend fun installs(host: HostProfile): Result<List<InstalledTool>> = Result.success(emptyList())
        override suspend fun connectors(host: HostProfile): Result<List<ConnectorHealthSummary>> = Result.success(emptyList())
        override suspend fun tickets(host: HostProfile): Result<List<ChannelTicket>> = Result.success(emptyList())
        override suspend fun channelPairings(host: HostProfile): Result<ChannelPairingsOverview> =
            Result.success(ChannelPairingsOverview())
        override suspend fun flows(host: HostProfile, bot: String): Result<List<BotFlow>> = Result.success(emptyList())
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun compaction(host: HostProfile) = Result.success(CompactionPolicy(null, null))
        override suspend fun changeCompaction(host: HostProfile, change: CompactionChange): Result<CompactionPolicy> = error("Unexpected compaction change")
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> =
            Result.failure(UnsupportedOperationException())
    }

    @Test
    fun flowBrowserDistinguishesWaitingHandoffDelegationProgressNeedsYouAndVerifiedStates() {
        val host = HostProfile(
            id = "host-1",
            displayName = "Mac Studio",
            baseUrl = "https://host-1.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
            pairedAtEpochMs = 1700000000000L,
        )
        val bots = listOf(
            BotSummary(
                botId = "bot_1",
                slug = "coder",
                displayName = "코딩 봇",
                role = "코드 작업",
                cardState = CardState.WORKING,
                characterState = BotCharacterState.IDLE,
                hueSlot = AgentHueSlot.SLOT_1,
                policyEpoch = 1,
            ),
        )
        val runs = listOf(
            WorkflowRunSummary(
                workflowRunId = "wfr_wait",
                workflowId = "wf_wait",
                botId = "bot_1",
                name = "승인 대기 흐름",
                status = WorkflowRunStatus.WAITING_HANDOFF,
                stepCount = 3,
                completedSteps = 1,
                currentStepIndex = 1,
            ),
            WorkflowRunSummary(
                workflowRunId = "wfr_running",
                workflowId = "wf_running",
                botId = "bot_1",
                name = "검증 대기 흐름",
                status = WorkflowRunStatus.RUNNING,
                stepCount = 3,
                completedSteps = 1,
                currentStepIndex = 1,
                delegation = WorkflowDelegationProgress(
                    stepIndex = 1,
                    generation = 1,
                    delegationStatus = "RUNNING",
                    afRunId = "af_run_1",
                    verificationPending = true,
                ),
                verifiedStepIndexes = listOf(0),
            ),
            WorkflowRunSummary(
                workflowRunId = "wfr_needs",
                workflowId = "wf_needs",
                botId = "bot_1",
                name = "확인 필요 흐름",
                status = WorkflowRunStatus.NEEDS_YOU,
                stepCount = 3,
                completedSteps = 1,
                currentStepIndex = 1,
            ),
            WorkflowRunSummary(
                workflowRunId = "wfr_verified",
                workflowId = "wf_verified",
                botId = "bot_1",
                name = "검증 완료 흐름",
                status = WorkflowRunStatus.SUCCEEDED,
                stepCount = 1,
                completedSteps = 1,
                currentStepIndex = 1,
                verifiedStepIndexes = listOf(0),
            ),
            WorkflowRunSummary(
                workflowRunId = "wfr_unverified",
                workflowId = "wf_unverified",
                botId = "bot_1",
                name = "과거 미확인 흐름",
                status = WorkflowRunStatus.SUCCEEDED,
                stepCount = 2,
                completedSteps = 2,
                currentStepIndex = 2,
                delegation = null,
                verifiedStepIndexes = emptyList(),
            ),
        )
        val viewModel = WorkspaceViewModel(
            FakeWorkspace(runs),
            DevicePrefs(RuntimeEnvironment.getApplication()),
        )

        compose.setContent {
            AgentFlowTheme {
                Surface(modifier = Modifier.fillMaxSize()) {
                    FlowBrowser(
                        host = host,
                        workspace = viewModel,
                        projects = emptyList(),
                        bots = bots,
                        close = {},
                        openBots = {},
                        schedules = {},
                        newTask = {},
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }
        }

        compose.onNodeWithText("실행 기록").performClick()
        compose.waitForIdle()

        compose.onNodeWithText("코딩 봇 · 승인 대기").assertExists()
        compose.onNodeWithText("코딩 봇 · 코딩 완료 검증 대기").assertExists()
        compose.onNodeWithText("코딩 봇 · 확인 필요").assertExists()
        compose.onNodeWithText("코딩 봇 · 코딩 검증 완료").assertExists()
        compose.onNodeWithText("코딩 봇 · 기록상 완료 · 코딩 검증 미확인").assertExists()
    }

    @Test
    fun workflowRunCardDistinguishesWaitingHandoffDelegationProgressNeedsYouAndVerifiedStates() {
        val runs = listOf(
            WorkflowRunSummary(
                workflowRunId = "wfr_wait",
                workflowId = "wf_wait",
                botId = "bot_1",
                name = "승인 카드",
                status = WorkflowRunStatus.WAITING_HANDOFF,
                stepCount = 3,
                completedSteps = 1,
                currentStepIndex = 1,
            ),
            WorkflowRunSummary(
                workflowRunId = "wfr_verify",
                workflowId = "wf_verify",
                botId = "bot_1",
                name = "검증 카드",
                status = WorkflowRunStatus.RUNNING,
                stepCount = 3,
                completedSteps = 1,
                currentStepIndex = 1,
                delegation = WorkflowDelegationProgress(
                    stepIndex = 1,
                    generation = 1,
                    delegationStatus = "RUNNING",
                    afRunId = "af_run_2",
                    verificationPending = true,
                ),
                verifiedStepIndexes = listOf(0),
            ),
            WorkflowRunSummary(
                workflowRunId = "wfr_needs",
                workflowId = "wf_needs",
                botId = "bot_1",
                name = "확인 카드",
                status = WorkflowRunStatus.NEEDS_YOU,
                stepCount = 3,
                completedSteps = 1,
                currentStepIndex = 1,
            ),
            WorkflowRunSummary(
                workflowRunId = "wfr_verified",
                workflowId = "wf_verified",
                botId = "bot_1",
                name = "완료 카드",
                status = WorkflowRunStatus.SUCCEEDED,
                stepCount = 1,
                completedSteps = 1,
                currentStepIndex = 1,
                verifiedStepIndexes = listOf(0),
            ),
            WorkflowRunSummary(
                workflowRunId = "wfr_unverified",
                workflowId = "wf_unverified",
                botId = "bot_1",
                name = "미확인 카드",
                status = WorkflowRunStatus.SUCCEEDED,
                stepCount = 2,
                completedSteps = 2,
                currentStepIndex = 2,
                verifiedStepIndexes = emptyList(),
            ),
        )

        compose.setContent {
            AgentFlowTheme {
                Surface(modifier = Modifier.fillMaxSize()) {
                    Column {
                        runs.forEach { run ->
                            WorkflowRunCard(
                                run = run,
                                canResolve = false,
                                isBusy = false,
                                scope = "mobile:owner",
                                estopActive = false,
                                onApprove = {},
                                onReject = {},
                            )
                        }
                    }
                }
            }
        }

        compose.waitForIdle()
        compose.onNodeWithText("승인 대기").assertExists()
        compose.onNodeWithText("코딩 완료 검증 대기").assertExists()
        compose.onNodeWithText("확인 필요").assertExists()
        compose.onNodeWithText("코딩 검증 완료").assertExists()
        compose.onNodeWithText("기록상 완료 · 코딩 검증 미확인").assertExists()
    }
}
