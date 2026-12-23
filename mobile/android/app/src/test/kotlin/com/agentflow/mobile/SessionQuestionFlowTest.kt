package com.agentflow.mobile

import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionQuestionOption
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.repository.SessionParityRepositoryImpl
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionQuestionCard
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SessionQuestionFlowTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val server = MockWebServer()
    private val answers = CopyOnWriteArrayList<String>()
    private val replies = ArrayDeque<MockResponse>()
    private var refreshes = 0
    private var darkTheme by mutableStateOf(false)
    private var scope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
    private var offline by mutableStateOf(false)
    private var archived by mutableStateOf(false)
    private var questionStatus by mutableStateOf("in_progress")
    private lateinit var vm: SessionParityViewModel

    private val longLabel = "운영 서버에 바로 배포하고 실패하면 이전 버전으로 되돌리기 ".repeat(5).trim()
    private val accepted = """{"ok":true,"seq":1,"sessionId":"s1","requestId":"r1","status":"answered"}"""

    @Before
    fun setUp() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse = when (request.path) {
                "/api/sessions/s1/respond" -> {
                    answers += request.body.readUtf8()
                    synchronized(replies) { replies.removeFirst() }
                }
                else -> MockResponse().setBody("""{"approvals":[]}""")
            }
        }
        server.start()
    }

    @After
    fun tearDown() {
        server.shutdown()
    }

    private fun show(hostScope: String = MobileScope.MOBILE_STANDARD.wire, status: String = "in_progress", allowFreeText: Boolean = false) {
        val host = HostProfile(
            id = "h1",
            displayName = "desk",
            baseUrl = server.url("/").toString().trimEnd('/'),
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = hostScope,
            isActive = true,
        )
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs) }
        val json = NetworkModule.provideJson()
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideRetrofit(client, json).create(BotParityApi::class.java)
        vm = SessionParityViewModel(
            SessionParityRepositoryImpl(InMemoryHostRepository(listOf(host)), registry, api, SessionExpiry(), json),
        )
        vm.bind(host, "s1")
        questionStatus = status
        fun messages(status: String) = DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(items = listOf(SessionItemDto(sessionId = "s1", turnId = "t1", item = item(status, allowFreeText)))),
            "s1",
        ).messages
        composeRule.setContent {
            val parity by vm.state.collectAsState()
            AgentFlowTheme(darkTheme = darkTheme) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s1",
                        session = ProjectSessionSummary(
                            sessionId = "s1",
                            projectId = "p1",
                            title = "배포",
                            status = if (archived) "archived" else "running",
                            provider = "unseen-provider",
                            model = "unseen-model-1",
                        ),
                        messages = remember(questionStatus) { messages(questionStatus) },
                    ),
                    scope = scope,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    isOffline = offline,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    parityState = parity,
                    onAnswerQuestion = { requestId, values -> vm.answerQuestion(requestId, values) { refreshes += 1 } },
                )
            }
        }
    }

    private fun item(status: String, allowFreeText: Boolean) = Json.parseToJsonElement(
        """{"id":"i1","kind":"user_question","status":"$status","requestId":"r1","questions":[
            {"id":"q0","question":"어디에 배포할까요?","multiSelect":false,"allowFreeText":$allowFreeText,
             "options":[{"id":"q0_o0","label":"개발"},{"id":"q0_o1","label":"$longLabel"}]}]}""",
    )

    private fun reply(response: MockResponse) = synchronized(replies) { replies.addLast(response) }

    private fun option(id: String) = composeRule.onNodeWithTag("session-question-option-r1-$id")

    private fun submit() = composeRule.onNodeWithTag("session-question-submit-r1")

    private fun awaitText(text: String) = composeRule.waitUntil(10_000) {
        composeRule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    @Test
    fun choosingAnOptionPostsItsIdOnceAndRefreshesTheSession() {
        reply(MockResponse().setBody(accepted).setBodyDelay(300, TimeUnit.MILLISECONDS))
        show()
        composeRule.onNodeWithText("unseen-provider").assertIsDisplayed()
        composeRule.onAllNodesWithText("unseen-model-1").onFirst().assertIsDisplayed()
        listOf(true, false).forEach { dark ->
            darkTheme = dark
            composeRule.waitForIdle()
            composeRule.onNodeWithText(longLabel).performScrollTo().assertIsDisplayed()
        }
        submit().assertIsNotEnabled()
        option("q0_o1").performScrollTo().performClick()
        option("q0_o1").assertIsSelected()
        submit().performScrollTo().assertIsEnabled().performClick()
        composeRule.runOnIdle { vm.answerQuestion("r1", mapOf("q0" to listOf("q0_o1"))) { refreshes += 1 } }
        awaitText("답변을 보냈습니다")
        assertEquals(
            listOf("""{"requestId":"r1","response":{"kind":"answer","answers":{"q0":["q0_o1"]}}}"""),
            answers.toList(),
        )
        assertEquals(1, refreshes)
        composeRule.onAllNodesWithTag("session-question-submit-r1").assertCountEquals(0)
    }

    @Test
    fun refusedAndBrokenRequestsKeepTheDraftAndCanBeSentAgain() {
        reply(MockResponse().setResponseCode(403).setBody("""{"error":{"code":"project_forbidden","message":"이 프로젝트에 답할 권한이 없습니다"}}"""))
        reply(MockResponse().setBody(accepted).setSocketPolicy(SocketPolicy.DISCONNECT_DURING_RESPONSE_BODY))
        reply(MockResponse().setBody(accepted))
        show(allowFreeText = true)
        composeRule.onNodeWithTag("session-question-text-r1-q0").performScrollTo().performTextInput("스테이징")
        submit().performScrollTo().performClick()
        awaitText("이 프로젝트에 답할 권한이 없습니다")
        assertEquals(0, refreshes)
        composeRule.onNodeWithText("답변 다시 보내기").performScrollTo().performClick()
        awaitText("연결이 끊겼습니다")
        composeRule.onNodeWithText("답변 다시 보내기").performScrollTo().performClick()
        awaitText("답변을 보냈습니다")
        assertEquals(3, answers.size)
        assertEquals(setOf("""{"requestId":"r1","response":{"kind":"answer","answers":{"q0":["스테이징"]}}}"""), answers.toSet())
        assertEquals(1, refreshes)
    }

    @Test
    fun aQuestionSettledElsewhereShowsTheServerReasonAndReloads() {
        reply(MockResponse().setResponseCode(409).setBody("""{"error":{"code":"request_already_settled","message":"이미 처리된 질문입니다"}}"""))
        show()
        option("q0_o0").performScrollTo().performClick()
        submit().performScrollTo().performClick()
        awaitText("이미 처리된 질문입니다")
        assertEquals(1, refreshes)
    }

    @Test
    fun readonlyOfflineAndArchivedSessionsCannotAnswer() {
        show(hostScope = MobileScope.MOBILE_READONLY.wire)
        option("q0_o0").performScrollTo().performClick()
        submit().performScrollTo().assertIsEnabled()

        scope = MobileScope.MOBILE_READONLY.wire
        composeRule.onNode(hasTestTag("session-question-submit-r1")).assertIsNotEnabled()
        option("q0_o0").assertIsNotEnabled()
        scope = MobileScope.MOBILE_STANDARD.wire
        offline = true
        composeRule.onNode(hasTestTag("session-question-submit-r1")).assertIsNotEnabled()
        offline = false
        archived = true
        composeRule.onNode(hasTestTag("session-question-submit-r1")).assertIsNotEnabled()
        composeRule.onNode(hasText("보관된 대화에서는 답할 수 없습니다.")).assertExists()

        composeRule.runOnIdle { vm.answerQuestion("r1", mapOf("q0" to listOf("q0_o0"))) { refreshes += 1 } }
        composeRule.waitForIdle()
        assertEquals(0, answers.size)
        assertEquals(0, refreshes)
        assertEquals(emptyMap<String, String>(), vm.state.value.questionErrors)
    }

    @Test
    fun expiredQuestionHasNoInput() {
        show(status = "cancelled")
        composeRule.onNodeWithText("답변 없이 끝난 질문입니다.").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithTag("session-question-submit-r1").assertCountEquals(0)
    }

    @Test
    fun anEnglishServerErrorIsShownInKoreanAndStaysAfterTheQuestionEnds() {
        reply(MockResponse().setResponseCode(404).setBody("""{"error":{"code":"request_not_found","message":"No pending request"}}"""))
        reply(MockResponse().setResponseCode(422).setBody("""{"error":{"code":"brand_new_code","message":"Brand new failure"}}"""))
        show()
        option("q0_o0").performScrollTo().performClick()
        submit().performScrollTo().performClick()
        val reason = "이 질문을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요."
        awaitText(reason)
        questionStatus = "cancelled"
        composeRule.waitForIdle()
        composeRule.onNodeWithText("답변 없이 끝난 질문입니다.").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText(reason).performScrollTo().assertIsDisplayed()

        questionStatus = "in_progress"
        composeRule.waitForIdle()
        option("q0_o0").performScrollTo().performClick()
        submit().performScrollTo().performClick()
        awaitText("처리하지 못했습니다 (brand_new_code)")
        composeRule.onAllNodesWithText("Brand new failure", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("No pending request", substring = true).assertCountEquals(0)
    }

    @Test
    fun theDisabledSubmitSaysWhatIsMissingUntilAnAnswerIsChosen() {
        show(allowFreeText = true)
        composeRule.onNodeWithTag("session-question-incomplete-r1").performScrollTo().assertIsDisplayed()
        submit().assertIsNotEnabled()
        option("q0_o0").performScrollTo().performClick()
        composeRule.onAllNodesWithTag("session-question-incomplete-r1").assertCountEquals(0)
        submit().assertIsEnabled()
    }

    @Test
    fun typingAnAnswerKeepsTheSubmitButtonInsideTheSpaceAboveTheKeyboard() {
        val question = SessionUserQuestion(
            requestId = "r1",
            status = "in_progress",
            questions = persistentListOf(
                SessionQuestion(
                    id = "q0",
                    question = "어디에 배포할까요?",
                    options = (0..5).map { SessionQuestionOption("q0_o$it", "선택지 $it") }.toImmutableList(),
                    allowFreeText = true,
                ),
            ),
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                LazyColumn(Modifier.width(360.dp).height(320.dp).testTag("above-keyboard")) {
                    item {
                        SessionQuestionCard(
                            userQuestion = question,
                            disabledReason = null,
                            isSending = false,
                            isSent = false,
                            errorMessage = null,
                            onAnswer = {},
                        )
                    }
                }
            }
        }
        composeRule.onNodeWithTag("session-question-text-r1-q0").performScrollTo().performTextInput("스테이징\n그다음 운영\n마지막 확인\n끝")
        composeRule.waitForIdle()
        val viewport = composeRule.onNodeWithTag("above-keyboard").fetchSemanticsNode().boundsInRoot
        val button = submit().assertIsEnabled().fetchSemanticsNode()
        assertEquals(button.size.height.toFloat(), button.boundsInRoot.height, 1f)
        assertTrue(button.boundsInRoot.bottom <= viewport.bottom)
        composeRule.onNodeWithTag("session-question-text-r1-q0").assertIsDisplayed()
    }
}
