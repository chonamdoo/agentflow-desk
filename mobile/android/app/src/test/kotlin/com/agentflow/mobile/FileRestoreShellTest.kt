package com.agentflow.mobile

import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.SemanticsMatcher
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import java.security.Security
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class FileRestoreShellTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val restores = CopyOnWriteArrayList<String>()
    private lateinit var scenario: ActivityScenario<MainActivity>
    private val store by lazy {
        EncryptedHostProfileStore(RuntimeEnvironment.getApplication(), KeystoreTokenCipher(), NetworkModule.provideJson())
    }
    private val session = """{"id":"s-1","projectId":"p-alpha","title":"신청 화면","status":"idle","role":"agent","provider":"someday-cli","updatedAt":"2026-12-01T00:00:00Z"}"""

    private val server = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                if (request.getHeader("Upgrade").equals("websocket", ignoreCase = true)) {
                    return MockResponse().withWebSocketUpgrade(object : WebSocketListener() {})
                }
                return when (request.path.orEmpty().substringBefore('?')) {
                    "/api/snapshot" -> MockResponse().setBody(
                        """{"seq":1,"projects":[{"id":"p-alpha","name":"Alpha"}],"sessions":[$session]}""",
                    )
                    "/api/bots/status" -> MockResponse().setBody("""{"estop":false}""")
                    "/api/sessions/s-1" -> MockResponse().setBody(
                        """{"session":$session,"items":[{"sessionId":"s-1","threadId":"t","turnId":"t1","position":1,
                           "createdAt":"2026-12-01T00:00:00Z","item":{"id":"u1","kind":"user_message","input":{"text":"날짜 넣어 줘"}}}]}""",
                    )
                    "/api/sessions/s-1/checkpoints" -> MockResponse().setBody(
                        """{"checkpoints":[{"index":0,"turnId":null},{"index":1,"turnId":"t1"}]}""",
                    )
                    "/api/sessions/s-1/restore" -> {
                        restores += request.body.readUtf8()
                        MockResponse().setBody("""{"index":0,"restored":["a.kt"],"deleted":[]}""")
                    }
                    else -> MockResponse().setResponseCode(404).setBody("""{"error":{"code":"not_found","message":"missing"}}""")
                }
            }
        }
        start()
    }

    @Before
    fun launch() {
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
        scenario = ActivityScenario.launch(MainActivity::class.java)
    }

    @After
    fun close() {
        scenario.close()
        runBlocking {
            store.saveProfiles(emptyList())
            store.saveToken("desk", null)
        }
        server.shutdown()
        Security.removeProvider(SoftwareAndroidKeyStore.name)
    }

    private fun await(node: SemanticsMatcher) = composeRule.waitUntil(30_000) {
        composeRule.waitForIdle()
        composeRule.onAllNodes(node).fetchSemanticsNodes().isNotEmpty()
    }

    private fun press(text: String) {
        await(hasText(text))
        composeRule.onAllNodesWithText(text).onFirst().performClick()
    }

    private fun pressTag(tag: String) {
        await(hasTestTag(tag))
        composeRule.onNodeWithTag(tag).performClick()
    }

    @Test
    fun theAppRestoresFilesFromAConversationAndShowsTheResult() {
        press("프로젝트")
        press("Alpha")
        press("활성 대화 1개")
        press("신청 화면")
        pressTag("file-restore-open")
        pressTag("file-restore-point-t1")
        pressTag("file-restore-ask")
        pressTag("file-restore-confirm")
        await(hasText("‘날짜 넣어 줘’ 앞으로 되돌렸어요. 파일 1개를 되돌렸어요.", substring = true))
        assertEquals(listOf("""{"turnId":"t1"}"""), restores)
    }
}
