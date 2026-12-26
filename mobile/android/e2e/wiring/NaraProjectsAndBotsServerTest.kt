package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.BotCatalogScreen
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.BotCatalogUiState
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class NaraProjectsAndBotsServerTest : WiringServerCase() {
    @Test
    fun realServerSnapshotDrivesNaraProjectsFilterBotCatalogAndRoomSheet() {
        val workDir = File(root, "work")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"nara-proj-3567","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Nara session 3567"}""",
        ).text("sessionId")
        call("POST", "/api/bots", """{"botId":"bot-alpha","slug":"bot-alpha","displayName":"편집 봇","role":"ops","agentHarness":"claude"}""")
        call("POST", "/api/bots", """{"botId":"bot-beta","slug":"bot-beta","displayName":"검토 봇","role":"ops","agentHarness":"claude"}""")

        val device = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val createdRoom = runBlocking {
            device.rooms.createRoom(
                name = "영상 편집 방",
                botIds = listOf("bot-alpha", "bot-beta"),
                mode = "pipeline",
                maxHops = 4,
                coordinatorBotId = null,
                starterPrompt = null,
            ).getOrThrow()
        }
        val snapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val owningProject = snapshot.projects.firstOrNull { project ->
            project.projectId == projectId && project.sessions.any { it.sessionId == sessionId }
        } ?: snapshot.projects.firstOrNull { project ->
            project.sessions.any { it.sessionId == sessionId }
        }
        assertNotNull(owningProject)
        assertTrue(snapshot.bots.any { it.botId == "bot-alpha" })
        assertTrue(snapshot.bots.any { it.botId == "bot-beta" })
        assertEquals("영상 편집 방", createdRoom.name)

        val workspaceVm = WorkspaceViewModel(NoopWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        var selectedProject by mutableStateOf<String?>(null)
        var screenMode by mutableStateOf("projects")
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                when (screenMode) {
                    "projects" -> WorkspaceScreen(
                        host = device.host,
                        snapshot = snapshot,
                        splitProjects = false,
                        selected = selectedProject,
                        onSelectProject = { selectedProject = it },
                        online = true,
                        scope = device.host.scope,
                        workspace = workspaceVm,
                        onRefresh = {},
                        onSearch = {},
                        onRequest = {},
                        onSession = { _, _ -> },
                        onEvidence = {},
                        onModels = { Result.success(emptyList()) },
                        onBack = {},
                        onOpenDrawer = {},
                        onAllWork = {},
                    )
                    "bots" -> BotCatalogScreen(
                        state = BotCatalogUiState(),
                        installedBots = snapshot.bots.toImmutableList(),
                        scope = device.host.scope,
                        estopActive = snapshot.estop.active,
                        hostMode = HostMode.NORMAL,
                        onSelectCategory = {},
                        onRetry = {},
                        onToggleBotPaused = { _, _ -> },
                        onOpenBot = {},
                        onBack = {},
                    )
                    else -> RoomThreadScreen(
                        state = RoomThreadUiState(roomId = createdRoom.roomId, room = createdRoom),
                        installedBots = snapshot.bots.toImmutableList(),
                        scope = device.host.scope,
                        estopActive = snapshot.estop.active,
                        hostMode = HostMode.NORMAL,
                        nowMs = System.currentTimeMillis(),
                        onEditInput = {},
                        onInsertMention = {},
                        onSendMessage = {},
                        onRetryDelivery = {},
                        onDiscardDelivery = {},
                        onUpdateRoom = { _, _, _ -> },
                        onStopRoom = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }

        compose.onNodeWithTag("project-filter-all").assertIsDisplayed()
        compose.onNodeWithTag("project-filter-running").assertIsDisplayed()
        compose.onNodeWithTag("project-filter-waiting").assertIsDisplayed()
        compose.onNodeWithTag("project-filter-unread").assertIsDisplayed()
        compose.onNodeWithTag("project-${checkNotNull(owningProject).projectId}").performClick()
        compose.onAllNodesWithText(owningProject.name).assertCountEquals(1)

        compose.runOnIdle { screenMode = "bots" }
        compose.onNodeWithTag("nara-part-head").assertIsDisplayed()
        compose.onNodeWithText("편집 봇").assertIsDisplayed()
        compose.onNodeWithText("검토 봇").assertIsDisplayed()

        compose.runOnIdle { screenMode = "room" }
        compose.onAllNodesWithText("영상 편집 방").assertCountEquals(1)
        compose.onNodeWithContentDescription("멤버 편집").performClick()
        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
    }

    private class NoopWorkspace : Workspace {
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
            Result.success(ProjectRecord.Note(""))
        override suspend fun catalog(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.CatalogTool>())
        override suspend fun installs(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.InstalledTool>())
        override suspend fun connectors(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.ConnectorHealthSummary>())
        override suspend fun tickets(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.ChannelTicket>())
        override suspend fun flowRuns(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.WorkflowRunSummary>())
        override suspend fun flows(host: HostProfile, bot: String) = Result.success(emptyList<com.agentflow.mobile.domain.repository.BotFlow>())
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> = Result.success("ok")
    }
}
