package com.agentflow.mobile.e2e

import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ModelServiceTier
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.testProviders
import com.agentflow.mobile.ui.components.ChatModelPickerContent
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.screens.GENERAL_PROJECT_CHAT_REDIRECT_NOTICE
import com.agentflow.mobile.ui.screens.ProjectTab
import com.agentflow.mobile.ui.screens.WorkspaceScreen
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
class ProjectModesAndFastModeServerTest : WiringServerCase() {
    override fun startServer() {
        startDesk { deskRoot ->
            val af = File(deskRoot, "bin/af").apply {
                writeText("#!/bin/sh\nexit 0\n")
                setExecutable(true)
            }
            mapOf("AF_BIN" to af.absolutePath)
        }
    }

    @Test
    fun generalProjectRedirectAndFastModePickerWorkWithLiveSnapshot() {
        val folder = File(root, "notes").apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"노트","source":{"type":"local","path":"${folder.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")

        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val owner = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val registry = ActiveHostRegistry().apply {
            update(owner.host.baseUrl, token, owner.host.id, owner.host.pairedAtEpochMs)
        }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val workspaceRepo = WorkspaceRepository(
            InMemoryHostRepository(listOf(owner.host), token),
            registry,
            NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(http, json)),
            SessionExpiry(),
        ) { error("Unexpected notes") }
        val workspaceVm = WorkspaceViewModel(workspaceRepo, DevicePrefs(RuntimeEnvironment.getApplication()))
        val snapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
        val generalSnapshot = snapshot.copy(
            projectModesAvailable = true,
            projects = snapshot.projects.map { project ->
                if (project.projectId == projectId) {
                    project.copy(projectMode = ProjectMode.GENERAL)
                } else {
                    project
                }
            },
        )
        compose.setContent {
            AgentFlowTheme {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    WorkspaceScreen(
                        host = owner.host,
                        snapshot = generalSnapshot,
                        splitProjects = false,
                        selected = projectId,
                        onSelectProject = {},
                        online = true,
                        scope = owner.host.scope,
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
    }

    @Test
    fun fastModePickerFollowsModelServiceTiersAgainstLiveServer() {
        val model = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "model-a",
            label = "Model A",
            serviceTiers = listOf(
                ModelServiceTier(id = "fast", label = "Fast", description = "2배 속도 · 사용량 증가"),
            ),
        )
        var picked: ChatModelOption? = null
        compose.setContent {
            AgentFlowTheme {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    val snackbar = remember { SnackbarHostState() }
                    ChatModelPickerContent(
                        result = Result.success(listOf(model)),
                        selected = model,
                        currentModel = null,
                        permission = null,
                        refresh = null,
                        retryEnabled = true,
                        snackbar = snackbar,
                        onRetry = {},
                        onSelectModel = { picked = it },
                        onSelectEffort = { picked = it },
                        onBack = {},
                    )
                }
            }
        }
        compose.onNodeWithTag("model-picker-speed").assertIsDisplayed().performClick()
        compose.onNodeWithText("빠름").assertIsDisplayed()
        compose.onNodeWithTag("model-picker-speed-option-fast").performClick()
        assertEquals("fast", picked?.serviceTier)
    }
}
