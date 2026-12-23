package com.agentflow.mobile

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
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
class ProjectAddNameTest {
    @get:Rule
    val compose = createComposeRule()

    private class Edits : Workspace {
        val saved = mutableListOf<WorkspaceEdit>()
        var renameResult: Result<String> = Result.success("new")

        private fun <T> unused(): Result<T> = Result.failure(IllegalStateException("unused"))
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> {
            saved += change
            return renameResult
        }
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
    }

    private val edits = Edits()
    private val addedPaths = mutableListOf<String>()
    private var projects by mutableStateOf(listOf(RegisteredProject("old", "책방")))
    private var selected by mutableStateOf<String?>(null)
    private var serverProjects: Result<Map<String, String>> = Result.success(mapOf("old" to "책방"))
    private var addAnswer: CompletableDeferred<Unit>? = null

    private fun add(returnedId: String, name: String, restoration: StateRestorationTester? = null) {
        val host = HostProfile(id = "h", displayName = "컴퓨터", baseUrl = "http://127.0.0.1:1", transportKind = TailscaleTransportKind.LAN_FALLBACK)
        val workspace = WorkspaceViewModel(edits, DevicePrefs(RuntimeEnvironment.getApplication()))
        val content: @Composable () -> Unit = {
            AgentFlowTheme {
                WorkspaceScreen(
                    host = host,
                    snapshot = DeskSnapshot(
                        serverVersion = "1", generatedAt = "", estop = EstopState(false),
                        bots = emptyList(), approvals = emptyList(), rooms = emptyList(), boardCards = emptyList(),
                        notifications = emptyList(), evidence = emptyList(), orchestratorSessionId = null,
                        projects = projects,
                    ),
                    splitProjects = false, selected = selected, onSelectProject = { selected = it },
                    online = true, scope = host.scope, workspace = workspace,
                    onRefresh = {
                        if (projects.none { it.projectId == returnedId }) projects = projects + RegisteredProject(returnedId, "folder")
                    },
                    onSearch = {}, onRequest = {}, onSession = { _, _ -> }, onEvidence = {},
                    onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                    onAddProjectAf = { path ->
                        addedPaths += path
                        addAnswer?.await()
                        Result.success(returnedId)
                    },
                    readProjectNames = { serverProjects },
                )
            }
        }
        if (restoration == null) compose.setContent(content) else restoration.setContent(content)
        compose.onNodeWithText("필터 및 작업").performClick()
        compose.onNodeWithText("프로젝트 추가").performClick()
        compose.onNodeWithText("프로젝트 이름").performTextInput(name)
        compose.onNodeWithText("연결된 컴퓨터의 폴더 절대 경로").performTextInput("/work/folder")
        compose.onNodeWithText("추가").performClick()
        compose.waitForIdle()
    }

    @Test
    fun theTypedNameIsSavedOnTheNewProject() {
        add("new", "광고 문구")

        assertEquals(listOf("/work/folder"), addedPaths)
        assertEquals(listOf<WorkspaceEdit>(WorkspaceEdit.Name("new", "광고 문구")), edits.saved)
        compose.onNodeWithText("이름이 저장되지 않았습니다").assertDoesNotExist()
    }

    @Test
    fun aFailedRenameSaysTheProjectExistsAndDoesNotAddItAgain() {
        edits.renameResult = Result.failure(IllegalStateException("이 기기에는 권한이 없습니다."))

        add("new", "광고 문구")

        assertEquals(1, addedPaths.size)
        assertEquals("new", selected)
        compose.onNodeWithText("프로젝트는 추가했습니다", substring = true).assertIsDisplayed()
        compose.onNodeWithText("이 기기에는 권한이 없습니다.", substring = true).assertIsDisplayed()
    }

    @Test
    fun theUnsavedNameNoticeSurvivesTheScreenBeingCreatedAgain() {
        edits.renameResult = Result.failure(IllegalStateException("이 기기에는 권한이 없습니다."))
        val restoration = StateRestorationTester(compose)
        add("new", "광고 문구", restoration)

        restoration.emulateSavedInstanceStateRestore()

        compose.onNodeWithText("프로젝트는 추가했습니다", substring = true).assertIsDisplayed()
    }

    @Test
    fun theNameIsStillSavedWhenTheScreenIsCreatedAgainWhileAdding() {
        val answer = CompletableDeferred<Unit>()
        addAnswer = answer
        val restoration = StateRestorationTester(compose)
        add("new", "광고 문구", restoration)

        restoration.emulateSavedInstanceStateRestore()
        compose.runOnIdle { answer.complete(Unit) }
        compose.waitForIdle()

        assertEquals(1, addedPaths.size)
        assertEquals(listOf<WorkspaceEdit>(WorkspaceEdit.Name("new", "광고 문구")), edits.saved)
    }

    @Test
    fun aFolderTheScreenDoesNotKnowYetKeepsTheNameTheServerHas() {
        serverProjects = Result.success(mapOf("old" to "책방", "pc" to "컴퓨터에서 지은 이름"))

        add("pc", "휴대폰에서 적은 이름")

        assertEquals(listOf("/work/folder"), addedPaths)
        assertEquals(emptyList<WorkspaceEdit>(), edits.saved)
        compose.onNodeWithText("'컴퓨터에서 지은 이름' 이름을 그대로 둡니다", substring = true).assertIsDisplayed()
    }

    @Test
    fun anUnreadableProjectListAddsNothingAndKeepsWhatWasTyped() {
        serverProjects = Result.failure(IllegalStateException("서버에 연결할 수 없습니다."))

        add("new", "광고 문구")

        assertEquals(emptyList<String>(), addedPaths)
        assertEquals(emptyList<WorkspaceEdit>(), edits.saved)
        compose.onNodeWithText("프로젝트를 추가하지 않았습니다", substring = true).assertIsDisplayed()
        compose.onNodeWithText("광고 문구").assertIsDisplayed()
        compose.onNodeWithText("/work/folder").assertIsDisplayed()
    }

    @Test
    fun anAlreadyRegisteredFolderKeepsItsName() {
        add("old", "다른 이름")

        assertEquals(emptyList<WorkspaceEdit>(), edits.saved)
        compose.onNodeWithText("'책방' 이름을 그대로 둡니다", substring = true).assertIsDisplayed()
    }
}
