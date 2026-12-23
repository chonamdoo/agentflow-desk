package com.agentflow.mobile

import android.os.Looper
import android.speech.tts.TextToSpeech
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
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
import java.time.Duration
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowTextToSpeech

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ChatStartShellTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val requests = CopyOnWriteArrayList<String>()
    @Volatile private var refusal: Pair<Int, String>? = null
    private var scenario: ActivityScenario<MainActivity>? = null
    private val prefs get() = DevicePrefs(RuntimeEnvironment.getApplication())
    private val store by lazy {
        EncryptedHostProfileStore(RuntimeEnvironment.getApplication(), KeystoreTokenCipher(), NetworkModule.provideJson())
    }

    @Volatile
    private var openTurn: String? = null

    private fun turn(status: String, vararg texts: Pair<String, String>): String {
        val items = texts.mapIndexed { index, (kind, text) ->
            """{"sessionId":"s-old","turnId":"t","position":$index,"item":{"id":"i$index","kind":"$kind","text":"$text","input":{"text":"$text"}}}"""
        }
        val opened = sessions.first().replace("\"status\":\"idle\"", "\"status\":\"$status\"")
        return """{"session":$opened,"items":[${items.joinToString(",")}]}"""
    }

    private fun session(id: String, project: String, title: String, updatedAt: String) =
        """{"id":"$id","projectId":"$project","title":"$title","status":"idle","role":"agent","updatedAt":"$updatedAt"}"""

    private val sessions = listOf(
        session("s-old", "p-alpha", "Alpha 첫 대화", "2026-12-01T00:00:00Z"),
        session("s-new", "p-alpha", "Alpha 최근 대화", "2026-12-02T00:00:00Z"),
        session("s-beta", "p-beta", "Beta 최신 대화", "2026-12-03T00:00:00Z"),
    )

    private val server = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                if (request.getHeader("Upgrade").equals("websocket", ignoreCase = true)) {
                    return MockResponse().withWebSocketUpgrade(object : WebSocketListener() {})
                }
                val path = request.path.orEmpty().substringBefore('?')
                requests += "${request.method} $path"
                val detail = sessions.firstOrNull { path == "/api/sessions/" + it.substringAfter("\"id\":\"").substringBefore('"') }
                return when {
                    path == "/api/snapshot" -> MockResponse().setBody(
                        """{"seq":1,"projects":[{"id":"p-alpha","name":"Alpha"},{"id":"p-beta","name":"Beta"},{"id":"p-empty","name":"Gamma"}],
                           "sessions":[${sessions.joinToString(",")}]}""",
                    )
                    path == "/api/bots/status" -> MockResponse().setBody("""{"estop":false}""")
                    path == "/api/orchestration/home/project-request" -> MockResponse().setBody(
                        """{"kind":"delivered","bindingId":"b-1","homeMessageId":"m-1","projectId":"p-empty","sessionId":"s-old"}""",
                    )
                    detail != null && refusal != null -> MockResponse().setResponseCode(refusal!!.first)
                        .setBody("""{"error":{"code":"${refusal!!.second}","message":"denied"}}""")
                    path == "/api/sessions/s-old" && openTurn != null -> MockResponse().setBody(openTurn.orEmpty())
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

    private fun launch(last: LastChat? = null) {
        last?.let { prefs.setLastChat("desk", it) }
        scenario = ActivityScenario.launch(MainActivity::class.java)
    }

    private fun awaitChat(project: String, subtitle: String) {
        composeRule.waitUntil(30_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodes(hasText(project) and hasText(subtitle)).fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNode(isSelectable() and hasText("대화")).assertIsDisplayed().assertIsSelected()
    }

    private fun tab(label: String) = composeRule.onNode(isSelectable() and hasText(label)).performClick()

    private fun switchTo(project: String) {
        composeRule.onNodeWithTag("home-project-target-picker").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("프로젝트 바꾸기").assertIsDisplayed()
        composeRule.onNode(hasText(project) and hasText("대화", substring = true) and isSelectable()).performClick()
    }

    @Test
    fun theAppOpensTheSavedConversationAndTheTabReturnsToIt() {
        launch(LastChat("p-alpha", "s-old"))
        awaitChat("Alpha", "Alpha 첫 대화")
        composeRule.onNodeWithContentDescription("뒤로").assertDoesNotExist()
        tab("확인")
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-project-target-picker").assertDoesNotExist()
        tab("대화")
        awaitChat("Alpha", "Alpha 첫 대화")
        scenario?.recreate()
        awaitChat("Alpha", "Alpha 첫 대화")
    }

    private fun spoken(): String? {
        val engine = ShadowTextToSpeech.getLastTextToSpeechInstance()
        shadowOf(engine).onInitListener.onInit(TextToSpeech.SUCCESS)
        return shadowOf(engine).lastSpokenText
    }

    private fun reload(turn: String) {
        openTurn = turn
        val before = requests.count { it == "GET /api/sessions/s-old" }
        composeRule.waitUntil(30_000) {
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(6))
            composeRule.waitForIdle()
            requests.count { it == "GET /api/sessions/s-old" } > before
        }
    }

    private val asked = "user_message" to "어제 회의 정리해 줘"
    private val earlier = "assistant_message" to "먼저 받은 답이에요."

    @Test
    fun aFinishedAnswerIsReadOnceAndEarlierAnswersStaySilent() {
        prefs.setReadAloud(true)
        openTurn = turn("idle", asked, earlier)
        launch(LastChat("p-alpha", "s-old"))
        awaitChat("Alpha", "Alpha 첫 대화")
        assertNull(spoken())

        reload(turn("running", asked, earlier, asked))
        assertNull(spoken())
        reload(turn("idle", asked, earlier, asked, "assistant_message" to "**회의**를 정리했어요."))
        composeRule.waitUntil(30_000) {
            composeRule.waitForIdle()
            spoken() == "회의를 정리했어요."
        }
    }

    @Test
    fun nothingIsReadWhenReadingAloudIsOff() {
        prefs.setReadAloud(false)
        openTurn = turn("running", asked)
        launch(LastChat("p-alpha", "s-old"))
        awaitChat("Alpha", "Alpha 첫 대화")
        assertNull(spoken())
        reload(turn("idle", asked, "assistant_message" to "정리했어요."))
        composeRule.waitUntil(30_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodes(hasText("정리했어요.", substring = true)).fetchSemanticsNodes().isNotEmpty()
        }
        assertNull(spoken())
    }

    private fun awaitUnavailable() {
        composeRule.waitUntil(30_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodes(hasText("이 휴대폰에서 볼 수 없거나 없어진 대화예요.", substring = true)).fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNode(hasSetTextAction()).assertIsDisplayed()
    }

    @Test
    fun aHiddenProjectLooksTheSameAsADeletedConversation() {
        refusal = 403 to "project_forbidden"
        launch(LastChat("p-alpha", "s-old"))
        awaitUnavailable()
    }

    @Test
    fun aDeletedConversationCanBeCheckedAgain() {
        refusal = 404 to "session_not_found"
        launch(LastChat("p-alpha", "s-old"))
        awaitUnavailable()
        refusal = null
        composeRule.onNodeWithText("다시 확인").performClick()
        composeRule.waitUntil(30_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("conversation-unavailable").fetchSemanticsNodes().isEmpty()
        }
        awaitChat("Alpha", "Alpha 첫 대화")
    }

    @Test
    fun aRevokedPhoneIsAskedToReconnect() {
        refusal = 403 to "token_revoked"
        launch(LastChat("p-alpha", "s-old"))
        composeRule.waitUntil(30_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodes(hasText("기기를 다시 연결해 주세요", substring = true)).fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithTag("conversation-unavailable").assertDoesNotExist()
    }

    @Test
    fun theFirstLaunchOpensTheNewestConversationAndRemembersIt() {
        launch()
        awaitChat("Beta", "Beta 최신 대화")
        composeRule.waitUntil(10_000) { prefs.lastChat("desk") == LastChat("p-beta", "s-beta") }
    }

    @Test
    fun theTitleSwitchesProjectsAndAnEmptyProjectStartsANewConversation() {
        launch(LastChat("p-beta", "s-beta"))
        awaitChat("Beta", "Beta 최신 대화")
        switchTo("Alpha")
        awaitChat("Alpha", "Alpha 최근 대화")
        switchTo("Gamma")
        awaitChat("Gamma", "새 대화")
        assertEquals(LastChat("p-empty", null), prefs.lastChat("desk"))
        tab("프로젝트")
        composeRule.waitForIdle()
        tab("대화")
        awaitChat("Gamma", "새 대화")
        composeRule.onNode(hasSetTextAction()).performTextInput("정리해 줘")
        composeRule.onNodeWithTag("composer-primary-action").performClick()
        awaitChat("Alpha", "Alpha 첫 대화")
        assertTrue("POST /api/orchestration/home/project-request" in requests)
    }
}
