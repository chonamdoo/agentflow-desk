package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ModelServiceTier
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.components.ChatModelPickerChips
import com.agentflow.mobile.ui.components.ChatModelPickerContent
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.screens.GENERAL_PROJECT_CHAT_REDIRECT_NOTICE
import com.agentflow.mobile.ui.screens.ProjectAddFormContent
import com.agentflow.mobile.ui.screens.ProjectTab
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.ui.screens.resolveProjectTabAccess
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class P000bAndFastModeUiTest {
    @get:Rule
    val compose = createComposeRule()

    private val host = HostProfile(
        id = "host-1",
        displayName = "desk.tail9f.ts.net",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        pairedAtEpochMs = 1L,
        scope = "mobile:owner",
    )

    @Test
    fun generalProjectHidesWorkPrTabAndRedirectsWithSingleNotice() {
        val (redirectedTasks, tasksNotice) = resolveProjectTabAccess(ProjectMode.GENERAL, ProjectTab.TASKS)
        assertEquals(ProjectTab.OVERVIEW, redirectedTasks)
        assertEquals(GENERAL_PROJECT_CHAT_REDIRECT_NOTICE, tasksNotice)

        val (redirectedGit, gitNotice) = resolveProjectTabAccess(ProjectMode.GENERAL, ProjectTab.GIT)
        assertEquals(ProjectTab.OVERVIEW, redirectedGit)
        assertEquals(GENERAL_PROJECT_CHAT_REDIRECT_NOTICE, gitNotice)

        val (codingTasks, codingNotice) = resolveProjectTabAccess(ProjectMode.CODING, ProjectTab.TASKS)
        assertEquals(ProjectTab.TASKS, codingTasks)
        assertNull(codingNotice)

        val generalProject = RegisteredProject(
            projectId = "p-gen",
            name = "원고",
            path = "/Users/dev/AgentFlow/notes",
            projectMode = ProjectMode.GENERAL,
        )
        val snapshot = DeskSnapshot(
            serverVersion = "1.0.0",
            generatedAt = "2026-12-28T00:00:00Z",
            estop = EstopState(active = false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
            projects = listOf(generalProject),
            approvalFeedState = ApprovalFeedState.Loaded(emptyList()),
            projectModesAvailable = true,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    WorkspaceScreen(
                        host = host,
                        snapshot = snapshot,
                        splitProjects = false,
                        selected = generalProject.projectId,
                        onSelectProject = {},
                        online = true,
                        scope = "mobile:owner",
                        workspace = WorkspaceViewModel(StubWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication())),
                        onRefresh = {},
                        onSearch = {},
                        onRequest = {},
                        onSession = { _, _ -> },
                        onEvidence = {},
                        onModels = { Result.success(emptyList()) },
                        onBack = {},
                        onOpenDrawer = {},
                        onAllWork = {},
                        lastReadEpochMs = 0L,
                        initialTab = ProjectTab.TASKS,
                    )
                }
            }
        }
        compose.waitForIdle()
        compose.onNodeWithTag("general-project-redirect-notice").assertIsDisplayed()
        compose.onAllNodesWithText(GENERAL_PROJECT_CHAT_REDIRECT_NOTICE).assertCountEquals(1)
        compose.onAllNodesWithText("이슈 · PR").assertCountEquals(0)
        compose.onAllNodesWithText("열린 이슈").assertCountEquals(0)
        compose.onAllNodesWithText("열린 PR").assertCountEquals(0)
    }

    @Test
    fun projectAddFormShowsGeneralModeOnlyWhenCapabilityAvailable() {
        var createdMode: ProjectMode? = null
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column {
                    ProjectAddFormContent(
                        input = "원고",
                        onInputChange = {},
                        path = "",
                        onPathChange = {},
                        writable = true,
                        busy = false,
                        busyEmptyProject = false,
                        validLocalPath = false,
                        error = null,
                        emptyProjectConflict = null,
                        onCreateEmptyProject = {},
                        onOpenExistingProject = null,
                        onAddLocalProject = {},
                        projectModesAvailable = true,
                        onCreateEmptyProjectWithMode = { _, mode -> createdMode = mode },
                    )
                }
            }
        }
        compose.onNodeWithTag("empty-project-mode-section").assertIsDisplayed()
        compose.onNodeWithTag("empty-project-mode-general").performClick()
        compose.onNodeWithTag("empty-project-submit").performClick()
        assertEquals(ProjectMode.GENERAL, createdMode)
    }

    @Test
    fun modelPickerShowsSpeedSectionOnlyForModelsWithServiceTiersAndUpdatesPill() {
        val modelWithTiers = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "model-a",
            label = "Model A",
            efforts = listOf("low", "high"),
            serviceTiers = listOf(
                ModelServiceTier(id = "fast", label = "Fast", description = "2배 속도 · 사용량 증가"),
                ModelServiceTier(id = "ultrafast", label = "Ultra", description = "가장 빠른 응답"),
            ),
        )
        val modelWithoutTiers = ChatModelOption(
            accountId = "acc-2",
            provider = "provider-b",
            model = "model-b",
            label = "Model B",
            efforts = listOf("medium"),
        )
        var selected: ChatModelOption? = null

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    val snackbar = remember { SnackbarHostState() }
                    ChatModelPickerContent(
                        result = Result.success(listOf(modelWithTiers, modelWithoutTiers)),
                        selected = modelWithTiers,
                        currentModel = null,
                        permission = null,
                        refresh = null,
                        retryEnabled = true,
                        snackbar = snackbar,
                        onRetry = {},
                        onSelectModel = { selected = it },
                        onSelectEffort = { selected = it },
                        onBack = {},
                    )
                }
            }
        }

        compose.onNodeWithTag("model-picker-speed").assertIsDisplayed().performClick()
        compose.onNodeWithTag("model-picker-speed-option-standard").assertIsDisplayed()
        compose.onNodeWithTag("model-picker-speed-option-fast").assertIsDisplayed()
        compose.onNodeWithTag("model-picker-speed-option-ultrafast").assertIsDisplayed()
        compose.onNodeWithText("빠름").assertIsDisplayed()
        compose.onNodeWithText("초고속").assertIsDisplayed()
        compose.onNodeWithText("2배 속도 · 사용량 증가").assertIsDisplayed()
        compose.onNodeWithText("가장 빠른 응답").assertIsDisplayed()
        compose.onNodeWithTag("model-picker-speed-option-ultrafast").performClick()
        assertEquals("ultrafast", selected?.serviceTier)
    }

    @Test
    fun modelPickerHidesSpeedSectionWhenModelHasNoServiceTiers() {
        val modelWithoutTiers = ChatModelOption(
            accountId = "acc-2",
            provider = "provider-b",
            model = "model-b",
            label = "Model B",
            efforts = listOf("medium"),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    val snackbar = remember { SnackbarHostState() }
                    ChatModelPickerContent(
                        result = Result.success(listOf(modelWithoutTiers)),
                        selected = modelWithoutTiers,
                        currentModel = null,
                        permission = null,
                        refresh = null,
                        retryEnabled = true,
                        snackbar = snackbar,
                        onRetry = {},
                        onSelectModel = {},
                        onSelectEffort = {},
                        onBack = {},
                    )
                }
            }
        }
        compose.onAllNodesWithTag("model-picker-speed").assertCountEquals(0)
    }

    @Test
    fun projectAddFormHidesGeneralModeWhenCapabilityUnavailable() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column {
                    ProjectAddFormContent(
                        input = "원고",
                        onInputChange = {},
                        path = "",
                        onPathChange = {},
                        writable = true,
                        busy = false,
                        busyEmptyProject = false,
                        validLocalPath = false,
                        error = null,
                        emptyProjectConflict = null,
                        onCreateEmptyProject = {},
                        onOpenExistingProject = null,
                        onAddLocalProject = {},
                        projectModesAvailable = false,
                        onCreateEmptyProjectWithMode = { _, _ -> },
                    )
                }
            }
        }
        compose.onAllNodesWithTag("empty-project-mode-section").assertCountEquals(0)
    }

    @Test
    fun composerPillShowsSpeedSuffixWhenNonStandard() {
        val fastModel = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "model-a",
            label = "Model A",
            serviceTiers = listOf(ModelServiceTier(id = "fast", label = "Fast")),
            serviceTier = "fast",
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    ChatModelPickerChips(
                        selected = fastModel,
                        enabled = true,
                        showEffortChip = false,
                        onOpenModel = {},
                        onOpenEffort = {},
                    )
                }
            }
        }
        compose.onNodeWithText("· 빠름").assertIsDisplayed()
    }

    @Test
    fun composerPillHidesSpeedSuffixWhenStandard() {
        val standardModel = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "model-a",
            label = "Model A",
            serviceTiers = listOf(ModelServiceTier(id = "fast", label = "Fast")),
        ).withServiceTier(null)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    ChatModelPickerChips(
                        selected = standardModel,
                        enabled = true,
                        showEffortChip = false,
                        onOpenModel = {},
                        onOpenEffort = {},
                    )
                }
            }
        }
        compose.onAllNodesWithText("· 빠름").assertCountEquals(0)
    }

    private class StubWorkspace : Workspace {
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
