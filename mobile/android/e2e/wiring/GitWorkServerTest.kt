package com.agentflow.mobile.e2e

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.GitWorkRepository
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.GitWork
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.SessionRecords
import com.agentflow.mobile.viewmodel.GitWorkViewModel
import com.agentflow.mobile.viewmodel.SessionGitWork
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.nio.file.Files
import java.util.concurrent.TimeUnit
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

private const val HEAD_SHA = "deadbeef11112222333344445555666677778888"
private const val BRANCH = "feat/phone"

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class GitWorkServerTest {
    @get:Rule
    val compose = createComposeRule()

    private val json = NetworkModule.provideJson()
    private val admin = OkHttpClient()
    private val installToken = "af2875_android_live_token_0123456789abcdef0123456789"
    private val root: File = Files.createTempDirectory("af-2875-android-git-").toFile()
    private val work = File(root, "work")
    private val remote = File(root, "remote.git")
    private var server: Process? = null
    private lateinit var baseUrl: String
    private lateinit var projectId: String
    private lateinit var sessionId: String

    private inner class Phone(paired: MobileScope, shown: MobileScope = paired) {
        private val token = pairedToken(paired)
        val host = HostProfile(
            id = "live-2875",
            displayName = "Live Desk",
            baseUrl = baseUrl,
            scope = shown.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val expiry = SessionExpiry()
        private val registry = ActiveHostRegistry().apply { update(baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val retrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)),
            json,
        )
        val workspace = WorkspaceRepository(hosts, registry, NetworkModule.provideWorkspaceApi(retrofit), expiry) {
            error("Notes are not part of this test")
        }
        val git = GitWorkRepository(hosts, registry, NetworkModule.provideGitWorkApi(retrofit), expiry)
    }

    private fun run(vararg command: String, input: String = ""): String {
        val process = ProcessBuilder(*command).directory(root).redirectErrorStream(true).apply {
            environment().keys.removeAll { it.startsWith("GIT_") }
        }.start()
        process.outputStream.bufferedWriter().use { it.write(input) }
        val output = process.inputStream.bufferedReader().readText().trim()
        check(process.waitFor() == 0) { "${command.joinToString(" ")}: $output" }
        return output
    }

    private fun git(vararg arguments: String) = run("git", "-C", work.absolutePath, *arguments)

    private fun remoteHead(branch: String) = run("git", "-C", remote.absolutePath, "rev-parse", "refs/heads/$branch")

    private fun call(method: String, path: String, body: String? = null, token: String? = installToken): JsonObject {
        val request = Request.Builder().url(baseUrl.trimEnd('/') + path)
            .method(method, body?.toRequestBody("application/json".toMediaType()))
        token?.let { request.header("Authorization", "Bearer $it") }
        admin.newCall(request.build()).execute().use { response ->
            val raw = response.body?.string().orEmpty()
            require(response.isSuccessful) { "$method $path failed (${response.code}): $raw" }
            return json.parseToJsonElement(raw).jsonObject
        }
    }

    private fun JsonObject.text(key: String) = getValue(key).jsonPrimitive.content

    private fun pairedToken(scope: MobileScope): String {
        val issued = call("POST", "/api/network/mobile-pair", """{"scope":"${scope.wire}","allowLoopback":true}""")
        return call(
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"${issued.text("code")}","deviceName":"git","platform":"android","scope":"${scope.wire}","env":"${issued.text("environmentId")}"}""",
            token = null,
        ).text("sessionToken")
    }

    private fun prepareRepositories() {
        run("git", "init", "--bare", "-b", "main", remote.absolutePath)
        run("git", "init", "-b", "main", work.absolutePath)
        git("config", "user.name", "Phone Test")
        git("config", "user.email", "phone@example.invalid")
        git("remote", "add", "origin", "https://github.com/example/desk.git")
        git("remote", "set-url", "--push", "origin", remote.absolutePath)
        File(work, "notes.txt").writeText("하나\n")
        git("add", "notes.txt")
        git("commit", "-m", "base")
        git("push", "origin", "main")
        git("checkout", "-b", BRANCH)
        File(work, "notes.txt").appendText("둘\n")
        File(work, "later.txt").writeText("나중\n")
    }

    private fun prepareGithub(): File {
        File(root, "pr.json").writeText(
            """{"number":7,"title":"메모 한 줄","state":"OPEN","isDraft":false,"url":"https://github.com/example/desk/pull/7","headRefName":"$BRANCH","baseRefName":"main","headRefOid":"$HEAD_SHA","statusCheckRollup":[],"mergeable":"MERGEABLE","additions":1,"deletions":0,"changedFiles":1,"files":[{"path":"notes.txt","additions":1,"deletions":0}],"createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-03T00:00:00Z"}""",
        )
        return File(root, "bin/gh").apply {
            writeText(
                listOf(
                    "#!/bin/sh",
                    "root=\${0%/bin/*}",
                    "echo \"\$@\" >> \"\$root/gh.log\"",
                    "case \"\$1 \$2\" in",
                    "  'api user') echo '{\"login\":\"octocat\"}' ;;",
                    "  'issue list') echo '[]' ;;",
                    "  'pr list') echo '['; /bin/cat \"\$root/pr.json\"; echo ']' ;;",
                    "  'pr view') /bin/cat \"\$root/pr.json\" ;;",
                    "  'pr merge')",
                    "    /usr/bin/sed 's/\"OPEN\"/\"MERGED\"/' \"\$root/pr.json\" > \"\$root/pr.next\"",
                    "    /bin/mv \"\$root/pr.next\" \"\$root/pr.json\"",
                    "    echo Merged ;;",
                    "  *) exit 1 ;;",
                    "esac",
                ).joinToString("\n", postfix = "\n"),
            )
            setExecutable(true)
        }
    }

    @Before
    fun startServer() {
        val bin = File(requireNotNull(System.getenv("AF_DESK_SERVER_BIN")) { "Missing required env var: AF_DESK_SERVER_BIN" })
        require(bin.canExecute()) { "Executable af-desk-server not found at $bin" }
        listOf("lock", "data", "state", "home", "bin").forEach { File(root, it).mkdirs() }
        prepareRepositories()
        val gh = prepareGithub()
        val migrations = generateSequence(File(System.getProperty("user.dir") ?: ".").canonicalFile) { it.parentFile }
            .map { File(it, "server-rs/crates/af-desk-db/migrations") }
            .first { it.isDirectory }
        val process = ProcessBuilder(
            bin.absolutePath,
            "--host", "127.0.0.1",
            "--port", "0",
            "--attach-port", "0",
            "--lock-home", File(root, "lock").absolutePath,
            "--data-dir", File(root, "data").absolutePath,
            "--migrations-dir", migrations.absolutePath,
        ).apply {
            redirectError(File(root, "server.stderr.log"))
            environment().keys.removeAll { it.startsWith("GIT_") || it.startsWith("GH_") || it.startsWith("GITHUB_") }
            environment().keys.removeAll(setOf("AF_BIN", "AGY_HOME", "CLAUDE_CONFIG_DIR", "AFDESK_TEST_PROVIDER_BIN"))
            environment() += mapOf(
                "AFDESK_TOKEN" to installToken,
                "AFDESK_HOME" to root.absolutePath,
                "AFDESK_LOCK_HOME" to File(root, "lock").absolutePath,
                "AGENT_FLOW_STATE_ROOT" to File(root, "state").absolutePath,
                "HOME" to File(root, "home").absolutePath,
                "AFDESK_TEST" to "1",
                "AFDESK_ISOLATED_BIN_DIR" to File(root, "bin").absolutePath,
                "AFDESK_TEST_GH_BIN" to gh.absolutePath,
            )
        }.start()
        server = process
        val ready = process.inputStream.bufferedReader().readLine()
            ?: error("af-desk-server exited early: ${File(root, "server.stderr.log").readText()}")
        baseUrl = json.parseToJsonElement(ready).jsonObject.text("url")

        val created = call("POST", "/api/projects", """{"name":"desk","path":"${work.absolutePath}"}""")
        projectId = (created["project"]?.jsonObject ?: created).text("id")
        sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","projectId":"$projectId","cwd":"${work.absolutePath}","title":"메모"}""",
        ).text("sessionId")
        run(
            "sqlite3", "-bail", File(root, "data/agentflow.db").absolutePath,
            input = ".timeout 10000\nUPDATE sessions SET branch = '$BRANCH', base_branch = 'main' WHERE id = '$sessionId';\n",
        )
    }

    @After
    fun stopServer() {
        server?.let { process ->
            process.destroy()
            if (!process.waitFor(10, TimeUnit.SECONDS)) process.destroyForcibly().waitFor()
        }
        root.deleteRecursively()
    }

    private fun awaitText(text: String) {
        compose.waitUntil(30_000) {
            compose.waitForIdle()
            compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText(text, substring = true).performScrollTo().assertIsDisplayed()
    }

    private fun press(tag: String) {
        compose.waitUntil(30_000) {
            compose.waitForIdle()
            compose.onAllNodes(hasTestTag(tag) and isEnabled()).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag(tag).performScrollTo().performClick()
    }

    @Test
    fun aPhoneCommitsPushesAndMergesFromTheScreen() {
        val phone = Phone(MobileScope.MOBILE_STANDARD)
        val workspace = WorkspaceViewModel(phone.workspace, DevicePrefs(RuntimeEnvironment.getApplication()))
        val gitWork = GitWorkViewModel(phone.workspace, phone.git)
        val project = RegisteredProject(
            projectId,
            "desk",
            sessions = persistentListOf(ProjectSessionSummary(sessionId, projectId, "메모", "idle", provider = "never-seen")),
            defaultBranch = "main",
        )
        compose.setContent {
            AgentFlowTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    SessionRecords(phone.host, project, workspace, gitWork, writable = true, online = true)
                }
            }
        }

        awaitText("연결된 PR이 없어요")
        compose.waitUntil(30_000) {
            compose.waitForIdle()
            compose.onAllNodes(hasText("새로 고침") and isEnabled()).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("새로 고침").performScrollTo().performClick()
        awaitText("PR #7 · $BRANCH → main")
        awaitText("커밋할 파일 2/2")
        press("git-file-later.txt")
        compose.onNodeWithTag("git-message").performScrollTo().performTextInput("메모 한 줄 추가")
        press("git-commit")
        awaitText("커밋했어요")
        assertEquals("메모 한 줄 추가", git("log", "-1", "--format=%s"))
        assertEquals("notes.txt", git("show", "--name-only", "--format=", "HEAD"))
        assertEquals("?? later.txt", git("status", "--porcelain"))
        awaitText("커밋할 파일 0/1")

        press("git-push")
        awaitText("origin/${BRANCH}에 올렸어요.")
        assertEquals(git("rev-parse", "HEAD"), remoteHead(BRANCH))
        assertTrue(remoteHead("main") != remoteHead(BRANCH))

        awaitText("PR #7 · $BRANCH → main")
        press("git-merge")
        awaitText("PR #7의 변경을 main에 병합했어요.")
        val merges = File(root, "gh.log").readLines().filter { it.startsWith("pr merge") }
        assertEquals(listOf("pr merge 7 --repo example/desk --squash --match-head-commit $HEAD_SHA"), merges)
        assertEquals("merged", call("GET", "/api/prs/$projectId:7").text("state"))
        awaitText("이미 병합된 PR이에요.")
        compose.onNodeWithTag("git-merge").assertIsNotEnabled()
    }

    private fun SessionGitWork.settled(done: () -> Boolean) = compose.waitUntil(30_000) {
        compose.waitForIdle()
        state.value.running == null && state.value.loading.isEmpty() && done()
    }

    @Test
    fun aSessionInASubfolderNeverCommitsTheFileWithTheSameName() {
        val folder = File(work, "packages/sub").apply { mkdirs() }
        File(folder, "notes.txt").writeText("하위\n")
        git("add", "packages")
        git("commit", "-m", "sub")
        File(folder, "notes.txt").appendText("다른 파일\n")
        val created = call("POST", "/api/projects", """{"name":"sub","path":"${folder.absolutePath}"}""")
        val project = (created["project"]?.jsonObject ?: created).text("id")
        val session = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","projectId":"$project","cwd":"${folder.absolutePath}","title":"하위"}""",
        ).text("sessionId")
        val phone = Phone(MobileScope.MOBILE_STANDARD)
        val opened = GitWorkViewModel(phone.workspace, phone.git).of(phone.host, project, session)
        opened.open()
        opened.settled { opened.state.value.changes.size == 3 }
        val before = git("rev-parse", "HEAD")

        opened.state.value.changes.filter { it.path != "notes.txt" }.forEach(opened::toggle)
        assertEquals(listOf("notes.txt"), opened.state.value.pathsToAdd)
        opened.write("맨 위 파일")
        opened.commit()
        opened.settled { opened.state.value.outcome?.succeeded == false }
        assertTrue(requireNotNull(opened.state.value.outcome).detail.contains("하위 폴더에서 시작한 대화"))
        assertEquals(before, git("rev-parse", "HEAD"))
        assertEquals("", git("diff", "--cached", "--name-only"))
        assertTrue(!opened.state.value.canCommit)

        git("add", "notes.txt")
        opened.refresh(syncPulls = false)
        opened.settled { opened.state.value.canCommit }
        opened.commit()
        opened.settled { opened.state.value.outcome?.succeeded == true }
        assertEquals("notes.txt", git("show", "--name-only", "--format=", "HEAD"))
        assertEquals("packages/sub/notes.txt", git("diff", "--name-only"))
    }

    @Test
    fun filesTheScreenNeverShowedStayOutOfTheCommit() {
        git("add", "notes.txt")
        File(work, "notes.txt").appendText("셋\n")
        val phone = Phone(MobileScope.MOBILE_STANDARD)
        val lateFile = object : GitWork by phone.git {
            override suspend fun commit(host: HostProfile, session: String, message: String, paths: List<String>): Result<String> {
                File(work, "surprise.txt").writeText("화면에 없던 파일\n")
                return phone.git.commit(host, session, message, paths)
            }
        }
        val opened = GitWorkViewModel(phone.workspace, lateFile).of(phone.host, projectId, sessionId)
        opened.open()
        opened.settled { opened.state.value.included.size == 2 }
        opened.write("본 파일만")
        opened.commit()
        opened.settled { opened.state.value.outcome?.succeeded == true }
        assertEquals("later.txt\nnotes.txt", git("show", "--name-only", "--format=", "HEAD"))
        assertEquals("하나\n둘", git("show", "HEAD:notes.txt"))
        assertEquals("notes.txt", git("diff", "--name-only"))
        assertEquals("surprise.txt", git("ls-files", "--others", "--exclude-standard"))
    }

    @Test
    fun theServerRefusesAReadOnlyPhoneThatStillShowsButtons() {
        val phone = Phone(MobileScope.MOBILE_READONLY, shown = MobileScope.MOBILE_STANDARD)
        val before = git("rev-parse", "HEAD")
        call("POST", "/api/projects/$projectId/github/sync", "{}")
        runBlocking {
            assertTrue(phone.git.sync(phone.host, projectId).isFailure)
            val pull = requireNotNull(phone.git.pull(phone.host, sessionId).getOrThrow().pull)
            assertTrue(phone.git.commit(phone.host, sessionId, "거절", listOf("notes.txt")).isFailure)
            assertTrue(phone.git.push(phone.host, sessionId, BRANCH, "main").isFailure)
            assertTrue(phone.git.merge(phone.host, pull).isFailure)
        }
        assertEquals(before, git("rev-parse", "HEAD"))
        assertEquals(before, remoteHead("main"))
        assertTrue(File(root, "gh.log").readLines().none { it.startsWith("pr merge") })
    }
}
