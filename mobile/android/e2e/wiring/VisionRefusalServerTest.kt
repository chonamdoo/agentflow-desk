package com.agentflow.mobile.e2e

import androidx.compose.ui.test.onAllNodesWithText
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.ProjectEditor
import com.agentflow.mobile.ui.screens.ProjectForm
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class VisionRefusalServerTest : WiringServerCase() {
    @Test
    fun aRealRefusalIsShownOnTheVisionScreen() {
        val folder = File(root, "shop").apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"책방","source":{"type":"local","path":"${folder.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val vision = File(folder, ".agent-flow/VISION.md")
        requireNotNull(vision.parentFile).mkdirs()
        vision.delete()
        val target = File(folder, "plan.md").apply { writeText("# 비전\n") }
        Files.createSymbolicLink(vision.toPath(), target.toPath())

        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val owner = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val project = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }.projects.single { it.projectId == projectId }
        val registry = ActiveHostRegistry().apply { update(owner.host.baseUrl, token, owner.host.id, owner.host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val workspace = WorkspaceRepository(
            InMemoryHostRepository(listOf(owner.host), token),
            registry,
            NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(http, json)),
            SessionExpiry(),
        ) { error("Unexpected notes") }
        compose.setContent {
            AgentFlowTheme {
                ProjectEditor(
                    form = ProjectForm.VISION,
                    project = project,
                    session = null,
                    writable = true,
                    busy = false,
                    error = null,
                    onModels = { Result.success(emptyList()) },
                    loadVision = { workspace.vision(owner.host, it) },
                    onClose = {},
                    submit = {},
                )
            }
        }
        await { compose.onAllNodesWithText("처리하지 못했습니다 (symlink_rejected)").fetchSemanticsNodes().isNotEmpty() }
    }
}
