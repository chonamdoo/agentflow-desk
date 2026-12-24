package com.agentflow.mobile

import android.Manifest
import android.app.NotificationManager
import android.content.Intent
import android.net.Uri
import android.webkit.WebResourceRequest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationDeepLinkParser
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkDocument
import com.agentflow.mobile.core.model.WorkDocumentFormat
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.notification.ApprovalNotifier
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.LastChat
import com.agentflow.mobile.ui.screens.LockedWebViewClient
import com.agentflow.mobile.ui.screens.lockedPage
import com.agentflow.mobile.ui.screens.lockedWebView
import java.security.Security
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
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
    @Volatile private var posterFormat = "svg"
    @Volatile private var posterOpen = true
    @Volatile private var sendOpen = false
    @Volatile private var proposed = false
    @Volatile private var plansStatus = 200
    @Volatile private var tasksStatus = 200
    @Volatile private var dropTasks = false
    @Volatile private var holdTasks: CountDownLatch? = null
    @Volatile private var noTasks = false
    @Volatile private var alreadyDone = false
    @Volatile private var archived = false
    @Volatile private var stopFails = true
    @Volatile private var stopRefused = false
    @Volatile private var archiveBoard = false
    @Volatile private var allFinished = false
    private val sockets = CopyOnWriteArrayList<WebSocket>()

    private val store by lazy {
        EncryptedHostProfileStore(RuntimeEnvironment.getApplication(), KeystoreTokenCipher(), NetworkModule.provideJson())
    }

    private val pm
        get() = """{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"${if (archived) "archived" else "idle"}","role":"pm",
            "archivedAt":${if (archived) "\"2026-12-23T00:00:00Z\"" else "null"},"updatedAt":"2026-12-02T00:00:00Z"}"""
    private fun work(id: String, title: String) =
        """{"id":"$id","projectId":"p","title":"$title","status":"idle","role":"worker","purpose":"work_task","parentSessionId":"s-pm","updatedAt":"2026-12-23T00:00:00Z"}"""
    private val sessions get() = mapOf(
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
        val poster = if (posterOpen) {
            """"status":"needs_review","reason":"result","request":{"id":"wreq-2","type":"result","sessionId":"s-poster","title":"시안을 골라 주세요","options":[{"id":"option-1","title":"따뜻한 색"},{"id":"option-2","title":"차분한 색"}],"createdAt":"2026-12-23T00:00:00Z"}"""
        } else if (sendOpen) {
            """"status":"needs_review","reason":"send","request":{"id":"wreq-3","type":"send","sessionId":"s-poster","title":"책방 메일(으)로 보낼까요?","options":[],"createdAt":"2026-12-23T00:00:00Z"}"""
        } else {
            """"status":"done","reason":null,"request":null"""
        }
        if (proposed) {
            return """{"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"$revision","pm":{"answerCount":0,"latestAnswerAt":null},"tasks":[
                {"id":"t-1","ref":"copy","batchId":"b-1","title":"모집 문구","sessionId":null,"status":"not_started","reason":"plan_not_approved"},
                {"id":"t-2","ref":"post","batchId":"b-1","title":"예약 게시","sessionId":null,"status":"not_started","reason":"plan_not_approved"}]}"""
        }
        val dev = if (paused) """"status":"paused","reason":"user","canResume":true""" else """"status":"running","reason":null,"canResume":false"""
        return """{"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"$revision",
            "pm":{"answerCount":$pmAnswers,"latestAnswerAt":null},"tasks":[
            {"id":"t-copy","ref":"copy","title":"모집 문구","sessionId":"s-copy","todo":{"done":1,"total":3},"startedAt":"2026-12-23T00:00:00Z",$copy},
            {"id":"t-poster","ref":"poster","title":"포스터 시안","sessionId":"s-poster",$poster},
            {"id":"t-dev","ref":"dev","title":"신청 화면","sessionId":null,$dev},
            {"id":"t-post","ref":"post","title":"예약 게시","sessionId":null,"status":"waiting","reason":"dependency","waitingFor":[{"ref":"copy","title":"모집 문구"}]},
            {"id":"t-old","ref":"old","title":"자료 조사","sessionId":null,"status":"done","reason":null}]}"""
    }

    private fun posterDetail(): String {
        val head = """"task":{"id":"t-poster","title":"포스터 시안","sessionId":"s-poster","status":"needs_review"}"""
        val offer = """{"summary":"두 가지를 만들었어요.","options":[
            {"id":"option-1","title":"따뜻한 색","format":"$posterFormat","content":"<svg><script>steal()</script></svg>"},
            {"id":"option-2","title":"차분한 색","format":"markdown","content":"차분한 시안 설명"}]}"""
        return when {
            posterOpen -> """{$head,"request":{"id":"wreq-2","type":"result","title":"시안을 골라 주세요","content":$offer},"result":null}"""
            sendOpen -> """{$head,"request":{"id":"wreq-3","type":"send","title":"책방 메일(으)로 보낼까요?","content":
                {"connectorId":"c","kind":"gmail","accountLabel":"책방 메일","botId":"b","recipients":["${recipients.joinToString("\",\"")}"],
                 "subject":"봄 모집 안내","body":"첫 줄\n마지막 줄","threadId":null}},"result":null}"""
            else -> """{$head,"request":null,"result":{"type":"result","title":"시안을 골라 주세요","content":$offer,"choice":{"id":"option-2","title":"차분한 색"}}}"""
        }
    }

    private val inbox = """[{"id":"wreq-2","kind":"question","status":"open","notify":"needs_you","title":"시안을 골라 주세요",
        "projectId":"p","sessionId":"s-poster","createdAt":"2026-12-23T00:00:00.123456Z"}]"""
    private val stopRefusal =
        """{"error":{"code":"work_tasks_not_stopped","message":"Some work tasks could not be stopped"},"openCount":1}"""

    private fun archiveTasks(): String {
        val copy = if (stopRefused) {
            """"status":"paused","reason":"user""""
        } else {
            """"status":"running","reason":null,"activity":"두 번째 문구 쓰는 중""""
        }
        val open = if (allFinished) {
            ""
        } else {
            """{"id":"t-copy","title":"모집 문구",$copy},{"id":"t-poster","title":"포스터 시안","status":"needs_review","reason":"start_unknown"},"""
        }
        return """{"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"$revision","pm":{"answerCount":0,"latestAnswerAt":null},"tasks":[
            $open{"id":"t-old","title":"자료 조사","status":"done","reason":null},
            {"id":"t-gone","title":"지난 작업","status":"failed","reason":"cancelled"}]}"""
    }

    private val recipients = (1..12).map { "reader$it@example.com" }

    private val server = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                if (request.getHeader("Upgrade").equals("websocket", ignoreCase = true)) {
                    return MockResponse().withWebSocketUpgrade(object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            sockets += webSocket
                        }
                    })
                }
                val path = request.path.orEmpty().substringBefore('?')
                requests += "${request.method} $path"
                val detail = sessions[path.removePrefix("/api/sessions/")]
                if (path == "/api/sessions/s-pm/work-tasks") holdTasks?.await(10, TimeUnit.SECONDS)
                return when {
                    path == "/api/snapshot" -> MockResponse().setBody(
                        """{"seq":1,"projects":[{"id":"p","name":"reading-club"}],"sessions":[${(if (archived) sessions - "s-pm" else sessions).values.joinToString(",")}],
                           "inbox":${if (archived) inbox else "[]"},
                           "capabilities":{"schema":1,"items":{"sessions.pm_work_tasks":{"state":"$capability"}}}}""",
                    )
                    path == "/api/bots/status" -> MockResponse().setBody("""{"estop":false}""")
                    path == "/api/sessions/s-pm/work-tasks" && dropTasks ->
                        MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST)
                    path == "/api/sessions/s-pm/work-tasks" && noTasks -> MockResponse().setBody(
                        """{"schema":"desk-work-tasks/1","sessionId":"s-pm","projectId":"p","revision":"$revision","pm":{"answerCount":0},"tasks":[]}""",
                    )
                    path == "/api/sessions/s-pm/work-tasks" -> if (tasksStatus == 200) {
                        MockResponse().setBody(if (archiveBoard) archiveTasks() else tasks())
                    } else {
                        MockResponse().setResponseCode(tasksStatus).setBody("""{"error":{"code":"http_$tasksStatus","message":"denied"}}""")
                    }
                    path == "/api/sessions/s-pm/work-tasks/t-dev/resume" -> {
                        paused = false
                        if (alreadyDone) {
                            MockResponse().setResponseCode(409)
                                .setBody("""{"error":{"code":"task_already_done","message":"The work task is already complete"}}""")
                        } else {
                            MockResponse().setBody("{}")
                        }
                    }
                    path == "/api/sessions/s-pm/work-tasks/t-poster" -> MockResponse().setBody(posterDetail())
                    path == "/api/sessions/s-pm/work-tasks/t-copy" -> MockResponse().setBody(
                        """{"task":{"id":"t-copy"},"request":{"id":"wreq-1","type":"question","content":{"context":"회원이 읽을 글이에요."}},"result":null}""",
                    )
                    path == "/api/projects/p/swarm/batches" -> if (plansStatus == 200) {
                        MockResponse().setBody(
                            """{"batches":[{"batchId":"b-1","planSha":"x","state":"proposed","baseOid":null,"slices":[
                               {"ref":"copy","task":"모집 문구 세 가지를 써 주세요","title":"모집 문구","completion":"human_choice","dependsOn":[],"ownedPaths":[],"acceptanceCommand":""},
                               {"ref":"post","task":"예약해 주세요","title":"예약 게시","completion":"human_approval","dependsOn":["copy"],"ownedPaths":[],"acceptanceCommand":""}]}]}""",
                        )
                    } else {
                        MockResponse().setResponseCode(plansStatus).setBody("""{"error":{"code":"project_forbidden","message":"denied"}}""")
                    }
                    path == "/api/sessions/s-poster/respond" -> {
                        bodies += request.body.readUtf8()
                        val id = if (posterOpen) "wreq-2" else "wreq-3"
                        posterOpen = false
                        sendOpen = false
                        revision += "1"
                        MockResponse().setBody("""{"ok":true,"requestId":"$id"}""")
                    }
                    path == "/api/sessions/s-pm/archive" -> {
                        val body = request.body.readUtf8()
                        bodies += body
                        if (stopFails && "stop" in body) {
                            stopRefused = true
                            MockResponse().setResponseCode(409).setBody(stopRefusal)
                        } else {
                            archived = true
                            MockResponse().setBody("""{"session":$pm}""")
                        }
                    }
                    path == "/api/projects/p/sessions/archived" -> MockResponse().setBody("""{"sessions":[${if (archived) pm else ""}],"nextCursor":null}""")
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
        pairAs(MobileScope.MOBILE_STANDARD)
        DevicePrefs(RuntimeEnvironment.getApplication()).setLastChat("desk", LastChat("p", "s-pm"))
    }

    private fun pairAs(scope: MobileScope) {
        runBlocking {
            store.saveProfiles(
                listOf(
                    HostProfile(
                        id = "desk",
                        displayName = "desk",
                        baseUrl = server.url("/").toString().trimEnd('/'),
                        transportKind = TailscaleTransportKind.LAN_FALLBACK,
                        scope = scope.wire,
                        isActive = true,
                        pairedAtEpochMs = 1L,
                    ),
                ),
            )
            store.saveToken("desk", "token")
        }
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

    private fun broadcast(event: String) = sockets.forEach { it.send(event) }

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

    private fun SemanticsNodeInteraction.pressInSheet() {
        assertIsDisplayed().assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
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
    fun aReadOnlyPhoneKeepsTheResumeButtonAndSaysWhy() {
        pairAs(MobileScope.MOBILE_READONLY)
        launch()
        openList("확인 필요 2")
        composeRule.onNodeWithTag("work-task-resume-t-dev").performScrollTo().assertIsNotEnabled()
        composeRule.onNode(hasText("보기만 권한", substring = true) and hasAnyAncestor(hasTestTag("work-tasks-resume-locked")), useUnmergedTree = true)
            .assertExists()
        assertTrue(requests.none { it.endsWith("/resume") })
    }

    @Test
    fun aRefusedPhoneIsToldItHasNoPermissionInsteadOfSeeingNoTasks() {
        tasksStatus = 403
        launch()
        awaitText("이 프로젝트의 작업을 볼 권한이 없어요")
        composeRule.onNodeWithText("Mac에서 확인", substring = true).assertDoesNotExist()
        composeRule.onNodeWithTag("work-tasks-strip").assertDoesNotExist()
        composeRule.onNodeWithTag("work-tasks-retry").assertDoesNotExist()
    }

    @Test
    fun losingPermissionHidesTheTasksThatWereShown() {
        launch()
        awaitText("확인 필요 2 · 작업 5개")
        composeRule.waitUntil(10_000) { sockets.isNotEmpty() }
        tasksStatus = 403
        broadcast("""{"type":"work_tasks","action":"updated","projectId":"p","sessionId":"s-pm","revision":"0000000000000009","at":"2026-12-23T00:00:00Z"}""")
        awaitText("이 프로젝트의 작업을 볼 권한이 없어요")
        composeRule.onNodeWithTag("work-tasks-strip").assertDoesNotExist()
    }

    @Test
    fun aFailedFirstLoadCanBeRetried() {
        tasksStatus = 500
        launch()
        awaitText("작업을 불러오지 못했어요")
        tasksStatus = 200
        composeRule.onNodeWithTag("work-tasks-retry").performClick()
        awaitText("확인 필요 2 · 작업 5개")
        composeRule.onNodeWithTag("work-tasks-failed").assertDoesNotExist()
    }

    @Test
    fun aFirstLoadThatLosesTheConnectionSaysWhyAndCanBeRetried() {
        dropTasks = true
        launch()
        awaitText("연결이 끊겼습니다. 다시 불러오세요.")
        composeRule.onNodeWithTag("work-tasks-failed").assertExists()
        composeRule.onNodeWithTag("work-tasks-strip").assertDoesNotExist()
        dropTasks = false
        composeRule.onNodeWithTag("work-tasks-retry").performClick()
        awaitText("확인 필요 2 · 작업 5개")
        composeRule.onNodeWithTag("work-tasks-failed").assertDoesNotExist()
    }

    @Test
    fun aRereadThatFailsKeepsTheListAndOffersToLoadAgain() {
        launch()
        awaitText("확인 필요 2 · 작업 5개")
        composeRule.waitUntil(10_000) { sockets.isNotEmpty() }
        dropTasks = true
        broadcast("""{"type":"work_tasks","action":"updated","projectId":"p","sessionId":"s-pm","revision":"0000000000000009","at":"2026-12-23T00:00:00Z"}""")
        awaitText("연결이 끊겼습니다. 다시 불러오세요.")
        composeRule.onNodeWithTag("work-tasks-strip").assertExists()
        dropTasks = false
        composeRule.onNodeWithTag("work-tasks-retry").performClick()
        composeRule.waitUntil(10_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("work-tasks-failed").fetchSemanticsNodes().isEmpty()
        }
    }

    @Test
    fun aFailedRereadOfAnEmptyListIsNotShownAsNothing() {
        noTasks = true
        launch()
        composeRule.waitUntil(10_000) { sockets.isNotEmpty() && "GET /api/sessions/s-pm/work-tasks" in requests }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("work-tasks-strip").assertDoesNotExist()
        dropTasks = true
        broadcast("""{"type":"work_tasks","action":"updated","projectId":"p","sessionId":"s-pm","revision":"0000000000000009","at":"2026-12-23T00:00:00Z"}""")
        awaitText("작업을 불러오지 못했어요")
        composeRule.onNodeWithTag("work-tasks-retry").assertExists()
    }

    @Test
    fun theStripOpensTheTaskSessionWhereItsQuestionIsAnsweredOnce() {
        launch()
        openList("확인 필요 2 · 작업 5개")
        composeRule.onNodeWithText("모집 문구 작업이 끝나면 시작").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("work-task-t-copy").performScrollTo().pressInSheet()
        awaitText("PM 대화로 돌아가기")
        awaitText("회원이 읽을 글이에요.")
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
        assertEquals(LastChat("p", "s-copy"), DevicePrefs(RuntimeEnvironment.getApplication()).lastChat("desk"))
        composeRule.onNodeWithTag("work-task-back-to-pm").performScrollTo().performClick()
        composeRule.waitUntil(10_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("assigned-work-task").fetchSemanticsNodes().isEmpty()
        }
        composeRule.onNode(isSelectable() and hasText("프로젝트")).assertIsDisplayed()
    }

    @Test
    fun aResultThatCannotBeShownIsNotAnswerableFromThePhone() {
        posterFormat = "pdf"
        launch()
        openList("확인 필요 2")
        composeRule.onNodeWithTag("work-task-t-poster").performScrollTo().pressInSheet()
        awaitText("내용을 보고 정해야 해요. 휴대폰에서는 이 요청에 답할 수 없어요.")
        composeRule.onNodeWithText("두 가지를 만들었어요.").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("따뜻한 색").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("Mac", substring = true).assertDoesNotExist()
        composeRule.onNodeWithTag("session-question-submit-wreq-2").assertDoesNotExist()
        composeRule.onNodeWithTag("work-task-accept").assertDoesNotExist()
        composeRule.onNodeWithText("이 작업에 할 말을 입력하세요…").assertIsDisplayed()
    }

    @Test
    fun aResultIsShownAndChosenOnce() {
        launch()
        openList("확인 필요 2")
        composeRule.onNodeWithTag("work-task-t-poster").performScrollTo().pressInSheet()
        awaitText("차분한 시안 설명")
        composeRule.onNodeWithTag("work-task-accept").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithTag("work-document-raw").performScrollTo().performClick()
        composeRule.onNodeWithTag("work-document-source").assertTextContains("steal()", substring = true)
        composeRule.onNodeWithTag("work-choice-option-2").performScrollTo().performClick()
        composeRule.onNodeWithTag("work-task-accept").performScrollTo().performClick()
        awaitText("정한 결과")
        composeRule.onNodeWithTag("work-task-review").assertDoesNotExist()
        assertEquals(
            listOf("""{"requestId":"wreq-2","response":{"kind":"answer","answers":{"choice":["option-2"]}}}"""),
            bodies.toList(),
        )
    }

    @Test
    fun aMessageShowsEveryRecipientBeforeItCanBeApproved() {
        posterOpen = false
        sendOpen = true
        launch()
        openList("확인 필요 2")
        composeRule.onNodeWithTag("work-task-t-poster").performScrollTo().pressInSheet()
        awaitText("보내기 전에 확인")
        listOf("책방 메일", recipients.joinToString("\n"), "봄 모집 안내", "첫 줄\n마지막 줄").forEach {
            composeRule.onNodeWithText(it).performScrollTo().assertIsDisplayed()
        }
        composeRule.onNodeWithTag("work-task-accept").performScrollTo().performClick()
        composeRule.waitUntil(10_000) { bodies.isNotEmpty() }
        assertEquals(listOf("""{"requestId":"wreq-3","response":{"kind":"approval","decision":"allow_once"}}"""), bodies.toList())
    }

    @Test
    fun aProposedPlanCanBeReadBeforeItIsApproved() {
        proposed = true
        launch()
        openList("승인할 계획 · 작업 2개")
        composeRule.onNodeWithText("승인할 계획").assertExists()
        composeRule.onNode(hasText("Mac에서", substring = true) and hasAnyAncestor(hasTestTag("work-plan"))).assertDoesNotExist()
        awaitText("결과를 승인하면 완료 · 모집 문구 뒤에 시작")
        composeRule.onNodeWithTag("work-plan-copy").performScrollTo().pressInSheet()
        composeRule.onNodeWithText("모집 문구 세 가지를 써 주세요").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("승인").assertDoesNotExist()
    }

    @Test
    fun aRefusedPlanStillShowsItsTitles() {
        proposed = true
        plansStatus = 403
        launch()
        openList("승인할 계획 · 작업 2개")
        composeRule.onNodeWithText("모집 문구").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("예약 게시").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("work-plan-copy").assertDoesNotExist()
    }

    @Test
    fun generatedPagesCannotRunScriptsReachTheNetworkOrNavigate() {
        val document = WorkDocument(WorkDocumentFormat.HTML, "<p>안내</p>")
        val view = lockedWebView(RuntimeEnvironment.getApplication(), document) {}
        with(view.settings) {
            assertFalse(javaScriptEnabled || allowFileAccess || allowContentAccess || domStorageEnabled)
            assertTrue(blockNetworkLoads)
        }
        assertTrue("default-src 'none'" in lockedPage(document))
        val request = object : WebResourceRequest {
            override fun getUrl() = Uri.parse("https://example.com/pixel.png")
            override fun isForMainFrame() = true
            override fun isRedirect() = false
            override fun hasGesture() = false
            override fun getMethod() = "GET"
            override fun getRequestHeaders() = emptyMap<String, String>()
        }
        val client = LockedWebViewClient {}
        assertTrue(client.shouldOverrideUrlLoading(view, request))
        assertEquals(0, client.shouldInterceptRequest(view, request)!!.data.available())
    }

    @Test
    fun resumingAPausedTaskAndAServerUpdateRefreshTheList() {
        launch()
        openList("확인 필요 2")
        composeRule.onNodeWithTag("work-task-resume-t-dev").performScrollTo().pressInSheet()
        composeRule.waitUntil(10_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("work-task-resume-t-dev").fetchSemanticsNodes().isEmpty()
        }
        assertEquals(1, requests.count { it == "POST /api/sessions/s-pm/work-tasks/t-dev/resume" })
        composeRule.waitUntil(10_000) { sockets.isNotEmpty() }
        val loads = requests.count { it == "GET /api/sessions/s-pm/work-tasks" }
        question = false
        revision = "0000000000000002"
        broadcast("""{"type":"work_tasks","action":"updated","projectId":"p","sessionId":"s-pm","revision":"$revision","at":"2026-12-23T00:00:00Z"}""")
        awaitText("확인 필요 1 · 작업 5개")
        assertTrue(requests.count { it == "GET /api/sessions/s-pm/work-tasks" } > loads)
    }

    @Test
    fun resumingATaskThatAlreadyEndedSaysSoAndRefreshesTheList() {
        alreadyDone = true
        launch()
        openList("확인 필요 2")
        val loads = requests.count { it == "GET /api/sessions/s-pm/work-tasks" }
        composeRule.onNodeWithTag("work-task-resume-t-dev").performScrollTo().pressInSheet()
        composeRule.waitUntil(10_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("work-task-resume-t-dev").fetchSemanticsNodes().isEmpty()
        }
        awaitText("이미 끝난 작업이에요.")
        assertTrue(requests.count { it == "GET /api/sessions/s-pm/work-tasks" } > loads)
        assertEquals(1, requests.count { it == "POST /api/sessions/s-pm/work-tasks/t-dev/resume" })
    }

    @Test
    fun aRequestOfAnArchivedConversationStaysInConfirmationsAndOpensItsTask() {
        archived = true
        val app = RuntimeEnvironment.getApplication()
        shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val alerts = shadowOf(app.getSystemService(NotificationManager::class.java))
        DevicePrefs(app).setNotifiedWorkRequestIds(emptySet())
        scenario = ActivityScenario.launch(MainActivity::class.java)
        composeRule.waitUntil(30_000) { "GET /api/snapshot" in requests }
        composeRule.waitUntil(10_000) {
            composeRule.waitForIdle()
            alerts.allNotifications.any { it.channelId == ApprovalNotifier.WORK_REQUEST_CHANNEL_ID }
        }
        composeRule.onNode(isSelectable() and hasText("확인")).performClick()
        awaitText("시안을 골라 주세요")
        composeRule.onNodeWithText("시안을 골라 주세요").performClick()
        composeRule.waitUntil(10_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("assigned-work-task").fetchSemanticsNodes().isNotEmpty()
        }
        assertFalse(requests.any { it.startsWith("POST /api/inbox/") })
    }

    private fun confirmArchive() {
        launch()
        composeRule.onNode(isSelectable() and hasText("프로젝트")).performClick()
        composeRule.waitUntil(10_000) { composeRule.onAllNodesWithTag("project-p").fetchSemanticsNodes().isNotEmpty() }
        composeRule.onNodeWithTag("project-p").performClick()
        composeRule.onNodeWithText("담당 봇").performClick()
        composeRule.onNodeWithText("보관").performScrollTo().performClick()
        composeRule.onNode(hasText("보관") and hasAnyAncestor(isDialog())).performClick()
    }

    private fun askToArchive() {
        archiveBoard = true
        confirmArchive()
        awaitText("끝나지 않은 작업이 2개 있어요")
        assertEquals(emptyList<String>(), bodies.toList())
    }

    private fun awaitArchiveRequest() = composeRule.waitUntil(30_000) {
        composeRule.waitForIdle()
        bodies.isNotEmpty()
    }

    @Test
    fun aTaskListThatCannotBeReadIsSaidSoAndStillLetsThePhoneArchive() {
        tasksStatus = 500
        confirmArchive()
        awaitText("작업 목록을 읽지 못했어요")
        composeRule.onNodeWithTag("work-tasks-failed").assertExists()
        composeRule.onNodeWithTag("work-tasks-retry").assertExists()
        composeRule.onNodeWithTag("archive-tasks-stop").assertExists()
        assertEquals(emptyList<String>(), bodies.toList())
        composeRule.onNodeWithTag("archive-tasks-keep").performScrollTo().pressInSheet()
        awaitText("끝나지 않은 작업이 있었다면 계속해요.")
        assertEquals(listOf("{}"), bodies.toList())
    }

    @Test
    fun anArchiveSheetThatLostTheConnectionSaysWhyAndCanReadTheListAgain() {
        archiveBoard = true
        dropTasks = true
        confirmArchive()
        awaitText("연결이 끊겼습니다. 다시 불러오세요.")
        composeRule.onNodeWithText("작업 목록을 읽지 못했어요").assertExists()
        composeRule.onNodeWithTag("archive-tasks-keep").assertIsEnabled()
        dropTasks = false
        composeRule.onNodeWithTag("work-tasks-retry").performScrollTo().pressInSheet()
        awaitText("끝나지 않은 작업이 2개 있어요")
        composeRule.onNodeWithTag("work-tasks-failed").assertDoesNotExist()
        assertEquals(emptyList<String>(), bodies.toList())
    }

    @Test
    fun aRefusedArchiveSheetGivesTheReasonWithoutAReload() {
        tasksStatus = 403
        confirmArchive()
        awaitText("이 프로젝트의 작업을 볼 권한이 없어요")
        composeRule.onNodeWithText("작업 목록을 읽지 못했어요").assertExists()
        composeRule.onNodeWithTag("work-tasks-retry").assertDoesNotExist()
        composeRule.onNodeWithTag("archive-tasks-keep").assertExists()
        assertEquals(emptyList<String>(), bodies.toList())
    }

    @Test
    fun readingTheListAgainAndFindingNothingAsksToConfirmAgain() {
        tasksStatus = 500
        confirmArchive()
        awaitText("작업 목록을 읽지 못했어요")
        tasksStatus = 200
        archiveBoard = true
        allFinished = true
        composeRule.onNodeWithTag("work-tasks-retry").performScrollTo().pressInSheet()
        awaitText("대화를 보관하면")
        composeRule.onNodeWithTag("archive-tasks").assertDoesNotExist()
        assertEquals(emptyList<String>(), bodies.toList())
        composeRule.onNode(hasText("보관") and hasAnyAncestor(isDialog())).performClick()
        awaitArchiveRequest()
        assertEquals(listOf("{}"), bodies.toList())
    }

    @Test
    fun cancellingWhileReadingAgainDropsTheLateAnswer() {
        tasksStatus = 500
        confirmArchive()
        awaitText("작업 목록을 읽지 못했어요")
        tasksStatus = 200
        archiveBoard = true
        allFinished = true
        val held = CountDownLatch(1)
        holdTasks = held
        composeRule.onNodeWithTag("work-tasks-retry").performScrollTo().pressInSheet()
        composeRule.waitUntil(10_000) { requests.count { it == "GET /api/sessions/s-pm/work-tasks" } == 2 }
        composeRule.onNodeWithTag("work-tasks-retry").assertIsNotEnabled()
        composeRule.onNodeWithTag("archive-tasks-cancel").performScrollTo().assertIsEnabled().assertTextContains("취소").pressInSheet()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("archive-tasks").assertDoesNotExist()
        held.countDown()
        Thread.sleep(1_000)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("archive-tasks").assertDoesNotExist()
        composeRule.onNodeWithText("대화를 보관하면", substring = true).assertDoesNotExist()
        assertEquals(emptyList<String>(), bodies.toList())
    }

    @Test
    fun stoppingWithoutAReadListDoesNotSayThatEveryTaskStopped() {
        tasksStatus = 500
        stopFails = false
        confirmArchive()
        awaitText("작업 목록을 읽지 못했어요")
        composeRule.onNodeWithTag("archive-tasks-stop").performScrollTo().pressInSheet()
        awaitText("끝나지 않은 작업이 있었다면 멈췄어요.")
        composeRule.onNodeWithText("작업을 모두 멈췄어요", substring = true).assertDoesNotExist()
    }

    @Test
    fun tasksThatCannotBeReadAfterAFailedStopAreNotShownAsNone() {
        askToArchive()
        dropTasks = true
        composeRule.onNodeWithTag("archive-tasks-stop").performScrollTo().pressInSheet()
        awaitText("작업 1개를 멈추지 못했어요")
        awaitText("연결이 끊겼습니다. 다시 불러오세요.")
        dropTasks = false
        composeRule.onNodeWithTag("work-tasks-retry").performScrollTo().pressInSheet()
        composeRule.waitUntil(10_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("archive-task-t-poster").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithTag("work-tasks-failed").assertDoesNotExist()
        composeRule.onNodeWithText("작업 1개를 멈추지 못했어요").assertExists()
    }

    @Test
    fun finishedTasksDoNotHoldUpArchiving() {
        archiveBoard = true
        allFinished = true
        confirmArchive()
        awaitArchiveRequest()
        composeRule.onNodeWithTag("archive-tasks").assertDoesNotExist()
        assertEquals(listOf("{}"), bodies.toList())
    }

    @Test
    fun aServerWithoutTheCapabilityArchivesWithoutReadingTasks() {
        capability = "disabled"
        confirmArchive()
        awaitArchiveRequest()
        composeRule.onNodeWithTag("archive-tasks").assertDoesNotExist()
        assertEquals(listOf("{}"), bodies.toList())
        assertTrue(requests.none { "work-tasks" in it })
    }

    @Test
    fun aTaskThatCannotBeStoppedIsShownAloneAndCanBeLeftBehind() {
        askToArchive()
        composeRule.onNodeWithTag("archive-task-t-copy").assertTextContains("두 번째 문구 쓰는 중")
        composeRule.onNodeWithTag("archive-task-t-copy").assertTextContains("진행 중")
        composeRule.onNodeWithTag("archive-tasks-stop").performScrollTo().pressInSheet()
        awaitText("작업 1개를 멈추지 못했어요")
        composeRule.onNodeWithText("시작됐는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요.").assertIsDisplayed()
        composeRule.onNodeWithTag("archive-task-t-copy").assertDoesNotExist()
        composeRule.onNodeWithTag("archive-tasks-stop").assertDoesNotExist()
        assertEquals(listOf("""{"workTasks":"stop"}"""), bodies.toList())
        composeRule.onNodeWithTag("archive-tasks-keep").assertTextContains("이 작업은 두고 보관하기").performScrollTo().pressInSheet()
        awaitText("확인하지 못한 작업 1개는 그대로 뒀어요.")
        composeRule.onNodeWithTag("archive-tasks-open").performScrollTo().pressInSheet()
        awaitText("보관됨")
        assertEquals(listOf("""{"workTasks":"stop"}""", "{}"), bodies.toList())
    }

    @Test
    fun anArchivedConversationKeepsItsTasksWithinReach() {
        archived = true
        scenario = ActivityScenario.launch(MainActivity::class.java)
        composeRule.waitUntil(30_000) { "GET /api/snapshot" in requests }
        composeRule.onNode(isSelectable() and hasText("프로젝트")).performClick()
        composeRule.waitUntil(10_000) { composeRule.onAllNodesWithTag("project-p").fetchSemanticsNodes().isNotEmpty() }
        composeRule.onNodeWithTag("project-p").performClick()
        composeRule.onNodeWithTag("project-manage-toggle").performScrollTo().performClick()
        composeRule.onNodeWithText("보관함").performScrollTo().performClick()
        composeRule.waitUntil(10_000) { composeRule.onAllNodesWithTag("archived-open-s-pm").fetchSemanticsNodes().isNotEmpty() }
        composeRule.onNodeWithTag("archived-open-s-pm").performScrollTo().performClick()
        awaitText("보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요.")
        composeRule.onNodeWithTag("composer-input").assertDoesNotExist()
        openList("확인 필요 2 · 작업 5개")
        composeRule.onNodeWithTag("work-task-resume-t-dev").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun openTasksCanAllBeStoppedBeforeArchiving() {
        stopFails = false
        askToArchive()
        composeRule.onNodeWithTag("archive-tasks-stop").performScrollTo().pressInSheet()
        awaitText("작업 2개를 모두 멈췄어요. 바뀐 파일은 남아 있어요.")
        assertEquals(listOf("""{"workTasks":"stop"}"""), bodies.toList())
    }

    @Test
    fun cancellingLeavesTheConversationAndItsTasksAlone() {
        askToArchive()
        composeRule.onNodeWithTag("archive-tasks-cancel").performScrollTo().pressInSheet()
        composeRule.onNodeWithTag("archive-tasks").assertDoesNotExist()
        assertEquals(emptyList<String>(), bodies.toList())
        assertFalse(archived)
    }

    @Test
    fun aLinkToATaskConversationOpensIt() {
        val app = RuntimeEnvironment.getApplication()
        val link = NotificationDeepLinkParser.toSessionUri(sessionId = "s-copy", requiresBiometric = false)
        scenario = ActivityScenario.launch(Intent(Intent.ACTION_VIEW, Uri.parse(link), app, MainActivity::class.java))
        awaitText("PM 대화로 돌아가기")
        composeRule.onNodeWithTag("assigned-work-task").assertIsDisplayed()
    }

    @Test
    fun theLastTaskConversationOpensAgain() {
        DevicePrefs(RuntimeEnvironment.getApplication()).setLastChat("desk", LastChat("p", "s-copy"))
        scenario = ActivityScenario.launch(MainActivity::class.java)
        awaitText("PM 대화로 돌아가기")
        composeRule.onNodeWithTag("assigned-work-task").assertIsDisplayed()
    }

    @Test
    fun taskSessionsStayOutOfTheProjectConversations() {
        launch()
        composeRule.onNodeWithTag("home-project-target-picker").assertTextContains("봄 모집 준비", substring = true)
        composeRule.onNodeWithTag("home-project-target-picker").performClick()
        awaitText("프로젝트 바꾸기")
        composeRule.onNode(isSelectable() and hasText("reading-club")).assertTextContains("현재 프로젝트", substring = true)
        composeRule.onNodeWithText("대화 3개", substring = true).assertDoesNotExist()
    }
}
