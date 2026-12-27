package com.agentflow.mobile.e2e

import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SessionPromoteRequest
import com.agentflow.mobile.core.model.SessionPromoteTarget
import com.agentflow.mobile.core.model.SessionRestoreRequest
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "ko-w360dp-h1200dp-xhdpi")
class Issue2878ServerTest : WiringServerCase() {
    private inner class Client(scope: MobileScope) {
        val token = pairedToken(scope)
        val device = Device(token, scope.wire)
        val host = device.host
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val registry = ActiveHostRegistry().apply {
            update(host.baseUrl, token, host.id, host.pairedAtEpochMs)
        }
        private val retrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)),
            json,
        )
        val workspace = WorkspaceRepository(
            hosts,
            registry,
            NetworkModule.provideWorkspaceApi(retrofit),
            SessionExpiry(),
        ) { error("notes are not used directly in this test") }
    }

    private fun git(dir: File, vararg args: String): String {
        val process = ProcessBuilder(
            listOf("git", "-c", "user.name=e2e", "-c", "user.email=e2e@localhost") + args,
        ).directory(dir).redirectErrorStream(true).start()
        val output = process.inputStream.bufferedReader().readText()
        check(process.waitFor() == 0) { output }
        return output.trim()
    }

    private fun httpStatus(method: String, path: String, token: String, body: String): Int {
        val request = Request.Builder()
            .url(desks.first().baseUrl.trimEnd('/') + path)
            .header("Authorization", "Bearer $token")
            .method(method, body.toRequestBody("application/json".toMediaType()))
            .build()
        return OkHttpClient().newCall(request).execute().use { it.code }
    }

    @Test
    fun checkpointsRestoreAndPromoteWorkEndToEndAgainstRealServer() = runBlocking {
        val repo = File(root, "repo-2878").apply { mkdirs() }
        git(repo, "init", "-q", "-b", "main")
        val target = File(repo, "file.txt").apply { writeText("initial-content\n") }
        git(repo, "add", "file.txt")
        git(repo, "commit", "-q", "-m", "initial")
        val initialSha = git(repo, "rev-parse", "HEAD")

        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"proj-2878","source":{"type":"local","path":"${repo.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")

        val codingSid = call(
            "POST",
            "/api/sessions",
            """{"projectId":"$projectId","role":"agent","autonomy":"supervised","cwd":"${repo.absolutePath}","title":"coding-2878"}""",
        ).text("sessionId")

        val readOnlySid = call(
            "POST",
            "/api/sessions",
            """{"projectId":"$projectId","role":"agent","autonomy":"read_only","cwd":"${repo.absolutePath}","title":"readonly-2878"}""",
        ).text("sessionId")

        val archivedSid = call(
            "POST",
            "/api/sessions",
            """{"projectId":"$projectId","role":"agent","autonomy":"supervised","cwd":"${repo.absolutePath}","title":"archived-2878"}""",
        ).text("sessionId")
        call("POST", "/api/sessions/$archivedSid/archive", "{}")

        val everydaySid = call(
            "POST",
            "/api/sessions",
            """{"role":"agent","sessionMode":"ideation","title":"think-2878"}""",
        ).text("sessionId")

        val cpRef = "refs/codeden/checkpoints/$codingSid/0"
        git(repo, "update-ref", cpRef, initialSha)
        sqlite(
            "INSERT INTO checkpoints (session_id, idx, ref, commit_sha, turn_id, created_at) " +
                "VALUES ('$codingSid', 0, '$cpRef', '$initialSha', NULL, '2026-12-28T00:00:00Z');",
        )
        target.writeText("modified-content\n")

        val owner = Client(MobileScope.MOBILE_STANDARD)
        val viewer = Client(MobileScope.MOBILE_READONLY)

        val ctx = owner.workspace.sessionDerivedContext(owner.host).getOrThrow()
        assertTrue(ctx.capabilities.supportsCheckpoints)
        assertTrue(ctx.capabilities.supportsPromote)
        assertTrue(ctx.everydaySessions.any { it.sessionId == everydaySid })
        assertFalse(ctx.everydaySessions.any { it.sessionId == codingSid })

        val checkpoints = owner.workspace.sessionCheckpoints(owner.host, codingSid).getOrThrow()
        assertEquals(1, checkpoints.size)
        assertEquals(codingSid, checkpoints.single().sessionId)
        assertEquals(0, checkpoints.single().index)
        assertEquals(initialSha, checkpoints.single().commit)

        val restoreOutcome = owner.workspace.restoreSessionFiles(
            owner.host,
            codingSid,
            SessionRestoreRequest.forIndex(0),
        ).getOrThrow()
        assertEquals(0, restoreOutcome.index)
        assertEquals("initial-content\n", target.readText())
        assertTrue(restoreOutcome.restored.contains("file.txt"))

        val missing = owner.workspace.restoreSessionFiles(owner.host, codingSid, SessionRestoreRequest.forIndex(99))
        assertTrue(missing.isFailure)
        assertEquals("선택한 체크포인트를 찾지 못했어요.", missing.exceptionOrNull()?.message)

        val roSessionErr = owner.workspace.restoreSessionFiles(owner.host, readOnlySid, SessionRestoreRequest.forIndex(0))
        assertTrue(roSessionErr.isFailure)
        assertEquals("읽기 전용 대화에서는 파일을 되돌릴 수 없어요.", roSessionErr.exceptionOrNull()?.message)

        val archivedErr = owner.workspace.restoreSessionFiles(owner.host, archivedSid, SessionRestoreRequest.forIndex(0))
        assertTrue(archivedErr.isFailure)
        assertEquals("보관된 대화에서는 파일을 되돌릴 수 없어요.", archivedErr.exceptionOrNull()?.message)

        val everydayErr = owner.workspace.restoreSessionFiles(owner.host, everydaySid, SessionRestoreRequest.forIndex(0))
        assertTrue(everydayErr.isFailure)
        assertEquals("Git 저장소가 없는 대화라 파일을 되돌릴 수 없어요.", everydayErr.exceptionOrNull()?.message)

        assertEquals(403, httpStatus("POST", "/api/sessions/$codingSid/restore", viewer.token, """{"index":0}"""))
        assertTrue(viewer.workspace.restoreSessionFiles(viewer.host, codingSid, SessionRestoreRequest.forIndex(0)).isFailure)

        val noteOutcome = owner.workspace.promoteSession(
            owner.host,
            everydaySid,
            SessionPromoteRequest(SessionPromoteTarget.NOTE, title = "Android 2878 Note"),
        ).getOrThrow()
        assertEquals(SessionPromoteTarget.NOTE, noteOutcome.target)
        assertTrue(File(requireNotNull(noteOutcome.path)).isFile)

        val prdOutcome = owner.workspace.promoteSession(
            owner.host,
            everydaySid,
            SessionPromoteRequest(SessionPromoteTarget.PRD, title = "Android 2878 PRD"),
        ).getOrThrow()
        assertEquals(SessionPromoteTarget.PRD, prdOutcome.target)
        assertTrue(File(requireNotNull(prdOutcome.path)).isFile)

        val badPromote = owner.workspace.promoteSession(
            owner.host,
            codingSid,
            SessionPromoteRequest(SessionPromoteTarget.NOTE),
        )
        assertTrue(badPromote.isFailure)
        assertEquals("일반·아이디어·문서 대화만 서버 노트나 PRD로 저장할 수 있어요.", badPromote.exceptionOrNull()?.message)

        assertEquals(403, httpStatus("POST", "/api/sessions/$everydaySid/promote", viewer.token, """{"target":"note"}"""))
        assertTrue(viewer.workspace.promoteSession(viewer.host, everydaySid, SessionPromoteRequest(SessionPromoteTarget.NOTE)).isFailure)
    }
}
