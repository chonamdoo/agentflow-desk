package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.api.ThinkNetworkModule
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.data.repository.ThinkRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceNotes
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.ThinkMemoViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.security.Security
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ThinkMemoServerTest : WiringServerCase() {
    private val opened = mutableListOf<String>()
    private var refreshed = 0
    private var snapshot by mutableStateOf<DeskSnapshot?>(null)

    private fun project(): String {
        File(root, "bin/claude").writeText(
            listOf(
                "#!/bin/sh",
                "IFS= read -r first || first=",
                "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-1\"}'",
            ).joinToString("\n", postfix = "\n"),
        )
        val folder = File(root, "work/memo").apply { mkdirs() }
        return call("POST", "/api/projects", """{"name":"메모","source":{"type":"local","path":"${folder.absolutePath}"}}""")
            .getValue("project").jsonObject.text("id")
    }

    private fun show(device: Device, token: String, projectId: String) {
        Security.addProvider(SoftwareAndroidKeyStore)
        val registry = ActiveHostRegistry().apply { update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs) }
        val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        val hosts = InMemoryHostRepository(listOf(device.host), token)
        val notes = WorkspaceNotes(RuntimeEnvironment.getApplication(), KeystoreTokenCipher())
        val workspace = WorkspaceViewModel(
            WorkspaceRepository(hosts, registry, NetworkModule.provideWorkspaceApi(retrofit), SessionExpiry(), { notes }),
            DevicePrefs(RuntimeEnvironment.getApplication()),
        )
        val think = ThinkMemoViewModel(
            ThinkRepositoryImpl(hosts, registry, ThinkNetworkModule.provideThinkApi(retrofit), SessionExpiry(), json),
        )
        compose.setContent {
            AgentFlowTheme {
                snapshot?.let { current ->
                    WorkspaceScreen(
                        host = device.host, snapshot = current, splitProjects = false,
                        selected = projectId, onSelectProject = {},
                        online = true, scope = device.host.scope, workspace = workspace,
                        onRefresh = { refreshed++ },
                        onSearch = {}, onRequest = {}, onSession = { id, _ -> opened += id }, onEvidence = {},
                        onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                        think = think,
                    )
                }
            }
        }
        compose.onNodeWithText("프로젝트 관리").performClick()
        openMemo()
    }

    private fun openMemo() {
        compose.onNodeWithText("생각 정리").performScrollTo().performClick()
        await { compose.onAllNodesWithTag("project-note").fetchSemanticsNodes().isNotEmpty() }
    }

    private fun send(text: String) {
        compose.onNodeWithTag("project-note").performTextInput(text)
        compose.onNodeWithTag("project-note-think").performScrollTo().performClick()
    }

    @Test
    fun aMemoBecomesAConversationThatIsListedOpensAndLeavesWhenArchived() {
        val projectId = project()
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        fun load(): DeskSnapshot = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }
        snapshot = load()
        show(phone, token, projectId)

        send("다음 분기에 무엇을 할까")
        await { opened.size == 1 }
        val sessionId = opened.single()

        assertEquals(1, refreshed)
        val after = load()
        assertEquals(sessionId, after.thinkSessions.first().sessionId)
        assertTrue(after.projects.single { it.projectId == projectId }.sessions.isEmpty())
        assertEquals("", runBlocking { phone.sessions.loadSession(sessionId).getOrThrow() }.session.projectId)

        compose.runOnIdle { snapshot = after }
        openMemo()
        compose.onNodeWithText("지난 생각 정리").performScrollTo().assertIsDisplayed()
        val title = after.thinkSessions.first().title
        await { compose.onAllNodesWithText(title).fetchSemanticsNodes().size == 1 }
        compose.onNodeWithText(title).performScrollTo().performClick()
        await { opened.size == 2 }
        assertEquals(sessionId, opened.last())

        call("POST", "/api/sessions/$sessionId/archive", "{}")
        assertTrue(load().thinkSessions.none { it.sessionId == sessionId })
    }

    @Test
    fun aViewOnlyConnectionIsRefusedByTheServerAndTheMemoStays() {
        val projectId = project()
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val staleToken = pairedToken(MobileScope.MOBILE_READONLY)
        val owner = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(staleToken, MobileScope.MOBILE_STANDARD.wire)
        fun load(): DeskSnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
        snapshot = load()
        show(staleReadonly, staleToken, projectId)

        send("보내지면 안 되는 메모")
        await { compose.onAllNodes(hasText("생각 정리를 시작하지 못했습니다", substring = true)).fetchSemanticsNodes().isNotEmpty() }

        assertEquals(emptyList<String>(), opened)
        assertTrue(load().thinkSessions.isEmpty())
        compose.onNodeWithText("보내지면 안 되는 메모").assertIsDisplayed()
    }
}
