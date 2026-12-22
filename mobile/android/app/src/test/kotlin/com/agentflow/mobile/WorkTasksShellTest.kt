package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.LastChat
import java.security.Security
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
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

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class WorkTasksShellTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val requests = CopyOnWriteArrayList<String>()
    private val bodies = CopyOnWriteArrayList<String>()
    private var scenario: ActivityScenario<MainActivity>? = null

    @Volatile private var capability = "available"
    @Volatile private var revision = "0000000000000001"
    @Volatile private var pmAnswers = 1
    @Volatile private var question = true
    @Volatile private var paused = true
    @Volatile private var socket: WebSocket? = null

    private val store by lazy {
        EncryptedHostProfileStore(RuntimeEnvironment.getApplication(), KeystoreTokenCipher(), NetworkModule.provideJson())
    }

    private val pm = """{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"idle","role":"pm","updatedAt":"2026-12-02T00:00:00Z"}"""
    private fun work(id: String, title: String) =
        """{"id":"$id","projectId":"p","title":"$title","status":"idle","role":"worker","purpose":"work_task","parentSessionId":"s-pm","updatedAt":"2026-12-23T00:00:00Z"}"""
    private val sessions = mapOf(
        "s-pm" to pm,
        "s-copy" to work("s-copy", "모집 문구"),
        "s-poster" to work("s-poster", "포스터 시안"),
    )

    private fun tasks(): String {
        val copy = if (question) {
            """"status":"needs_review","reason":"question","request":{"id":"wreq-1","type":"question","sessionId":"s-copy","title":"말투를 어떻게 할까요?","options":[],"createdAt":"2026-12-23T00:00:00Z"}"""
        } else {
            """"status":"running","reason":null,"activity":"문구 쓰는 중","request":null"""
        }
        val dev = if (paused) """"status":"paused","reason":"user","canResume":true""" else """"status":"running","reason":null,"canResume":false"""
        return """{"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"$revision",
            "pm":{"answerCount":$pmAnswers,"latestAnswerAt":null},"tasks":[
            {"id":"t-copy","ref":"copy","title":"모집 문구","sessionId":"s-copy","todo":{"done":1,"total":3},"startedAt":"2026-12-23T00:00:00Z",$copy},
            {"id":"t-poster","ref":"poster","title":"포스터 시안","sessionId":"s-poster","status":"needs_review","reason":"result",
             "request":{"id":"wreq-2","type":"result","sessionId":"s-poster","title":"시안을 골라 주세요","options":[{"id":"a","title":"따뜻한 색"}],"createdAt":"2026-12-23T00:00:00Z"}},
            {"id":"t-dev","ref":"dev","title":"신청 화면","sessionId":null,$dev},
            {"id":"t-post","ref":"post","title":"예약 게시","sessionId":null,"status":"waiting","reason":"dependency","waitingFor":[{"ref":"copy","title":"모집 문구"}]},
            {"id":"t-old","ref":"old","title":"자료 조사","sessionId":null,"status":"done","reason":null}]}"""
    }

    private val server = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                if (request.getHeader("Upgrade").equals("websocket", ignoreCase = true)) {
                    return MockResponse().withWebSocketUpgrade(object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            socket = webSocket
                        }
                    })
                }
                val path = request.path.orEmpty().substringBefore('?')
                requests += "${request.method} $path"
                val detail = sessions[path.removePrefix("/api/sessions/")]
                return when {
                    path == "/api/snapshot" -> MockResponse().setBody(
                        """{"seq":1,"projects":[{"id":"p","name":"reading-club"}],"sessions":[${sessions.values.joinToString(",")}],
                           "capabilities":{"schema":1,"items":{"sessions.pm_work_tasks":{"state":"$capability"}}}}""",
                    )
                    path == "/api/bots/status" -> MockResponse().setBody("""{"estop":false}""")
                    path == "/api/sessions/s-pm/work-tasks" -> MockResponse().setBody(tasks())
                    path == "/api/sessions/s-pm/work-tasks/t-dev/resume" -> {
                        paused = false
                        MockResponse().setBody("{}")
                    }
                    path == "/api/sessions/s-copy/respond" -> {
                        bodies += request.body.readUtf8()
                        question = false
                        MockResponse().setBody("""{"ok":true,"requestId":"wreq-1"}""")
                    }
                    detail != null -> MockResponse().setBody("""{"session":$detail,"items":[]}""")
                    else -> MockResponse().setResponseCode(404).setBody("""{"error":{"code":"not_found","message":"missing"}}""")
                }
            }
        }
        start()
    }

    @Before
    fun pair() {
        SoftwareAndroidKeyStore.key.set(null)
        Security.addProvider(SoftwareAndroidKeyStore)
        runBlocking {
            store.saveProfiles(
                listOf(
                    HostProfile(
                        id = "desk",
                        displayName = "desk",
                        baseUrl = server.url("/").toString().trimEnd('/'),
                        transportKind = TailscaleTransportKind.LAN_FALLBACK,
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        isActive = true,
                        pairedAtEpochMs = 1L,
                    ),
                ),
            )
            store.saveToken("desk", "token")
        }
        DevicePrefs(RuntimeEnvironment.getApplication()).setLastChat("desk", LastChat("p", "s-pm"))
    }

    @After
    fun close() {
        scenario?.close()
        runBlocking {
            store.saveProfiles(emptyList())
            store.saveToken("desk", null)
        }
        server.shutdown()
        Security.removeProvider(SoftwareAndroidKeyStore.name)
    }

    private fun launch() {
        scenario = ActivityScenario.launch(MainActivity::class.java)
        awaitText("봄 모집 준비")
    }

    private fun awaitText(text: String) = composeRule.waitUntil(30_000) {
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    private fun openList(strip: String) {
        awaitText(strip)
        composeRule.onNodeWithTag("work-tasks-strip").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("work-tasks-sheet").assertIsDisplayed()
    }

    @Test
    fun aServerWithoutTheCapabilityShowsNoTasksAndIsNeverAsked() {
        capability = "disabled"
        launch()
        composeRule.waitForIdle()
        assertTrue(composeRule.onAllNodesWithTag("work-tasks-strip").fetchSemanticsNodes().isEmpty())
        assertTrue(requests.none { "work-tasks" in it })
    }

    @Test
    fun theStripOpensTheTaskSessionWhereItsQuestionIsAnsweredOnce() {
        launch()
        openList("확인 필요 2 · 작업 5개")
        composeRule.onNodeWithText("모집 문구 작업이 끝나면 시작").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("work-task-t-copy").performScrollTo().performClick()
        awaitText("PM 대화로 돌아가기")
        composeRule.onNodeWithTag("assigned-work-task").assertIsDisplayed()
        composeRule.onNode(isSelectable() and hasText("프로젝트")).assertDoesNotExist()
        composeRule.onNodeWithText("제한 시간 안에", substring = true).assertDoesNotExist()
        composeRule.onNodeWithTag("session-question-text-wreq-1-answer").performScrollTo().performTextInput("친근하게")
        composeRule.onNodeWithTag("session-question-submit-wreq-1").performScrollTo().performClick()
        awaitText("문구 쓰는 중")
        assertEquals(
            listOf("""{"requestId":"wreq-1","response":{"kind":"answer","answers":{"answer":["친근하게"]}}}"""),
            bodies.toList(),
        )
        assertEquals(LastChat("p", "s-pm"), DevicePrefs(RuntimeEnvironment.getApplication()).lastChat("desk"))
        composeRule.onNodeWithTag("work-task-back-to-pm").performScrollTo().performClick()
        composeRule.waitUntil(10_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("assigned-work-task").fetchSemanticsNodes().isEmpty()
        }
        composeRule.onNode(isSelectable() and hasText("프로젝트")).assertIsDisplayed()
    }

    @Test
    fun aResultThatCannotBeShownIsNotAnswerableFromThePhone() {
        launch()
        openList("확인 필요 2")
        composeRule.onNodeWithTag("work-task-t-poster").performScrollTo().performClick()
        awaitText("Mac의 작업 패널에서 확인해 주세요.")
        composeRule.onNodeWithTag("session-question-submit-wreq-2").assertDoesNotExist()
        composeRule.onNodeWithText("이 작업에 할 말을 입력하세요…").assertIsDisplayed()
    }

    @Test
    fun resumingAPausedTaskAndAServerUpdateRefreshTheList() {
        launch()
        openList("확인 필요 2")
        composeRule.onNodeWithTag("work-task-resume-t-dev").performScrollTo().performClick()
        composeRule.waitUntil(10_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("work-task-resume-t-dev").fetchSemanticsNodes().isEmpty()
        }
        assertEquals(1, requests.count { it == "POST /api/sessions/s-pm/work-tasks/t-dev/resume" })
        composeRule.waitUntil(10_000) { socket != null }
        val loads = requests.count { it == "GET /api/sessions/s-pm/work-tasks" }
        question = false
        revision = "0000000000000002"
        socket!!.send("""{"type":"work_tasks","action":"updated","projectId":"p","sessionId":"s-pm","revision":"$revision","at":"2026-12-23T00:00:00Z"}""")
        awaitText("확인 필요 1 · 작업 5개")
        assertTrue(requests.count { it == "GET /api/sessions/s-pm/work-tasks" } > loads)
    }

    @Test
    fun taskSessionsStayOutOfTheProjectConversations() {
        launch()
        composeRule.onNodeWithTag("home-project-target-picker").performClick()
        awaitText("프로젝트 바꾸기")
        composeRule.onNode(isSelectable() and hasText("reading-club")).assertTextContains("현재 프로젝트", substring = true)
        composeRule.onNodeWithText("대화 3개", substring = true).assertDoesNotExist()
    }
}
