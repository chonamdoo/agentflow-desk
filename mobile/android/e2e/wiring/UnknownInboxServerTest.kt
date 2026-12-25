package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.GitWorkRepository
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.NotificationsScreen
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
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class UnknownInboxServerTest : WiringServerCase() {
    private fun workspaceFor(device: Device, token: String): WorkspaceRepository {
        val registry = ActiveHostRegistry().apply { update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs) }
        val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        return WorkspaceRepository(
            InMemoryHostRepository(listOf(device.host), token),
            registry,
            NetworkModule.provideWorkspaceApi(retrofit),
            SessionExpiry(),
            { error("unused") },
        )
    }

    private fun gitWorkFor(device: Device, token: String, workspace: WorkspaceRepository): GitWorkViewModel {
        val registry = ActiveHostRegistry().apply { update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs) }
        val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        val git = GitWorkRepository(
            InMemoryHostRepository(listOf(device.host), token),
            registry,
            NetworkModule.provideGitWorkApi(retrofit),
            SessionExpiry(),
        )
        return GitWorkViewModel(workspace, git)
    }

    @Test
    fun unknownInboxRowsFromTheRealServerDoNotHideTheRest() {
        val folder = File(root, "work").absolutePath
        val projectId = call("POST", "/api/projects", """{"name":"위젯","source":{"type":"local","path":"$folder"}}""")
            .getValue("project").jsonObject.text("id")
        call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","projectId":"$projectId","cwd":"$folder","title":"위젯 대화"}""",
        )
        sqlite(
            "INSERT INTO inbox_items(id,kind,status,title,created_at,updated_at,notify) VALUES " +
                "('new-kind','a_kind_from_a_newer_server','open','처음 보는 종류','2026-12-23T01:00:00Z','2026-12-23T01:00:00Z','a_notify_from_a_newer_server')," +
                "('known','question','open','배포 질문','2026-12-23T00:00:00Z','2026-12-23T00:00:00Z','needs_you');",
        )
        val token = pairedToken(MobileScope.MOBILE_READONLY)
        val phone = Device(token, MobileScope.MOBILE_READONLY.wire)

        val snapshot = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }
        assertEquals(setOf("new-kind", "known"), snapshot.notifications.map { it.id }.toSet())

        val workspaceRepository = workspaceFor(phone, token)
        val workspace = WorkspaceViewModel(workspaceRepository, DevicePrefs(RuntimeEnvironment.getApplication()))
        val gitWork = gitWorkFor(phone, token, workspaceRepository)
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
                        host = phone.host, snapshot = snapshot, splitProjects = false,
                        selected = selected, onSelectProject = { selected = it },
                        online = true, scope = phone.host.scope, workspace = workspace, gitWork = gitWork,
                        onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> }, onEvidence = {},
                        onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                    )
                }
            }
        }

        compose.onNodeWithText("처음 보는 종류").assertIsDisplayed()
        compose.onNodeWithText("배포 질문").assertIsDisplayed()

        compose.runOnIdle { inbox = false }
        compose.onNodeWithText("위젯").performClick()
        compose.onNodeWithText("활성 대화 1개").performClick()
        compose.onNodeWithText("위젯 대화").assertIsDisplayed()
    }
}
