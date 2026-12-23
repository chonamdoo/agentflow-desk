package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.RestoreBlock
import com.agentflow.mobile.domain.repository.RestorePoint
import com.agentflow.mobile.domain.repository.RestoreResult
import com.agentflow.mobile.domain.repository.RestoreTimeline
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.time.Instant
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class FileRestoreRepositoryTest {
    private val sent = CopyOnWriteArrayList<String>()
    private val hosts = FakeHostRepository()
    private val expiry = SessionExpiry()
    private val registry = ActiveHostRegistry()
    private lateinit var host: HostProfile
    private lateinit var files: FileRestoreRepository

    @Volatile
    private var session = """"role":"agent","status":"idle""""

    @Volatile
    private var checkpoints = listOf(checkpoint(0, null), checkpoint(1, "t1"), checkpoint(2, "t2"))

    @Volatile
    private var items = listOf(said("t1", 1, "날짜 넣어 줘"), said("t2", 3, "마감일도 넣어 줘"))

    @Volatile
    private var answer = MockResponse().setBody("""{"index":1,"restored":["a.kt","b.kt"],"deleted":["new.kt"],"lessonCaptureFailed":false}""")

    private val server = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse = when (request.path) {
                "/api/sessions/s/checkpoints" -> MockResponse().setBody("""{"checkpoints":[${checkpoints.joinToString(",")}]}""")
                "/api/sessions/s" -> MockResponse().setBody(
                    """{"session":{"id":"s","provider":"someday-cli",$session},"threads":[],"turns":[],"items":[${items.joinToString(",")}]}""",
                )
                "/api/sessions/s/restore" -> {
                    sent += "${request.method} ${request.body.readUtf8()}"
                    answer
                }
                else -> MockResponse().setResponseCode(404)
            }
        }
    }

    private fun checkpoint(index: Int, turn: String?) =
        """{"sessionId":"s","index":$index,"ref":"refs/x/$index","commit":"c$index","turnId":${turn?.let { "\"$it\"" }},"createdAt":"2026-12-03T01:0$index:00Z"}"""

    private fun said(turn: String, position: Int, text: String) =
        """{"sessionId":"s","threadId":"t","turnId":"$turn","position":$position,"createdAt":"2026-12-03T00:0$position:00Z",
           "item":{"id":"u-$position","kind":"user_message","input":{"text":"$text"}}}"""

    private fun answered(turn: String, position: Int) =
        """{"sessionId":"s","threadId":"t","turnId":"$turn","position":$position,"item":{"id":"a-$position","kind":"assistant_message","text":"했어요"}}"""

    private fun refuse(status: Int, code: String) {
        answer = MockResponse().setResponseCode(status).setBody("""{"error":{"code":"$code","message":"Cannot restore files"}}""")
    }

    private fun timeline() = runBlocking { files.timeline(host, "s") }

    private fun restore() = runBlocking { files.restore(host, "s", "t2") }

    @Before
    fun connect() {
        server.start()
        host = requireNotNull(hosts.activeProfile.value)
            .copy(baseUrl = server.url("/").toString().trimEnd('/'), pairedAtEpochMs = 10L)
        hosts.activeProfile.value = host
        registry.update(host.baseUrl, "phone-token", host.id, host.pairedAtEpochMs)
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideFileRestoreApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
        files = FileRestoreRepository(hosts, registry, api, expiry)
    }

    @After
    fun disconnect() = server.shutdown()

    @Test
    fun pointsAreNewestFirstAndNamedByTheWordsThatStartedTheAnswer() {
        items = listOf(
            said("t2", 5, "나중에 덧붙인 말"),
            answered("t1", 2),
            said("t1", 1, "\\n  날짜를   넣어 줘\\n자세한 설명"),
            said("t2", 3, ""),
        )
        assertEquals(
            RestoreTimeline(
                listOf(
                    RestorePoint("t2", "", Instant.parse("2026-12-03T00:03:00Z").toEpochMilli()),
                    RestorePoint("t1", "날짜를 넣어 줘", Instant.parse("2026-12-03T00:01:00Z").toEpochMilli()),
                ),
                null,
            ),
            timeline().getOrThrow(),
        )
    }

    @Test
    fun anAnswerWithNothingBeforeItIsNotOffered() {
        checkpoints = listOf(checkpoint(0, "t1"), checkpoint(1, "t2"))
        assertEquals(listOf("t2"), timeline().getOrThrow().points.map { it.turnId })
        checkpoints = listOf(checkpoint(0, "t1"), checkpoint(1, "t1"))
        assertEquals(emptyList<RestorePoint>(), timeline().getOrThrow().points)
    }

    @Test
    fun aConversationThatCannotBeRestoredSaysWhy() {
        fun blockOf(fields: String): RestoreBlock? {
            session = fields
            return timeline().getOrThrow().block
        }
        assertEquals(null, blockOf(""""role":"agent","status":"idle""""))
        assertEquals(RestoreBlock.NOT_AVAILABLE, blockOf(""""role":"pm","status":"idle""""))
        assertEquals(RestoreBlock.NOT_AVAILABLE, blockOf(""""role":"agent","status":"idle","afRun":"run-1""""))
        assertEquals(RestoreBlock.BUSY, blockOf(""""role":"agent","status":"running""""))
        assertEquals(RestoreBlock.BUSY, blockOf(""""role":"agent","status":"waiting""""))
        assertEquals(RestoreBlock.ARCHIVED, blockOf(""""role":"agent","status":"idle","archivedAt":"2026-12-03T00:00:00Z""""))
        assertEquals(RestoreBlock.FOLDER_REMOVED, blockOf(""""role":"agent","status":"idle","worktreeRemovedAt":"2026-12-03T00:00:00Z""""))
        checkpoints = emptyList()
        assertEquals(RestoreBlock.NOT_AVAILABLE, blockOf(""""role":"agent","status":"idle""""))
        items = emptyList()
        assertEquals(RestoreBlock.NO_ANSWER_YET, blockOf(""""role":"agent","status":"idle""""))
    }

    @Test
    fun theRestoreNamesTheAnswerAndCountsWhatTheServerChanged() {
        assertEquals(RestoreResult.Done(restored = 2, deleted = 1), restore())
        assertEquals(listOf("""POST {"turnId":"t2"}"""), sent)
    }

    @Test
    fun everyRefusalKeepsItsReasonAndIsSentOnce() {
        listOf(
            Triple(409, "turn_running", "답변이 진행 중"),
            Triple(409, "session_archived", "보관한 대화"),
            Triple(409, "worktree_removed", "작업 폴더가 지워져"),
            Triple(409, "session_read_only", "읽기만 하는 대화"),
            Triple(409, "restore_failed", "일부 파일이 이미 바뀌었을 수 있"),
            Triple(404, "checkpoint_not_found", "기록을 찾지 못해"),
            Triple(400, "no_baseline", "앞선 기록이 없어"),
            Triple(400, "not_a_git_repo", "Git으로 관리하는 폴더"),
            Triple(403, "forbidden", "권한"),
            Triple(503, "shutting_down", "꺼지는 중"),
            Triple(409, "someday_reason", "someday_reason"),
        ).forEach { (status, code, words) ->
            sent.clear()
            refuse(status, code)
            val refused = restore() as RestoreResult.Refused
            assertTrue("$code: ${refused.reason}", words in refused.reason)
            assertEquals(code, 1, sent.size)
        }
    }

    @Test
    fun aLostOrBrokenAnswerIsNeverReportedAsDone() {
        listOf(
            MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST),
            MockResponse().setBody("{}"),
            MockResponse().setBody("not json"),
            MockResponse().setResponseCode(500).setBody("""{"error":{"code":"internal","message":"boom"}}"""),
            MockResponse().setResponseCode(503).setHeader("Retry-After", "0"),
        ).forEach { broken ->
            sent.clear()
            answer = broken
            assertEquals(RestoreResult.Unknown, restore())
            assertEquals(1, sent.size)
        }
    }

    @Test
    fun anotherComputerNeverGetsTheRequest() {
        val other = host.copy(id = "other-desk")
        hosts.activeProfile.value = other
        assertTrue(restore() is RestoreResult.Refused)
        assertTrue(timeline().isFailure)
        assertEquals(emptyList<String>(), sent)
    }

    @Test
    fun anExpiredPairingIsRememberedAndNotSentAgain() {
        answer = MockResponse().setResponseCode(401)
        assertTrue(restore() is RestoreResult.Refused)
        assertTrue(expiry.isExpired(host))
        assertTrue(restore() is RestoreResult.Refused)
        assertEquals(1, sent.size)
    }
}
