package com.agentflow.mobile

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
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
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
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

    @Volatile private var listProviders = false
    @Volatile private var earlierArchived = 0
    @Volatile private var restoreGate: CountDownLatch? = null
    private val providers = listOf("claude", "codex", "agy", "local-llm")
    private val restoredIds = CopyOnWriteArrayList<String>()

    private fun archivedBy(provider: String, at: String? = "\"2026-12-23T00:00:00Z\"") =
        """{"id":"s-$provider","projectId":"p","title":"$provider 기록","status":"${if (at == null) "idle" else "archived"}",
            "role":"pm","provider":"$provider","archivedAt":$at,"updatedAt":"2026-12-02T00:00:00Z"}"""

    private fun providerAnswer(path: String): MockResponse? {
        val provider = providers.firstOrNull { path == "/api/sessions/s-$it" || path == "/api/sessions/s-$it/unarchive" }
            ?: return null
        if (path.endsWith("/unarchive")) {
            restoredIds += "s-$provider"
            return MockResponse().setBody("""{"session":${archivedBy(provider, at = null)}}""")
        }
        return MockResponse().setBody(
            """{"session":${archivedBy(provider)},"items":[{"sessionId":"s-$provider","threadId":"t","turnId":"turn-1","position":1,
               "item":{"id":"answer","kind":"assistant_message","text":"$provider 답이에요."}}]}""",
        )
    }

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
                providerAnswer(path)?.let { return it }
                return when (path) {
                    "/api/snapshot" -> MockResponse().setBody(
                        """{"seq":1,"projects":[{"id":"p","name":"reading-club"},{"id":"q","name":"choir-notes"}],"sessions":[${if (archived) "" else conversation}],"inbox":[]}""",
                    )
                    "/api/bots/status" -> MockResponse().setBody("""{"estop":false}""")
                    "/api/sessions/s-pm/unarchive" -> restoreRefusal?.let {
                        MockResponse().setResponseCode(409).setBody("""{"error":{"code":"$it","message":"server says $it"}}""")
                    } ?: run {
                        restoreGate?.await(30, TimeUnit.SECONDS)
                        archived = false
                        MockResponse().setBody("""{"session":$conversation}""")
                    }
                    "/api/projects/p/sessions/archived" -> {
                        val rows = if (listProviders) {
                            providers.filter { "s-$it" !in restoredIds }.joinToString(",") { archivedBy(it) }
                        } else {
                            val earlier = (1..earlierArchived).map { archivedBy("earlier-$it") }
                            (earlier + listOfNotNull(conversation.takeIf { archived })).joinToString(",")
                        }
                        MockResponse().setBody("""{"sessions":[$rows],"nextCursor":null}""")
                    }
                    "/api/projects/q/sessions/archived" -> MockResponse().setBody("""{"sessions":[],"nextCursor":null}""")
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

    private fun openArchive(scope: MobileScope = MobileScope.MOBILE_STANDARD, first: String = "s-pm") {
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
        showArchiveOf("p")
        awaitShown("archived-open-$first", true)
    }

    private fun showArchiveOf(project: String) {
        awaitShown("project-$project", true)
        composeRule.onNodeWithTag("project-$project")
            .assertIsDisplayed()
            .assertIsEnabled()
            .performSemanticsAction(SemanticsActions.OnClick)
        awaitShown("project-manage-toggle", true)
        composeRule.onNodeWithTag("project-manage-toggle").performScrollTo().performClick()
        composeRule.onNodeWithText("보관함").performScrollTo().performClick()
    }

    private fun awaitShown(tag: String, shown: Boolean) = composeRule.waitUntil(10_000) {
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty() == shown
    }

    private fun back() {
        scenario?.onActivity { it.onBackPressedDispatcher.onBackPressed() }
    }

    @After
    fun close() {
        restoreGate?.countDown()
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
    @Config(qualifiers = "w360dp-h800dp-xhdpi")
    fun aRefusalFarDownALongArchiveStillBringsTheReasonIntoView() {
        earlierArchived = 11
        restoreRefusal = "worktree_identity_mismatch"
        openArchive()
        composeRule.onNodeWithTag("archived-restore-s-pm").performScrollTo().performClick()
        awaitText("작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요.")
        composeRule.onNode(hasText("작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요.", substring = true)).assertIsDisplayed()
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
        awaitText("처리하지 못했습니다 (worktree_retiring)")
        composeRule.onNodeWithTag("archived-open-s-pm").assertExists()
        restoreRefusal = null
        composeRule.onNodeWithTag("archived-restore-s-pm").performScrollTo().performClick()
        awaitText("봄 모집 준비 대화를 되돌렸어요. 대화 목록에서 열 수 있어요.")
        awaitText("보관된 대화가 없습니다")
        composeRule.onNodeWithTag("archived-open-s-pm").assertDoesNotExist()
        assertEquals(3, requests.count { it == "POST /api/sessions/s-pm/unarchive" })
    }

    @Test
    fun archivedConversationsOfEveryProviderOpenForReadingAndRestore() {
        listProviders = true
        openArchive(first = "s-claude")
        providers.forEach { provider ->
            composeRule.onNodeWithTag("archived-open-s-$provider").performScrollTo().performClick()
            awaitText("$provider 답이에요.")
            composeRule.onNodeWithText("보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요.").assertIsDisplayed()
            composeRule.onNodeWithTag("composer-input").assertDoesNotExist()
            back()
            awaitShown("archived-restore-s-$provider", true)
            composeRule.onNodeWithTag("archived-restore-s-$provider").performScrollTo().performClick()
            awaitShown("archived-open-s-$provider", false)
        }
        assertEquals(providers.map { "s-$it" }, restoredIds.toList())
    }

    @Test
    fun aRestoreThatAnswersAfterLeavingTheProjectSaysNothingThere() {
        val gate = CountDownLatch(1)
        restoreGate = gate
        openArchive()
        composeRule.onNodeWithTag("archived-restore-s-pm").performScrollTo().performClick()
        composeRule.waitUntil(10_000) { "POST /api/sessions/s-pm/unarchive" in requests }
        back()
        showArchiveOf("q")
        awaitText("보관된 대화가 없습니다")
        fun listed() = requests.count { it == "GET /api/projects/q/sessions/archived" }
        val before = listed()
        gate.countDown()
        composeRule.waitUntil(30_000) {
            composeRule.waitForIdle()
            listed() > before
        }
        composeRule.onNodeWithText("대화를 되돌렸어요.", substring = true).assertDoesNotExist()
    }

    @Test
    fun aReadonlyPhoneCanOnlyReadAnArchivedConversation() {
        openArchive(MobileScope.MOBILE_READONLY)
        composeRule.onNodeWithTag("archived-open-s-pm").assertExists()
        composeRule.onNodeWithTag("archived-restore-s-pm").assertIsNotEnabled()
        composeRule.onNodeWithText("보관을 해제하려면 승인·검토 권한으로 다시 연결해 주세요.", substring = true).assertExists()
    }
}
