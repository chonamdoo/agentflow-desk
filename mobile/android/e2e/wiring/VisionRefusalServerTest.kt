package com.agentflow.mobile.e2e

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalCursorBlinkEnabled
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.AnnotatedString
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.EmptyProjectOutcome
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.AfParityRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.ProjectEditor
import com.agentflow.mobile.ui.screens.ProjectForm
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class VisionRefusalServerTest : WiringServerCase() {
    override fun startServer() {
        startDesk { deskRoot ->
            val af = File(deskRoot, "bin/af").apply {
                writeText(
                    listOf(
                        "#!/bin/sh",
                        "if [ \"\$1\" = \"project\" ] && [ \"\$2\" = \"add\" ]; then",
                        "  p=\"\$3\"",
                        "  name=\$(basename \"\$p\")",
                        "  mkdir -p \"\$p/.git/agent-flow\"",
                        "  printf '{\"project\":{\"id\":\"proj-%s\",\"path\":\"%s\",\"name\":\"%s\"},\"added\":true}\\n' \"\$name\" \"\$p\" \"\$name\"",
                        "  exit 0",
                        "fi",
                        "exit 0",
                    ).joinToString("\n", postfix = "\n"),
                )
                setExecutable(true)
            }
            mapOf("AF_BIN" to af.absolutePath)
        }
    }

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
        await { compose.onAllNodesWithText("보안을 위해 심볼릭 링크 경로는 허용되지 않습니다.").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun emptyProjectRefusalAndExistsAppearAgainstRealServer() {
        File(root, "home/AgentFlow/dup").mkdirs()

        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val readonly = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
        val readonlyRegistry = ActiveHostRegistry().apply {
            update(readonly.host.baseUrl, readonlyToken, readonly.host.id, readonly.host.pairedAtEpochMs)
        }
        val readonlyHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(readonlyRegistry))
        val readonlyRepo = AfParityRepositoryImpl(
            InMemoryHostRepository(listOf(readonly.host), readonlyToken),
            readonlyRegistry,
            NetworkModule.provideBotParityApi(NetworkModule.provideRetrofit(readonlyHttp, json)),
            SessionExpiry(),
            json,
        )
        val readonlyErr = runBlocking { readonlyRepo.createEmptyProject(readonly.host, "note") }
            .exceptionOrNull() as ParityFailureException
        assertEquals("readonly_forbidden", readonlyErr.code)

        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val owner = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val registry = ActiveHostRegistry().apply {
            update(owner.host.baseUrl, token, owner.host.id, owner.host.pairedAtEpochMs)
        }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val afRepo = AfParityRepositoryImpl(
            InMemoryHostRepository(listOf(owner.host), token),
            registry,
            NetworkModule.provideBotParityApi(NetworkModule.provideRetrofit(http, json)),
            SessionExpiry(),
            json,
        )
        var busy by mutableStateOf(false)
        var error by mutableStateOf<String?>(null)
        var conflict by mutableStateOf<EmptyProjectOutcome.AlreadyExists?>(null)
        var created by mutableStateOf<EmptyProjectOutcome.Created?>(null)
        compose.setContent {
            val scope = rememberCoroutineScope()
            CompositionLocalProvider(LocalCursorBlinkEnabled provides false) {
                AgentFlowTheme {
                    ProjectEditor(
                        form = ProjectForm.ADD,
                        project = null,
                        session = null,
                        writable = true,
                        busy = busy,
                        error = error,
                        onModels = { Result.success(emptyList()) },
                        loadVision = { Result.success("") },
                        onClose = {},
                        submit = {},
                        onCreateEmptyProject = { name ->
                            busy = true
                            error = null
                            conflict = null
                            created = null
                            scope.launch {
                                try {
                                    afRepo.createEmptyProject(owner.host, name).onSuccess { outcome ->
                                        when (outcome) {
                                            is EmptyProjectOutcome.AlreadyExists -> conflict = outcome
                                            is EmptyProjectOutcome.Created -> created = outcome
                                        }
                                    }.onFailure { error = it.message }
                                } finally {
                                    busy = false
                                }
                            }
                        },
                        emptyProjectConflict = conflict,
                        onEmptyNameChange = {
                            conflict = null
                            error = null
                        },
                        busyEmptyProject = busy,
                    )
                }
            }
        }
        compose.onNodeWithTag("empty-project-name-input").performScrollTo()
            .performSemanticsAction(SemanticsActions.SetText) { it(AnnotatedString("..bad")) }
        compose.onNodeWithTag("empty-project-submit")
            .performSemanticsAction(SemanticsActions.OnClick)
        await { !busy && error != null }
        assertTrue(error.orEmpty().contains("프로젝트 이름을 다시 정해 주세요"))
        assertTrue(compose.onAllNodesWithText("프로젝트 이름을 다시 정해 주세요", substring = true).fetchSemanticsNodes().isNotEmpty())
        compose.onNodeWithTag("empty-project-name-input").assertTextContains("..bad")

        compose.onNodeWithTag("empty-project-name-input").performScrollTo()
            .performSemanticsAction(SemanticsActions.SetText) { it(AnnotatedString("dup")) }
        compose.onNodeWithTag("empty-project-submit")
            .performSemanticsAction(SemanticsActions.OnClick)
        await { !busy && conflict != null }
        assertTrue(conflict?.snapshotChecked == true)
        assertTrue(conflict?.message.orEmpty().contains("같은 이름의 폴더가 이미 있어요"))
        assertTrue(compose.onAllNodesWithText("같은 이름의 폴더가 이미 있어요", substring = true).fetchSemanticsNodes().isNotEmpty())
        compose.onNodeWithTag("empty-project-name-input").assertTextContains("dup")

        compose.onNodeWithTag("empty-project-name-input").performScrollTo()
            .performSemanticsAction(SemanticsActions.SetText) { it(AnnotatedString("fresh-2882")) }
        compose.waitForIdle()
        assertTrue(compose.onAllNodesWithText("같은 이름의 폴더가 이미 있어요", substring = true).fetchSemanticsNodes().isEmpty())
        assertTrue(compose.onAllNodesWithText("프로젝트를 추가하지 못했어요", substring = true).fetchSemanticsNodes().isEmpty())

        compose.onNodeWithTag("empty-project-submit")
            .performSemanticsAction(SemanticsActions.OnClick)
        await { !busy && (created != null || error != null || conflict != null) }
        assertTrue("Expected created, got error=$error conflict=$conflict", created != null)
        val receipt = checkNotNull(created?.receipt)
        assertTrue(receipt.verifiedInSnapshot)
        assertTrue(File(receipt.projectPath).isDirectory)
        assertTrue(File(receipt.projectPath, ".git").isDirectory)
        val snapshotProjects = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }.projects
        assertTrue(snapshotProjects.any { it.projectId == receipt.projectId && it.path == receipt.projectPath })

        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${receipt.projectPath}","projectId":"${receipt.projectId}","title":"첫 대화"}""",
        ).text("sessionId")
        val sendResult = runBlocking { owner.sessions.sendMessage(sessionId, "첫 메시지", null) }
        assertTrue(sendResult.isSuccess)
    }
}
