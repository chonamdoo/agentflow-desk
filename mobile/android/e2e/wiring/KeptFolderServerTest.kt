package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.GitWorkRepository
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.GitWorkViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class KeptFolderServerTest : WiringServerCase() {
    private fun repository(device: Device, token: String): WorkspaceRepository {
        val registry = ActiveHostRegistry().apply { update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs) }
        val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        val hosts = InMemoryHostRepository(listOf(device.host), token)
        return WorkspaceRepository(hosts, registry, NetworkModule.provideWorkspaceApi(retrofit), SessionExpiry(), { error("unused") })
    }

    private fun gitWork(device: Device, token: String, workspace: WorkspaceRepository): GitWorkViewModel {
        val registry = ActiveHostRegistry().apply { update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs) }
        val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        val hosts = InMemoryHostRepository(listOf(device.host), token)
        val git = GitWorkRepository(hosts, registry, NetworkModule.provideGitWorkApi(retrofit), SessionExpiry())
        return GitWorkViewModel(workspace, git)
    }

    private fun addProject(): String {
        val folder = File(root, "work/book").apply { mkdirs() }
        return call("POST", "/api/projects", """{"name":"책방","source":{"type":"local","path":"${folder.absolutePath}"}}""")
            .getValue("project").jsonObject.text("id")
    }

    private fun conversation(project: String, title: String, origin: String? = null): String {
        val id = call("POST", "/api/sessions", """{"projectId":"$project","role":"agent","title":"$title"}""").text("sessionId")
        if (origin != null) {
            val folder = File(root, "work/$origin").apply { mkdirs() }
            sqlite("UPDATE sessions SET worktree_path='${folder.absolutePath}', worktree_origin='$origin' WHERE id='$id';")
        }
        return id
    }

    private fun stillActive(id: String) = sqlite("SELECT archived_at IS NULL FROM sessions WHERE id='$id';") == "1"

    private fun says(text: String) = compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun archiveTheOnlyConversation() {
        compose.onNodeWithText("보관").performScrollTo().performClick()
        compose.onNode(hasText("보관") and hasAnyAncestor(isDialog())).performClick()
        await { compose.onAllNodes(isDialog()).fetchSemanticsNodes().isEmpty() }
    }

    @Test
    fun theReasonTheRealServerKeptTheFolderIsShownAfterArchiving() {
        val project = addProject()
        val external = conversation(project, "밖에서 만든 폴더", "external")
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val owner = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)
        fun load(): DeskSnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }

        val refused = runBlocking { repository(staleReadonly, readonlyToken).archiveSession(staleReadonly.host, external) }
        assertEquals("이 기기의 권한으로는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요.", refused.exceptionOrNull()?.message)
        assertEquals(true, stillActive(external))

        val workspaceRepository = repository(owner, ownerToken)
        val workspace = WorkspaceViewModel(workspaceRepository, DevicePrefs(RuntimeEnvironment.getApplication()))
        val gitWork = gitWork(owner, ownerToken, workspaceRepository)
        var snapshot by mutableStateOf(load())
        compose.setContent {
            AgentFlowTheme {
                WorkspaceScreen(
                    host = owner.host, snapshot = snapshot, splitProjects = false,
                    selected = project, onSelectProject = {},
                    online = true, scope = owner.host.scope, workspace = workspace, gitWork = gitWork,
                    onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> }, onEvidence = {},
                    onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                )
            }
        }
        compose.onNodeWithText("이슈 · PR").performClick()
        val externalNotice = "외부 작업 폴더 보존됨\n외부에서 등록한 폴더를 보존했습니다."
        archiveTheOnlyConversation()
        await { says(externalNotice) }
        compose.onNodeWithText("보관 결과").assertIsDisplayed()
        assertEquals(false, stillActive(external))
        assertEquals(true, File(root, "work/external").isDirectory)

        val unproven = conversation(project, "지문 없는 폴더", "desk_created")
        compose.runOnIdle { snapshot = load() }
        archiveTheOnlyConversation()
        await { says("변경된 작업 폴더 보존됨\n등록 지문을 확인할 수 없어 폴더를 보존했습니다.") }
        assertEquals(false, stillActive(unproven))

        val plain = conversation(project, "폴더 없는 대화")
        compose.runOnIdle { snapshot = load() }
        archiveTheOnlyConversation()
        await { !stillActive(plain) }
        compose.onNodeWithText("보관 결과").assertDoesNotExist()
    }
}
