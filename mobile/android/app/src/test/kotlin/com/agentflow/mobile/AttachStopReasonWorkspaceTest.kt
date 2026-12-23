package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AttachStopReason
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.BotFlow
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.GitWorkViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class AttachStopReasonWorkspaceTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun theProjectTaskTabSaysWhyATaskStopped() {
        val host = HostProfile(
            id = "host-1",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = "mobile:readonly",
            isActive = true,
            pairedAtEpochMs = 100L,
        )
        val stopped = EvidenceTarget(
            runId = "run-1",
            projectId = "one",
            title = "멈춘 작업",
            cardState = CardState.IDLE,
            sessionId = null,
            headSha = null,
            actions = emptyList(),
            stopReason = AttachStopReason("진전 없는 턴이 이어져 연결이 멈췄습니다.", "컴퓨터에서 이 작업을 확인해 주세요."),
        )
        val snapshot = DeskSnapshot(
            serverVersion = "1", generatedAt = "", estop = EstopState(false),
            bots = emptyList(), approvals = emptyList(), rooms = emptyList(), boardCards = emptyList(),
            notifications = emptyList(), evidence = listOf(stopped), orchestratorSessionId = null,
            projects = listOf(RegisteredProject("one", "책방")),
        )
        val workspace = WorkspaceViewModel(EmptyDesk, DevicePrefs(RuntimeEnvironment.getApplication()))
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspaceScreen(
                    host = host, snapshot = snapshot, splitProjects = false, selected = "one", onSelectProject = {},
                    online = true, scope = host.scope, workspace = workspace,
                    gitWork = GitWorkViewModel(EmptyDesk, FakeGitWork()),
                    onRefresh = {}, onSearch = {},
                    onRequest = {}, onSession = { _, _ -> }, onEvidence = {}, onModels = { Result.success(emptyList()) },
                    onBack = {}, onOpenDrawer = {}, onAllWork = {},
                )
            }
        }
        compose.onNodeWithText("이슈 · PR").performClick()
        listOf(
            "멈춘 작업",
            "멈춘 까닭: 진전 없는 턴이 이어져 연결이 멈췄습니다.",
            "다음에 할 일: 컴퓨터에서 이 작업을 확인해 주세요.",
        ).forEach { line ->
            compose.onNodeWithTag("project-detail-list").performScrollToNode(hasText(line))
            compose.onNodeWithText(line).assertIsDisplayed()
        }
    }

    private object EmptyDesk : TestWorkspace {
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
            Result.success(ProjectRecord.Note(""))
        override suspend fun catalog(host: HostProfile): Result<List<CatalogTool>> = Result.success(emptyList())
        override suspend fun installs(host: HostProfile): Result<List<InstalledTool>> = Result.success(emptyList())
        override suspend fun connectors(host: HostProfile): Result<List<ConnectorHealthSummary>> = Result.success(emptyList())
        override suspend fun tickets(host: HostProfile): Result<List<ChannelTicket>> = Result.success(emptyList())
        override suspend fun flowRuns(host: HostProfile): Result<List<WorkflowRunSummary>> = Result.success(emptyList())
        override suspend fun flows(host: HostProfile, bot: String): Result<List<BotFlow>> = Result.success(emptyList())
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> = Result.success("ok")
    }
}
