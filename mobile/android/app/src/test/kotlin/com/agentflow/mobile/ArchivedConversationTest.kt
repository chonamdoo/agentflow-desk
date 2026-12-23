package com.agentflow.mobile

import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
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
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ArchivedConversationTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val requests = CopyOnWriteArrayList<String>()
    private var scenario: ActivityScenario<MainActivity>? = null

    @Volatile private var archived = true
    @Volatile private var restoreRefusal: String? = null

    private val store by lazy {
        EncryptedHostProfileStore(RuntimeEnvironment.getApplication(), KeystoreTokenCipher(), NetworkModule.provideJson())
    }

    private val conversation
        get() = """{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"${if (archived) "archived" else "idle"}","role":"pm",
            "archivedAt":${if (archived) "\"2026-12-23T00:00:00Z\"" else "null"},"updatedAt":"2026-12-02T00:00:00Z"}"""

    private val server = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                if (request.getHeader("Upgrade").equals("websocket", ignoreCase = true)) {
                    return MockResponse().withWebSocketUpgrade(object : WebSocketListener() {})
                }
                val path = request.path.orEmpty().substringBefore('?')
                requests += "${request.method} $path"
                return when (path) {
                    "/api/snapshot" -> MockResponse().setBody(
                        """{"seq":1,"projects":[{"id":"p","name":"reading-club"}],"sessions":[${if (archived) "" else conversation}],"inbox":[]}""",
                    )
                    "/api/bots/status" -> MockResponse().setBody("""{"estop":false}""")
                    "/api/sessions/s-pm/unarchive" -> restoreRefusal?.let {
                        MockResponse().setResponseCode(409).setBody("""{"error":{"code":"$it","message":"refused"}}""")
                    } ?: run {
                        archived = false
                        MockResponse().setBody("""{"session":$conversation}""")
                    }
                    "/api/projects/p/sessions/archived" ->
                        MockResponse().setBody("""{"sessions":[${if (archived) conversation else ""}],"nextCursor":null}""")
                    "/api/sessions/s-pm" -> MockResponse().setBody(
                        """{"session":$conversation,"items":[{"sessionId":"s-pm","threadId":"t","turnId":"turn-1","position":1,
                           "item":{"id":"answer","kind":"assistant_message","text":"모집은 3월 2일에 시작해요."}}]}""",
                    )
                    else -> MockResponse().setResponseCode(404).setBody("""{"error":{"code":"not_found","message":"missing"}}""")
                }
            }
        }
        start()
    }

    private fun openArchive(scope: MobileScope = MobileScope.MOBILE_STANDARD) {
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
                        scope = scope.wire,
                        isActive = true,
                        pairedAtEpochMs = 1L,
                    ),
                ),
            )
            store.saveToken("desk", "token")
        }
        DevicePrefs(RuntimeEnvironment.getApplication()).setLastChat("desk", LastChat("p", "s-pm"))
        scenario = ActivityScenario.launch(MainActivity::class.java)
        composeRule.waitUntil(30_000) { "GET /api/snapshot" in requests }
        composeRule.onNode(isSelectable() and hasText("프로젝트")).performClick()
        composeRule.waitUntil(10_000) { composeRule.onAllNodesWithTag("project-p").fetchSemanticsNodes().isNotEmpty() }
        composeRule.onNodeWithTag("project-p").performClick()
        composeRule.onNodeWithTag("project-manage-toggle").performScrollTo().performClick()
        composeRule.onNodeWithText("보관함").performScrollTo().performClick()
        composeRule.waitUntil(10_000) { composeRule.onAllNodesWithTag("archived-open-s-pm").fetchSemanticsNodes().isNotEmpty() }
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

    private fun awaitText(text: String) = composeRule.waitUntil(30_000) {
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    @Test
    fun anArchivedConversationOpensForReadingOnly() {
        openArchive()
        composeRule.onNodeWithTag("archived-open-s-pm").performScrollTo().performClick()
        awaitText("모집은 3월 2일에 시작해요.")
        composeRule.onNodeWithText("보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요.").assertIsDisplayed()
        composeRule.onNodeWithTag("composer-input").assertDoesNotExist()
    }

    @Test
    fun anArchivedConversationLeavesTheListOnlyAfterTheServerAccepts() {
        restoreRefusal = "worktree_identity_mismatch"
        openArchive()
        composeRule.onNodeWithTag("archived-restore-s-pm").performScrollTo().performClick()
        awaitText("작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요.")
        composeRule.onNodeWithTag("archived-open-s-pm").assertExists()
        restoreRefusal = "worktree_retiring"
        composeRule.onNodeWithTag("archived-restore-s-pm").performScrollTo().performClick()
        awaitText("항목이 바뀌었습니다. 목록을 새로 고치세요.")
        composeRule.onNodeWithTag("archived-open-s-pm").assertExists()
        restoreRefusal = null
        composeRule.onNodeWithTag("archived-restore-s-pm").performScrollTo().performClick()
        awaitText("봄 모집 준비 대화를 되돌렸어요. 대화 목록에서 열 수 있어요.")
        awaitText("보관된 대화가 없습니다")
        composeRule.onNodeWithTag("archived-open-s-pm").assertDoesNotExist()
        assertEquals(3, requests.count { it == "POST /api/sessions/s-pm/unarchive" })
    }

    @Test
    fun aReadonlyPhoneCanOnlyReadAnArchivedConversation() {
        openArchive(MobileScope.MOBILE_READONLY)
        composeRule.onNodeWithTag("archived-open-s-pm").assertExists()
        composeRule.onNodeWithTag("archived-restore-s-pm").assertIsNotEnabled()
        composeRule.onNodeWithText("보관을 해제하려면 승인·검토 권한으로 다시 연결해 주세요.", substring = true).assertExists()
    }
}
