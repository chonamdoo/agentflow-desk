package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.AfParityRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.AfParityViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ProjectNameServerTest : WiringServerCase() {
    private inner class Wire(device: Device, token: String) {
        private val registry = ActiveHostRegistry().apply { update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs) }
        private val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        private val hosts = InMemoryHostRepository(listOf(device.host), token)
        private val expiry = SessionExpiry()
        val projects = AfParityRepositoryImpl(hosts, registry, NetworkModule.provideBotParityApi(retrofit), expiry, json)
        val workspace = WorkspaceRepository(hosts, registry, NetworkModule.provideWorkspaceApi(retrofit), expiry, { error("unused") })
    }

    private fun wireFor(device: Device, token: String) = Wire(device, token)

    private fun lockFakeAf() {
        val af = File(root, "bin/af").apply {
            writeText(
                listOf(
                    "#!/bin/sh",
                    "[ \"\$1 \$2\" = 'project add' ] || exit 1",
                    "printf '{\"project\":{\"id\":\"proj-named\",\"path\":\"%s\"},\"added\":true}\\n' \"\$3\"",
                ).joinToString("\n", postfix = "\n"),
            )
            setExecutable(true)
        }
        File(root, "data/tools.lock.json").writeText("""{"schema":1,"af":{"path":"${af.absolutePath}"}}""")
    }

    @Test
    fun theNameTypedOnTheScreenIsStoredOnTheRealServer() {
        lockFakeAf()
        val folder = File(root, "work/plain-folder").apply { mkdirs() }
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val staleToken = pairedToken(MobileScope.MOBILE_READONLY)
        val owner = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(staleToken, MobileScope.MOBILE_STANDARD.wire)
        val ownerWire = wireFor(owner, ownerToken)
        val staleWire = wireFor(staleReadonly, staleToken)
        fun load(): DeskSnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }

        assertTrue(runBlocking { staleWire.projects.addProject(staleReadonly.host, folder.absolutePath) }.isFailure)
        assertTrue(load().projects.none { it.projectId == "proj-named" })

        val adder = AfParityViewModel(ownerWire.projects).apply { bind(owner.host) }
        val workspace = WorkspaceViewModel(ownerWire.workspace, DevicePrefs(RuntimeEnvironment.getApplication()))
        var snapshot by mutableStateOf(load())
        var selected by mutableStateOf<String?>(null)
        compose.setContent {
            AgentFlowTheme {
                WorkspaceScreen(
                    host = owner.host, snapshot = snapshot, splitProjects = false,
                    selected = selected, onSelectProject = { selected = it },
                    online = true, scope = owner.host.scope, workspace = workspace,
                    onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> }, onEvidence = {},
                    onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                    onAddProjectAf = adder::addProjectAwait,
                    readProjectNames = adder::projectNamesAwait,
                )
            }
        }
        compose.onNodeWithText("필터 및 작업").performClick()
        compose.onNodeWithText("프로젝트 추가").performClick()
        compose.onNodeWithText("프로젝트 이름").performTextInput("광고 문구")
        compose.onNodeWithText("연결된 컴퓨터의 폴더 절대 경로").performTextInput(folder.absolutePath)
        compose.onNodeWithText("추가").performClick()

        await { selected == "proj-named" }
        await { load().projects.singleOrNull { it.projectId == "proj-named" }?.name == "광고 문구" }
        compose.runOnIdle { snapshot = load() }
        compose.onNodeWithText("광고 문구").assertIsDisplayed()

        val refused = runBlocking {
            staleWire.workspace.edit(staleReadonly.host, WorkspaceEdit.Name("proj-named", "바꾼 이름"))
        }
        assertEquals("이 기기에는 권한이 없습니다.", refused.exceptionOrNull()?.message)
        assertEquals("광고 문구", load().projects.single { it.projectId == "proj-named" }.name)
    }

    @Test
    fun aProjectTheScreenHasNotSeenKeepsItsStoredName() {
        lockFakeAf()
        val folder = File(root, "work/plain-folder").apply { mkdirs() }
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val owner = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val wire = wireFor(owner, ownerToken)
        fun load(): DeskSnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
        val adder = AfParityViewModel(wire.projects).apply { bind(owner.host) }
        val workspace = WorkspaceViewModel(wire.workspace, DevicePrefs(RuntimeEnvironment.getApplication()))
        val stale = load()
        assertTrue(stale.projects.none { it.projectId == "proj-named" })
        runBlocking {
            wire.projects.addProject(owner.host, folder.absolutePath).getOrThrow()
            wire.workspace.edit(owner.host, WorkspaceEdit.Name("proj-named", "컴퓨터에서 지은 이름")).getOrThrow()
        }
        var selected by mutableStateOf<String?>(null)
        compose.setContent {
            AgentFlowTheme {
                WorkspaceScreen(
                    host = owner.host, snapshot = stale, splitProjects = false,
                    selected = selected, onSelectProject = { selected = it },
                    online = true, scope = owner.host.scope, workspace = workspace,
                    onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> }, onEvidence = {},
                    onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                    onAddProjectAf = adder::addProjectAwait,
                    readProjectNames = adder::projectNamesAwait,
                )
            }
        }
        compose.onNodeWithText("필터 및 작업").performClick()
        compose.onNodeWithText("프로젝트 추가").performClick()
        compose.onNodeWithText("프로젝트 이름").performTextInput("휴대폰에서 적은 이름")
        compose.onNodeWithText("연결된 컴퓨터의 폴더 절대 경로").performTextInput(folder.absolutePath)
        compose.onNodeWithText("추가").performClick()

        await { selected == "proj-named" }
        assertEquals("컴퓨터에서 지은 이름", load().projects.single { it.projectId == "proj-named" }.name)

        call("DELETE", "/api/projects/proj-named")
        assertTrue(load().projects.none { it.projectId == "proj-named" })
        assertEquals("컴퓨터에서 지은 이름", runBlocking { adder.projectNamesAwait().getOrThrow() }["proj-named"])
    }
}
