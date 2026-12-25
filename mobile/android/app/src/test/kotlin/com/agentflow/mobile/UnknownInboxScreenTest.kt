package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.data.mapper.DeskMappers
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
import com.agentflow.mobile.ui.screens.NotificationsScreen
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
class UnknownInboxScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private fun row(id: String, kind: String, notify: String, title: String) =
        """{"id":"$id","kind":"$kind","notify":"$notify","status":"open","priority":"normal","title":"$title",""" +
            """"body":null,"projectId":null,"sessionId":null,"createdAt":"2026-12-23T01:00:00Z","attempts":1}"""

    private fun snapshot(): DeskSnapshot {
        val body = NetworkModule.provideJson().decodeFromString(
            SnapshotResponseDto.serializer(),
            """{"inbox":[${row("new-kind", "a_kind_from_a_newer_server", "a_notify_from_a_newer_server", "처음 보는 종류")},""" +
                """${row("known", "question", "needs_you", "배포 질문")}],""" +
                """"projects":[{"id":"p1","name":"위젯","path":"/work/widget"}],""" +
                """"sessions":[{"id":"s1","projectId":"p1","status":"idle","title":"위젯 대화"}]}""",
        )
        return DeskSnapshot(
            serverVersion = "9.0.0",
            generatedAt = "2026-12-23T01:00:00Z",
            estop = EstopState(active = false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = body.inbox.map(DeskMappers::mapNotification),
            evidence = emptyList(),
            orchestratorSessionId = null,
            projects = DeskMappers.mapRegisteredProjects(body.projects, body.sessions, body.af),
        )
    }

    private val host = HostProfile(
        id = "desk",
        displayName = "Desk",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
    )

    @Test
    fun theInboxProjectsAndConversationsStayOnScreenBesideUnknownRows() {
        val snapshot = snapshot()
        val idleWorkspace = IdleWorkspace()
        val workspace = WorkspaceViewModel(idleWorkspace, DevicePrefs(RuntimeEnvironment.getApplication()))
        val gitWork = GitWorkViewModel(idleWorkspace, FakeGitWork())
        var inbox by mutableStateOf(true)
        var selected by mutableStateOf<String?>(null)
        compose.setContent {
            AgentFlowTheme {
                if (inbox) {
                    NotificationsScreen(
                        entries = snapshot.notifications,
                        connected = true,
                        filter = NotificationFilter.ALL,
                        lastReadEpochMs = 0L,
                        nowMs = System.currentTimeMillis(),
                        onSelectFilter = {},
                        onMarkAllRead = {},
                        routeFor = { null },
                        onOpenRoute = {},
                        onBack = {},
                    )
                } else {
                    WorkspaceScreen(
                        host = host, snapshot = snapshot, splitProjects = false,
                        selected = selected, onSelectProject = { selected = it },
                        online = true, scope = host.scope, workspace = workspace, gitWork = gitWork,
                        onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> }, onEvidence = {},
                        onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                    )
                }
            }
        }

        compose.onNodeWithText("전체 2").assertIsDisplayed()
        compose.onNodeWithText("처음 보는 종류").assertIsDisplayed()
        compose.onNodeWithText("배포 질문").assertIsDisplayed()

        compose.runOnIdle { inbox = false }
        compose.onNodeWithText("위젯").performClick()
        compose.onNodeWithText("활성 대화 1개").performClick()
        compose.onNodeWithText("위젯 대화").assertIsDisplayed()
    }

    private class IdleWorkspace : Workspace {
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
            Result.failure(UnsupportedOperationException())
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
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> =
            Result.failure(UnsupportedOperationException())
    }
}
