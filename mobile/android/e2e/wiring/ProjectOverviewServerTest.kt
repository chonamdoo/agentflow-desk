package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.api.ProjectOverviewNetworkModule
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.ProjectOverviewRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.ProjectOverviewViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import retrofit2.Retrofit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ProjectOverviewServerTest : WiringServerCase() {
    private class Wire(val registry: ActiveHostRegistry, val retrofit: Retrofit, val hosts: InMemoryHostRepository)

    private fun wireFor(device: Device, token: String): Wire {
        val registry = ActiveHostRegistry().apply { update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs) }
        val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        return Wire(registry, retrofit, InMemoryHostRepository(listOf(device.host), token))
    }

    private fun workspaceFor(device: Device, token: String): WorkspaceRepository {
        val wire = wireFor(device, token)
        return WorkspaceRepository(wire.hosts, wire.registry, NetworkModule.provideWorkspaceApi(wire.retrofit), SessionExpiry(), { error("unused") })
    }

    private fun overviewFor(device: Device, token: String): ProjectOverviewRepositoryImpl {
        val wire = wireFor(device, token)
        return ProjectOverviewRepositoryImpl(
            wire.hosts,
            wire.registry,
            ProjectOverviewNetworkModule.provideProjectOverviewApi(wire.retrofit),
            SessionExpiry(),
            json,
        )
    }

    private fun restartWithFakeGithub() {
        val bin = File(requireNotNull(System.getenv("AF_DESK_SERVER_BIN")) { "Missing required env var: AF_DESK_SERVER_BIN" })
        stopServer()
        desks.clear()
        val folder = Files.createTempDirectory("af-2875-android-server-").toFile()
        listOf("lock", "data", "state", "home", "bin", "work").forEach { File(folder, it).mkdirs() }
        val migrations = generateSequence(File(System.getProperty("user.dir") ?: ".").canonicalFile) { it.parentFile }
            .map { File(it, "server-rs/crates/af-desk-db/migrations") }
            .first { it.isDirectory }
        val process = ProcessBuilder(
            bin.absolutePath,
            "--host", "127.0.0.1",
            "--port", "0",
            "--attach-port", "0",
            "--lock-home", File(folder, "lock").absolutePath,
            "--data-dir", File(folder, "data").absolutePath,
            "--migrations-dir", migrations.absolutePath,
        ).apply {
            redirectError(File(folder, "server.stderr.log"))
            environment().keys.removeAll(setOf("AF_BIN", "AGY_HOME", "CLAUDE_CONFIG_DIR", "AFDESK_TEST_PROVIDER_BIN"))
            environment() += mapOf(
                "AFDESK_TOKEN" to "af2559_android_live_token_0123456789abcdef0123456789",
                "AFDESK_HOME" to folder.absolutePath,
                "AFDESK_LOCK_HOME" to File(folder, "lock").absolutePath,
                "AGENT_FLOW_STATE_ROOT" to File(folder, "state").absolutePath,
                "HOME" to File(folder, "home").absolutePath,
                "AFDESK_TEST" to "1",
                "AFDESK_ISOLATED_BIN_DIR" to File(folder, "bin").absolutePath,
                "AFDESK_TEST_GH_BIN" to File(folder, "bin/gh").absolutePath,
            )
        }.start()
        val ready = process.inputStream.bufferedReader().readLine()
            ?: error("af-desk-server exited early: ${File(folder, "server.stderr.log").readText()}")
        desks += LiveDesk(folder, process, json.parseToJsonElement(ready).jsonObject.text("url"))
        writeFakeGithub()
    }

    private fun git(folder: File, vararg args: String) {
        val process = ProcessBuilder(listOf("git", "-C", folder.absolutePath) + args).redirectErrorStream(true).start()
        val output = process.inputStream.bufferedReader().readText()
        check(process.waitFor() == 0) { output }
    }

    private fun writeFakeGithub() {
        fun row(number: Int, kind: String, state: String, draft: Boolean = false) =
            """{"number":$number,"title":"항목 $number","state":"$state","isDraft":$draft,"url":"https://github.com/acme/widget/$kind/$number","updatedAt":"2026-12-23T00:00:00Z"}"""
        val issues = listOf(row(1, "issues", "OPEN"), row(2, "issues", "OPEN"), row(3, "issues", "CLOSED"))
        val pulls = listOf(row(4, "pull", "OPEN"), row(5, "pull", "OPEN", draft = true), row(6, "pull", "MERGED"))
        File(root, "bin/gh").apply {
            writeText(
                listOf(
                    "#!/bin/sh",
                    "case \"\$1 \$2\" in",
                    "  'api user') printf '%s\\n' '{\"login\":\"wiring\"}' ;;",
                    "  'issue list') printf '%s\\n' '${issues.joinToString(",", "[", "]")}' ;;",
                    "  'pr list') printf '%s\\n' '${pulls.joinToString(",", "[", "]")}' ;;",
                    "  *) exit 1 ;;",
                    "esac",
                ).joinToString("\n", postfix = "\n"),
            )
            setExecutable(true)
        }
    }

    @Test
    fun theProjectOverviewShowsWhatTheRealServerStored() {
        restartWithFakeGithub()
        val folder = File(root, "work/widget").apply { mkdirs() }
        git(folder, "init", "-q")
        git(folder, "remote", "add", "origin", "https://github.com/acme/widget.git")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"위젯","source":{"type":"local","path":"${folder.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        call(
            "POST",
            "/api/bots",
            """{"botId":"bot-a","slug":"bot-a","displayName":"점검 봇","role":"reviewer","agentHarness":"claude","model":"claude-test-model"}""",
        )
        call("PATCH", "/api/bots/bot-a", """{"projectId":"$projectId"}""")
        val phoneToken = pairedToken(MobileScope.MOBILE_READONLY)
        val staleToken = pairedToken(MobileScope.MOBILE_READONLY)
        val phone = Device(phoneToken, MobileScope.MOBILE_READONLY.wire)
        val staleReadonly = Device(staleToken, MobileScope.MOBILE_STANDARD.wire)
        val staleWorkspace = workspaceFor(staleReadonly, staleToken)
        val snapshot = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }
        assertTrue(snapshot.projects.single { it.projectId == projectId }.githubConnected)
        val workspace = WorkspaceViewModel(workspaceFor(phone, phoneToken), DevicePrefs(RuntimeEnvironment.getApplication()))
        val overview = ProjectOverviewViewModel(overviewFor(phone, phoneToken))
        compose.setContent {
            AgentFlowTheme {
                WorkspaceScreen(
                    host = phone.host, snapshot = snapshot, splitProjects = false,
                    selected = projectId, onSelectProject = {},
                    online = true, scope = phone.host.scope, workspace = workspace,
                    onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> }, onEvidence = {},
                    onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                    overview = overview,
                )
            }
        }
        fun card(tag: String, text: String) = hasText(text) and hasAnyAncestor(hasTestTag(tag))
        fun shows(tag: String, text: String) =
            compose.onAllNodes(card(tag, text), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()

        await { shows("overview-issues", "가져온 적 없음") && shows("overview-pulls", "가져온 적 없음") }

        call("POST", "/api/projects/$projectId/github/sync", "{}")
        compose.onNodeWithTag("overview-reload").performScrollTo().performClick()
        await { shows("overview-issues", "2개") && shows("overview-pulls", "2개") }

        compose.onNodeWithText("담당 봇").performClick()
        await { compose.onAllNodesWithText("점검 봇").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("담당 봇 1개").assertIsDisplayed()

        val refused = runBlocking {
            staleWorkspace.edit(staleReadonly.host, WorkspaceEdit.Name(projectId, "바꾼 이름"))
        }
        assertEquals("이 기기에는 권한이 없습니다.", refused.exceptionOrNull()?.message)
        assertEquals("위젯", runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }.projects.single { it.projectId == projectId }.name)
    }
}
