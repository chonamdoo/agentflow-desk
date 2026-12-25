package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.ProjectBot
import com.agentflow.mobile.domain.repository.ProjectGithubCount
import com.agentflow.mobile.domain.repository.ProjectOverviewRepository
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.ProjectOverviewViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.time.Instant
import java.time.temporal.ChronoUnit
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ProjectOverviewScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private class Figures : ProjectOverviewRepository {
        val issues = mutableMapOf<String, CompletableDeferred<Result<ProjectGithubCount>>>()
        var pulls: Result<ProjectGithubCount> = Result.success(ProjectGithubCount.Counted(50, true, false))
        var bots: Result<List<ProjectBot>> = Result.success(emptyList())
        var issueReads = 0

        fun issues(project: String) = issues.getOrPut(project) { CompletableDeferred() }

        override suspend fun openIssues(host: HostProfile, projectId: String, repositoryKnown: Boolean): Result<ProjectGithubCount> {
            issueReads++
            return issues(projectId).await()
        }

        override suspend fun openPulls(host: HostProfile, projectId: String, repositoryKnown: Boolean) = pulls

        override suspend fun bots(host: HostProfile, projectId: String) = bots
    }

    private val figures = Figures()
    private var selected by mutableStateOf<String?>("one")

    private fun show() {
        val host = HostProfile(id = "h", displayName = "컴퓨터", baseUrl = "http://127.0.0.1:1", transportKind = TailscaleTransportKind.LAN_FALLBACK, scope = MobileScope.MOBILE_READONLY.wire)
        val snapshot = DeskSnapshot(
            serverVersion = "1", generatedAt = "", estop = EstopState(false),
            bots = emptyList(), approvals = emptyList(), rooms = emptyList(), boardCards = emptyList(),
            notifications = emptyList(), evidence = emptyList(), orchestratorSessionId = null,
            projects = listOf(RegisteredProject("one", "책방"), RegisteredProject("two", "여행")),
        )
        val workspace = WorkspaceViewModel(NoWorkspace, DevicePrefs(RuntimeEnvironment.getApplication()))
        val overview = ProjectOverviewViewModel(figures)
        compose.setContent {
            AgentFlowTheme {
                WorkspaceScreen(
                    host = host, snapshot = snapshot, splitProjects = false,
                    selected = selected, onSelectProject = { selected = it },
                    online = true, scope = host.scope, workspace = workspace,
                    onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> }, onEvidence = {},
                    onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                    overview = overview,
                )
            }
        }
    }

    private fun within(tag: String, text: String): SemanticsNodeInteraction =
        compose.onNode(hasText(text, substring = true) and hasAnyAncestor(hasTestTag(tag)), useUnmergedTree = true)

    @Test
    fun loadingThenCountsAndAnotherProjectNeverShowsTheOldNumber() {
        show()
        within("overview-issues", "읽는 중").assertIsDisplayed()
        within("overview-pulls", "50개 이상").assertIsDisplayed()

        compose.runOnIdle { figures.issues("one").complete(Result.success(ProjectGithubCount.Counted(7, false, false))) }
        within("overview-issues", "7개").assertIsDisplayed()

        compose.runOnIdle { selected = "two" }
        within("overview-issues", "읽는 중").assertIsDisplayed()
        within("overview-issues", "7개").assertDoesNotExist()

        compose.runOnIdle { figures.issues("two").complete(Result.success(ProjectGithubCount.Counted(0, false, false))) }
        within("overview-issues", "0개").assertIsDisplayed()
    }

    @Test
    fun aFailedReadAndAMissingConnectionAreNotZeroAndCanBeReadAgain() {
        figures.issues("one").complete(Result.failure(IllegalStateException("연결이 끊겼습니다.")))
        figures.pulls = Result.success(ProjectGithubCount.NotConnected(null))
        show()
        within("overview-issues", "읽지 못함").assertIsDisplayed()
        within("overview-issues", "0개").assertDoesNotExist()
        within("overview-pulls", "GitHub 연결 없음").assertIsDisplayed()

        compose.onNodeWithTag("overview-reload").performScrollTo().performClick()

        compose.runOnIdle { assertEquals(2, figures.issueReads) }
    }

    @Test
    fun aDisconnectedProjectWithCachedCountDoesNotLookLive() {
        val threeDaysAgo = Instant.now().minus(3, ChronoUnit.DAYS).toString()
        val stale = ProjectGithubCount.Counted(0, atLeast = false, syncFailed = false, syncedAt = threeDaysAgo)
        figures.issues("one").complete(Result.success(ProjectGithubCount.NotConnected(null, previous = stale)))
        show()

        compose.onNode(
            hasText("GitHub 연결 없음") and hasAnyAncestor(hasTestTag("overview-issues")),
            useUnmergedTree = true,
        ).assertIsDisplayed()
        within("overview-issues", "연결 해제 전 예전 값: 0개").assertIsDisplayed()
        within("overview-issues", "3일 전 확인").assertIsDisplayed()
        compose.onNode(
            hasText("0개") and hasAnyAncestor(hasTestTag("overview-issues")),
            useUnmergedTree = true,
        ).assertDoesNotExist()
    }

    @Test
    fun aFetchedCountSaysHowLongAgoItWasFetched() {
        val threeDaysAgo = Instant.now().minus(3, ChronoUnit.DAYS).toString()
        figures.issues("one").complete(Result.success(ProjectGithubCount.Counted(0, false, false, syncedAt = threeDaysAgo)))
        figures.pulls = Result.success(ProjectGithubCount.Counted(2, false, false))
        show()

        within("overview-issues", "3일 전 확인").assertIsDisplayed()
        within("overview-pulls", "확인").assertDoesNotExist()
    }

    @Test
    fun theProjectBotsAreNamedOnTheBotTab() {
        figures.bots = Result.success(listOf(ProjectBot("a", "점검 봇", "reviewer", "paused")))
        show()

        compose.onNodeWithText("담당 봇").performClick()

        compose.onNodeWithText("담당 봇 1개").assertIsDisplayed()
        compose.onNodeWithText("점검 봇").assertIsDisplayed()
        compose.onNodeWithText("reviewer · 일시 정지").assertIsDisplayed()
    }

    private object NoWorkspace : Workspace {
        private fun <T> unused(): Result<T> = Result.failure(IllegalStateException("unused"))
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> = unused()
        override suspend fun catalog(host: HostProfile) = unused<List<com.agentflow.mobile.domain.repository.CatalogTool>>()
        override suspend fun installs(host: HostProfile) = unused<List<com.agentflow.mobile.domain.repository.InstalledTool>>()
        override suspend fun connectors(host: HostProfile) = unused<List<com.agentflow.mobile.core.model.ConnectorHealthSummary>>()
        override suspend fun tickets(host: HostProfile) = unused<List<com.agentflow.mobile.domain.repository.ChannelTicket>>()
        override suspend fun flowRuns(host: HostProfile) = unused<List<com.agentflow.mobile.core.model.WorkflowRunSummary>>()
        override suspend fun flows(host: HostProfile, bot: String) = unused<List<com.agentflow.mobile.domain.repository.BotFlow>>()
        override suspend fun imageEngines(host: HostProfile) = unused<List<com.agentflow.mobile.domain.repository.ImageEngine>>()
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?) = unused<WorkspacePage<TranscriptHit>>()
        override suspend fun archive(host: HostProfile, project: String, cursor: String?) = unused<WorkspacePage<ProjectSessionSummary>>()
        override suspend fun vision(host: HostProfile, project: String) = unused<String>()
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit) = unused<String>()
    }
}
