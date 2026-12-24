package com.agentflow.mobile

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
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
class SideChatShellTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val writes = CopyOnWriteArrayList<Pair<String, String>>()
    private val asked = CopyOnWriteArrayList<String>()
    private var scenario: ActivityScenario<MainActivity>? = null

    @Volatile
    private var capability = "available"

    @Volatile
    private var readOnlyProviders = true

    @Volatile
    private var refusal: MockResponse? = null

    @Volatile
    private var questionStatus: String? = null
    private val store by lazy {
        EncryptedHostProfileStore(RuntimeEnvironment.getApplication(), KeystoreTokenCipher(), NetworkModule.provideJson())
    }

    private val main = """{"id":"s-main","projectId":"p-alpha","title":"신청 화면","status":"running","role":"pm","provider":"runner-a","updatedAt":"2026-12-01T00:00:00Z"}"""
    private val side = """{"id":"s-side","projectId":"p-alpha","title":"남은 자리는 어디에서 계산해?","status":"idle","role":"agent",
        "parentSessionId":"s-main","forkedFrom":{"sessionId":"s-main","checkpoint":null,"kind":"side_chat"},"updatedAt":"2026-12-05T00:00:00Z"}"""

    private fun item(turn: Int, kind: String, text: String) =
        """{"sessionId":"s-side","threadId":"t","turnId":"turn-$turn","position":${turn * 2 + if (kind == "user_message") 0 else 1},
           "item":{"id":"$kind-$turn","kind":"$kind","text":"$text"}}"""

    private fun questionItem(status: String) =
        """{"sessionId":"s-side","threadId":"t","turnId":"turn-0","position":90,"item":{"id":"q-1","kind":"user_question",
           "status":"$status","requestId":"r1","questions":[{"id":"q0","question":"어느 날짜를 볼까요?","options":[{"id":"q0_o0","label":"오늘"},{"id":"q0_o1","label":"내일"}]}]}}"""

    private val server = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                if (request.getHeader("Upgrade").equals("websocket", ignoreCase = true)) {
                    return MockResponse().withWebSocketUpgrade(object : WebSocketListener() {})
                }
                val path = request.path.orEmpty().substringBefore('?')
                if (request.method == "POST") writes += path to request.body.readUtf8()
                return when (path) {
                    "/api/snapshot" -> MockResponse().setBody(
                        """{"seq":1,"projects":[{"id":"p-alpha","name":"Alpha"}],
                           "sessions":[${listOfNotNull(main, side.takeIf { asked.isNotEmpty() }).joinToString(",")}],
                           "runner":{"providers":[{"id":"runner-a","capabilities":{"readOnly":$readOnlyProviders}},{"id":"runner-b","capabilities":{"readOnly":false}}]},
                           "capabilities":{"schema":1,"items":{"sessions.side_chat":{"state":"$capability"}}}}""",
                    )
                    "/api/bots/status" -> MockResponse().setBody("""{"estop":false}""")
                    "/api/sessions/s-main" -> MockResponse().setBody(
                        """{"session":$main,"items":[{"sessionId":"s-main","threadId":"t","turnId":"turn-m","position":1,
                           "item":{"id":"main-answer","kind":"assistant_message","text":"모집 기간을 넣었어요."}}]}""",
                    )
                    "/api/sessions/s-main/side-chat" -> refusal ?: run {
                        asked += "남은 자리는 어디에서 계산해?"
                        MockResponse().setResponseCode(201).setBody("""{"sessionId":"s-side","session":$side,"seq":2}""")
                    }
                    "/api/sessions/s-side/messages" -> {
                        asked += "마감일이 없으면 어떻게 돼?"
                        MockResponse().setResponseCode(202).setBody("""{"status":"accepted"}""")
                    }
                    "/api/sessions/s-side/respond" -> {
                        questionStatus = "completed"
                        MockResponse().setBody("""{"ok":true,"seq":3,"sessionId":"s-side","requestId":"r1","status":"answered"}""")
                    }
                    "/api/sessions/s-side" -> MockResponse().setBody(
                        """{"session":$side,"items":[${
                            asked.flatMapIndexed { turn, text ->
                                listOf(item(turn, "user_message", text), item(turn, "assistant_message", "답 ${turn + 1}"))
                            }.plus(listOfNotNull(questionStatus?.let(::questionItem))).joinToString(",")
                        }]}""",
                    )
                    else -> MockResponse().setResponseCode(404).setBody("""{"error":{"code":"not_found","message":"missing"}}""")
                }
            }
        }
        start()
    }

    private fun launch(scope: MobileScope = MobileScope.MOBILE_STANDARD) {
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
        scenario = ActivityScenario.launch(MainActivity::class.java)
        await("신청 화면")
    }

    @Before
    fun installKeyStore() {
        SoftwareAndroidKeyStore.key.set(null)
        Security.addProvider(SoftwareAndroidKeyStore)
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

    private fun await(text: String) = composeRule.waitUntil(30_000) {
        composeRule.waitForIdle()
        composeRule.onAllNodes(hasText(text, substring = true)).fetchSemanticsNodes().isNotEmpty()
    }

    private val sideInput = hasSetTextAction() and hasAnyAncestor(hasTestTag("side-chat-sheet"))
    private val sideSend = hasTestTag("composer-primary-action") and hasAnyAncestor(hasTestTag("side-chat-sheet"))

    private fun openTools() {
        composeRule.onNodeWithTag("composer-plus-button").performClick()
        composeRule.waitForIdle()
    }

    private fun openSideChat() {
        openTools()
        composeRule.onNodeWithTag("composer-side-chat-option").pressInSheet()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("side-chat-sheet").assertIsDisplayed()
    }

    private fun ask(text: String) {
        composeRule.onNode(sideInput).performTextInput(text)
        composeRule.onNode(sideSend).pressInSheet()
    }

    private fun SemanticsNodeInteraction.pressInSheet() {
        assertIsDisplayed().assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
    }

    @Test
    fun aSideQuestionIsAskedAndFollowedUpWithoutTouchingTheRunningConversation() {
        launch()
        openSideChat()
        composeRule.onNode(sideSend).assertIsNotEnabled()
        ask("남은 자리는 어디에서 계산해?")
        await("답 1")
        ask("마감일이 없으면 어떻게 돼?")
        await("답 2")
        assertEquals(
            listOf("/api/sessions/s-main/side-chat", "/api/sessions/s-side/messages"),
            writes.map { it.first }.filter { it.startsWith("/api/sessions/") },
        )
        assertTrue("""{"question":"남은 자리는 어디에서 계산해?"}""" == writes.first { it.first.endsWith("/side-chat") }.second)
        composeRule.onNodeWithTag("side-chat-close").pressInSheet()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("side-chat-sheet").assertDoesNotExist()
        openSideChat()
        composeRule.onNodeWithText("답 2").assertIsDisplayed()
        composeRule.onNodeWithTag("side-chat-new").pressInSheet()
        composeRule.waitUntil(30_000) {
            composeRule.waitForIdle()
            composeRule.onAllNodes(hasTestTag("side-chat-past-s-side")).fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithTag("side-chat-past-s-side").pressInSheet()
        await("답 1")
    }

    @Test
    fun aQuestionAskedBackInASideChatIsAnsweredOnThisPhone() {
        questionStatus = "in_progress"
        launch()
        openSideChat()
        ask("남은 자리는 어디에서 계산해?")
        await("어느 날짜를 볼까요?")
        composeRule.onNodeWithTag("session-question-option-r1-q0_o1").performScrollTo().pressInSheet()
        composeRule.onNodeWithTag("session-question-submit-r1").performScrollTo().pressInSheet()
        composeRule.waitUntil(30_000) { questionStatus == "completed" }
        val (path, body) = writes.last { it.first.startsWith("/api/sessions/") }
        assertEquals("/api/sessions/s-side/respond", path)
        assertTrue(body, "q0_o1" in body)
    }

    @Test
    fun aSideQuestionIsListedButTheAppStillOpensTheConversation() {
        asked += "남은 자리는 어디에서 계산해?"
        launch()
        composeRule.onNodeWithTag("home-project-target-picker").assertTextContains("신청 화면", substring = true)
        composeRule.onNodeWithTag("home-drawer-button").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("최근 대화").performClick()
        composeRule.waitForIdle()
        composeRule.onNode(hasText("남은 자리는 어디에서 계산해?", substring = true)).assertExists()
    }

    @Test
    fun anAnswerMenuOpensTheSideQuestionAndKeepsTheDraft() {
        launch()
        await("모집 기간을 넣었어요.")
        composeRule.onNodeWithContentDescription("더 보기").performClick()
        composeRule.onNodeWithText("이 답변으로 이어 묻기").performClick()
        composeRule.waitForIdle()
        composeRule.onNode(hasSetTextAction()).assertTextContains("> 모집 기간을 넣었어요.", substring = true)
        composeRule.onNodeWithContentDescription("더 보기").performClick()
        composeRule.onNodeWithText("하던 일은 두고 잠깐 물어보기").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("side-chat-sheet").assertIsDisplayed()
        composeRule.onNodeWithTag("side-chat-close").pressInSheet()
        composeRule.waitForIdle()
        composeRule.onNode(hasSetTextAction()).assertTextContains("> 모집 기간을 넣었어요.", substring = true)
        assertTrue(writes.none { it.first.startsWith("/api/sessions/") })
    }

    @Test
    fun aViewOnlyPhoneSeesTheSideQuestionEntryLockedWithTheReason() {
        launch(MobileScope.MOBILE_READONLY)
        await("모집 기간을 넣었어요.")
        composeRule.onNodeWithContentDescription("더 보기").performClick()
        composeRule.onNodeWithText("하던 일은 두고 잠깐 물어보기")
            .assertIsNotEnabled()
            .assertTextContains("보기만 권한에서는 메시지를 보낼 수 없습니다.")
        assertTrue(writes.none { it.first.startsWith("/api/sessions/") })
    }

    @Test
    fun aRefusedQuestionStaysInTheInputWithTheReason() {
        refusal = MockResponse().setResponseCode(409).setBody("""{"error":{"code":"session_archived","message":"Cannot start a side chat on an archived session"}}""")
        launch()
        openSideChat()
        ask("남은 자리는 어디에서 계산해?")
        await("보관한 대화에서는 할 수 없습니다.")
        composeRule.onNode(sideInput).assertTextContains("남은 자리는 어디에서 계산해?")
    }

    @Test
    fun theEntryExplainsWhyThisConversationCannotTakeASideQuestion() {
        readOnlyProviders = false
        launch()
        openTools()
        composeRule.onNodeWithTag("composer-side-chat-option").assertIsNotEnabled()
        composeRule.onNodeWithText("읽기만 하게 할 수 없어서", substring = true).assertIsDisplayed()
        assertTrue(writes.none { it.first.startsWith("/api/sessions/") })
    }

    @Test
    fun theEntryExplainsAServerThatCannotTakeASideQuestion() {
        capability = "not_built"
        launch()
        openTools()
        composeRule.onNodeWithTag("composer-side-chat-option").assertIsNotEnabled()
        composeRule.onNodeWithText("지원하지 않아요", substring = true).assertIsDisplayed()
    }
}
