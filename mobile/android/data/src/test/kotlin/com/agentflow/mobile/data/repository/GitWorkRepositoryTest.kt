package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.GitPushed
import com.agentflow.mobile.domain.repository.PullChecks
import com.agentflow.mobile.domain.repository.PullFile
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SessionPull
import com.agentflow.mobile.domain.repository.SubfolderCommitException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class GitWorkRepositoryTest {
    private val server = MockWebServer()
    private val hosts = FakeHostRepository()
    private val expiry = SessionExpiry()
    private val registry = ActiveHostRegistry()
    private lateinit var host: HostProfile
    private lateinit var git: GitWorkRepository

    @Before
    fun connect() {
        server.start()
        host = requireNotNull(hosts.activeProfile.value)
            .copy(baseUrl = server.url("/").toString().trimEnd('/'), pairedAtEpochMs = 10L)
        hosts.activeProfile.value = host
        registry.update(host.baseUrl, "phone-token", host.id, host.pairedAtEpochMs)
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideGitWorkApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
        git = GitWorkRepository(hosts, registry, api, expiry)
    }

    @After
    fun disconnect() = server.shutdown()

    private fun answer(body: String, status: Int = 200) = server.enqueue(MockResponse().setResponseCode(status).setBody(body))

    private fun refuse(status: Int, code: String, message: String) =
        answer("""{"error":{"code":"$code","message":"$message"}}""", status)

    private fun assertSent(path: String, body: String) {
        val request = server.takeRequest()
        assertEquals("POST $path", "${request.method} ${request.path}")
        assertEquals(body, request.body.readUtf8())
    }

    private suspend fun openPull() = run {
        answer("""{"connection":{"connected":true},"pr":{"id":"p:42","number":42}}""")
        answer(
            """{"id":"p:42","number":42,"title":"마감일 표시","state":"open","headBranch":"feat/apply","baseBranch":"main",
            "headSha":"abc123","checks":{"state":"success","total":4,"passed":4,"failed":0,"pending":0},"reviewDecision":"approved",
            "reviews":[{"author":"a","state":"changes_requested"},{"author":"a","state":"approved"},{"author":"b","state":"commented"}],
            "mergeable":"mergeable","linkedIssues":[38],"additions":5,"deletions":2,"changedFiles":1,
            "files":[{"path":"a.kt","status":"modified","additions":5,"deletions":2}]}""",
        )
        val linked = git.pull(host, "s").getOrThrow()
        assertEquals("/api/sessions/s/github", server.takeRequest().path)
        assertEquals("/api/prs/p:42", server.takeRequest().path)
        requireNotNull(linked.pull)
    }

    @Test
    fun writesCarryExactlyWhatTheScreenChose() = runBlocking {
        answer("""{"ok":true,"sha":"3f2a91c00","commitSha":"3f2a91c00","message":"m"}""")
        assertEquals("3f2a91c00", git.commit(host, "s", "m", listOf("한글 이름.txt")).getOrThrow())
        assertSent("/api/sessions/s/git/commit", """{"message":"m","paths":[".git","한글 이름.txt"],"stageAll":false}""")

        answer("""{"ok":true,"sha":"b"}""")
        git.commit(host, "s", "m", emptyList()).getOrThrow()
        assertSent("/api/sessions/s/git/commit", """{"message":"m","stageAll":false}""")

        answer("""{"ok":true,"projectId":"p","syncedPrs":1,"prs":[],"issues":[]}""")
        git.sync(host, "p").getOrThrow()
        assertSent("/api/projects/p/github/sync", "{}")

        answer("""{"ok":true,"remote":"origin","branch":"feat/apply"}""")
        assertEquals(GitPushed("origin", "feat/apply"), git.push(host, "s", "feat/apply", "feat/apply").getOrThrow())
        assertSent("/api/sessions/s/git/push", """{"branch":"feat/apply"}""")

        answer("""{"ok":true,"remote":"origin","branch":"feat/apply:refs/heads/main"}""")
        assertEquals(GitPushed("origin", "main"), git.push(host, "s", "feat/apply", "main").getOrThrow())
        assertSent("/api/sessions/s/git/push", """{"branch":"feat/apply:refs/heads/main"}""")

        val pull = openPull()
        answer("""{"ok":true,"merged":true,"sha":"d"}""")
        assertTrue(git.merge(host, pull).getOrThrow())
        assertSent("/api/prs/p:42/merge", """{"method":"squash","sha":"abc123"}""")
    }

    @Test
    fun thePullKeepsTheValuesTheServerGave() = runBlocking {
        val pull = openPull()
        assertEquals(PullChecks("success", 4, 4, 0, 0), pull.checks)
        assertEquals(1, pull.approvals)
        assertEquals(listOf(38), pull.linkedIssues)
        assertEquals(listOf(PullFile("a.kt", 5, 2)), pull.files)
        assertNull(pull.mergeBlock())
    }

    @Test
    fun missingPullAndUnknownValuesDoNotBreakReading() = runBlocking {
        answer("""{"connection":{"connected":false,"message":"gh를 찾을 수 없습니다"},"issue":null,"pr":null}""")
        assertEquals(SessionPull(null, "gh를 찾을 수 없습니다"), git.pull(host, "s").getOrThrow())
        answer("""{"connection":{"connected":true,"message":"ok"},"pr":null}""")
        assertEquals(SessionPull(null, null), git.pull(host, "s").getOrThrow())
        answer("""{"connection":{"connected":false,"message":"gh 로그인이 필요해요"},"pr":{"id":"p:1","number":1}}""")
        answer("""{"id":"p:1","number":1,"state":"open","headSha":"abc123","mergeable":"mergeable"}""")
        assertEquals("gh 로그인이 필요해요", git.pull(host, "s").getOrThrow().mergeBlock())
        answer("""{"connection":{"connected":true},"pr":{"id":"p:1","number":1}}""")
        answer("""{"id":"p:1","number":1,"state":"open","headSha":null}""")
        assertEquals("PR의 마지막 커밋을 확인하지 못해 병합할 수 없어요.", git.pull(host, "s").getOrThrow().mergeBlock())
        answer("""{"connection":{"connected":true},"pr":{"id":"p:1","number":1}}""")
        answer("""{"id":"p:1","number":1,"state":"someday","mergeable":"later","headSha":null}""")
        val pull = requireNotNull(git.pull(host, "s").getOrThrow().pull)
        assertNull(pull.headSha)
        assertTrue(requireNotNull(pull.mergeBlock()).contains("someday"))
    }

    @Test
    fun refusalsKeepTheServerReason() = runBlocking {
        refuse(502, "git_push_failed", "! [rejected] feat -> feat (fetch first)")
        assertEquals(
            "Git이 푸시를 거절했어요.\n! [rejected] feat -> feat (fetch first)",
            git.push(host, "s", "feat", "feat").exceptionOrNull()?.message,
        )
        refuse(409, "a_new_refusal", "brand new reason")
        assertTrue(git.commit(host, "s", "m", emptyList()).exceptionOrNull()?.message.orEmpty().endsWith("\nbrand new reason"))
        answer("<html>bad gateway</html>", 502)
        assertEquals("요청을 처리하지 못했어요 (HTTP 502).", git.commit(host, "s", "m", emptyList()).exceptionOrNull()?.message)
    }

    @Test
    fun aSignedOutGithubDoesNotUnpairThePhoneButARevokedPhoneExpires() = runBlocking {
        val pull = openPull()
        refuse(401, "gh_unauthenticated", "gh auth login required")
        val failure = git.merge(host, pull).exceptionOrNull()
        assertEquals("컴퓨터의 GitHub 로그인이 풀렸어요. 컴퓨터에서 다시 로그인해 주세요.\ngh auth login required", failure?.message)
        assertFalse(expiry.isExpired(host))
        refuse(401, "gh_unauthenticated", "gh auth login required")
        assertEquals(failure?.message, git.sync(host, "p").exceptionOrNull()?.message)
        assertFalse(expiry.isExpired(host))
        assertFalse(requireNotNull(registry.snapshot()).isRevoked)

        refuse(401, "unauthorized", "revoked")
        assertTrue(git.merge(host, pull).exceptionOrNull() is UnauthorizedSessionException)
        assertTrue(expiry.isExpired(host))
    }

    @Test
    fun readOnlyPhonesReadThePullButNeverSendAWrite() = runBlocking {
        val pull = openPull()
        host = host.copy(scope = "mobile:readonly")
        hosts.activeProfile.value = host
        openPull()
        val sent = server.requestCount
        assertNotNull(git.commit(host, "s", "m", emptyList()).exceptionOrNull())
        assertNotNull(git.sync(host, "p").exceptionOrNull())
        assertNotNull(git.push(host, "s", "feat", "feat").exceptionOrNull())
        assertNotNull(git.merge(host, pull).exceptionOrNull())
        assertEquals(sent, server.requestCount)
    }

    @Test
    fun aPhonePairedAgainNeverUsesTheOldConnection() = runBlocking {
        hosts.activeProfile.value = host.copy(pairedAtEpochMs = 20L)
        assertNotNull(git.commit(requireNotNull(hosts.activeProfile.value), "s", "m", emptyList()).exceptionOrNull())
        assertNotNull(git.pull(requireNotNull(hosts.activeProfile.value), "s").exceptionOrNull())
        assertEquals(0, server.requestCount)
    }

    @Test
    fun aSubfolderIsToldApartFromAFileThatVanished() = runBlocking {
        refuse(409, "git_commit_failed", "fatal: pathspec '.git' did not match any files")
        assertTrue(git.commit(host, "s", "m", listOf("a.kt")).exceptionOrNull() is SubfolderCommitException)
        refuse(409, "git_commit_failed", "fatal: pathspec 'a.kt' did not match any files")
        val vanished = git.commit(host, "s", "m", listOf("a.kt")).exceptionOrNull()
        assertFalse(vanished is SubfolderCommitException)
        assertEquals(
            "고른 파일을 찾지 못했어요. 새로 고친 목록을 보고 다시 골라 주세요.\nfatal: pathspec 'a.kt' did not match any files",
            vanished?.message,
        )
    }

    @Test
    fun aLostAnswerIsNotSentAgain() = runBlocking {
        val pull = openPull()
        server.enqueue(MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST))
        answer("""{"ok":true,"merged":true}""")
        val sent = server.requestCount
        assertTrue(git.merge(host, pull).exceptionOrNull()?.message.orEmpty().contains("이미 처리됐을 수 있으니"))
        assertEquals(sent + 1, server.requestCount)
    }
}
