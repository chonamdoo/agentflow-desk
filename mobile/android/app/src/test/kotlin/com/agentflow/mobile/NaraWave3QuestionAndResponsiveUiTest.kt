package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDock
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDockState
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.A2UiExpressQuestionParser
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.shellUiState
import com.agentflow.mobile.ui.ShellScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w390dp-h844dp-xhdpi")
class NaraWave3QuestionAndResponsiveUiTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun flatA2UiExpressQuestionBlockDocksAboveComposerAndSubmitsFormattedReply() {
        val itemJson = Json.parseToJsonElement(
            """
            {
              "genuiBlocks": [
                {
                  "fenceIndex": 0,
                  "blockId": "expr-b1",
                  "a2ui": {
                    "version": "1.0",
                    "surfaceId": "express-0",
                    "catalogId": "agentflow.a2ui.v1",
                    "root": "root",
                    "components": [
                      {"id": "root", "component": "Card", "child": "c1"},
                      {"id": "c1", "component": "Column", "children": ["title", "order", "when", "send"]},
                      {"id": "title", "component": "Text", "text": "배포 순서", "variant": "h3"},
                      {
                        "id": "order",
                        "component": "ChoicePicker",
                        "label": "어느 앱부터?",
                        "options": [
                          {"id": "web", "label": "웹", "description": "가장 빠름", "recommended": true},
                          {"id": "app", "label": "앱"}
                        ],
                        "value": {"@path": "/order"}
                      },
                      {
                        "id": "when",
                        "component": "ChoicePicker",
                        "label": "언제?",
                        "options": [
                          {"id": "now", "label": "지금"},
                          {"id": "later", "label": "나중에"}
                        ],
                        "value": {"@path": "/when"}
                      },
                      {
                        "id": "send",
                        "component": "Button",
                        "label": "보내기",
                        "action": {"event": {"name": "choice.submit", "context": {"order": {"@path": "/order"}, "when": {"@path": "/when"}}}}
                      }
                    ],
                    "dataModel": {"order": "", "when": ""}
                  }
                }
              ]
            }
            """.trimIndent(),
        ).jsonObject
        val blocks = GenUiActivityMapper.evaluateCoreBlocks("Nara", "m1", itemJson, 1L)
        assertEquals(1, blocks.size)
        var submitted: String? = null
        var darkTheme by mutableStateOf(true)
        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s1",
                        session = ProjectSessionSummary("s1", "p1", "배포", "idle"),
                        messages = persistentListOf(
                            ProjectSessionMessage(
                                messageId = "m1",
                                role = BotChatRole.ASSISTANT,
                                content = "골라 주세요",
                                genuiBlocks = blocks.map { it.result }.toImmutableList(),
                            ),
                        ),
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onChoiceSelected = { submitted = it },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        listOf(true, false).forEach { dark ->
            darkTheme = dark
            compose.waitForIdle()
            compose.onNodeWithText("질문 1 / 2").assertIsDisplayed()
            compose.onNodeWithText("배포 순서").assertIsDisplayed()
            compose.onNodeWithText("추천").assertIsDisplayed()
            compose.onNodeWithText("가장 빠름").assertIsDisplayed()
            compose.onNodeWithText("다음").assertIsDisplayed()
            val rowBounds = compose.onNodeWithTag("nara-question-option-expr-b1-web").getUnclippedBoundsInRoot()
            assertTrue(rowBounds.height >= 44.dp)
            compose.onAllNodesWithText("1", useUnmergedTree = true).assertCountEquals(0)
        }
        compose.onNodeWithTag("nara-question-option-expr-b1-web").performClick()
        compose.onNodeWithTag("nara-question-submit-expr-b1").performClick()
        compose.onNodeWithText("질문 2 / 2").assertIsDisplayed()
        compose.onNodeWithText("보내기").assertIsDisplayed()
        compose.onNodeWithTag("nara-question-option-expr-b1-now").performClick()
        compose.onNodeWithTag("nara-question-submit-expr-b1").performClick()
        assertEquals("배포 순서\n어느 앱부터?: 웹\n언제?: 지금", submitted)
    }

    @Test
    @Config(qualifiers = "w667dp-h375dp-land-xhdpi")
    fun compactLandscapeHidesBottomTabsWhenQuestionDockExpanded() {
        var expanded by mutableStateOf(true)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ShellScreen(
                    state = shellUiState(AppDestination.Home, 0),
                    onAction = {},
                    snackbarHostState = remember { SnackbarHostState() },
                    questionDockExpanded = expanded,
                    navPane = { Text("nav", Modifier.testTag("nav")) },
                    rightPane = { Text("right", Modifier.testTag("right")) },
                ) {
                    val source = A2UiExpressQuestionParser.parseFlatJson(
                        Json.parseToJsonElement(
                            """
                            {
                              "version":"1.0","root":"root",
                              "components":[
                                {"id":"root","component":"Card","child":"c1"},
                                {"id":"c1","component":"Column","children":["title","q","send"]},
                                {"id":"title","component":"Text","text":"숨겨야 할 제목"},
                                {"id":"q","component":"ChoicePicker","label":"선택","options":[
                                  {"id":"a","label":"항목 A"},{"id":"b","label":"항목 B"},{"id":"c","label":"항목 C"},
                                  {"id":"d","label":"항목 D"},{"id":"e","label":"항목 E"}
                                ],"value":{"@path":"/q"}},
                                {"id":"send","component":"Button","label":"보내기","action":{"event":{"name":"choice.submit","context":{}}}}
                              ],"dataModel":{"q":""}
                            }
                            """.trimIndent(),
                        ).jsonObject,
                        sourceKey = "compact-1",
                    )!!
                    var dockState by remember { mutableStateOf(NaraQuestionDockState(source)) }
                    NaraQuestionDock(
                        state = dockState,
                        onStateChange = { dockState = it },
                        onSubmit = {},
                        availableHeight = 375.dp,
                    )
                }
            }
        }
        compose.onAllNodesWithText("대화").assertCountEquals(0)
        compose.onAllNodesWithText("확인").assertCountEquals(0)
        compose.onAllNodesWithText("프로젝트").assertCountEquals(0)
        compose.onAllNodesWithTag("nara-question-title-compact-1").assertCountEquals(0)
        compose.onNodeWithText("보내기").assertIsDisplayed()
        compose.runOnIdle { expanded = false }
        compose.onAllNodesWithText("대화").assertCountEquals(1)
        compose.onAllNodesWithText("확인").assertCountEquals(1)
        compose.onAllNodesWithText("프로젝트").assertCountEquals(1)
    }

    @Test
    @Config(qualifiers = "w1440dp-h900dp-xhdpi")
    fun adaptiveShellTransitionsWideMediumNarrowAndRestoresRightPanel() {
        var width by mutableStateOf(1440.dp)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.size(width = width, height = 900.dp)) {
                    ShellScreen(
                        state = shellUiState(AppDestination.Home, 0),
                        onAction = {},
                        snackbarHostState = remember { SnackbarHostState() },
                        navPane = { Text("nav") },
                        rightPane = { Text("right") },
                    ) {
                        Box(Modifier.fillMaxSize())
                    }
                }
            }
        }
        compose.onNode(hasTestTag("nara-persistent-sidebar")).assertIsDisplayed()
        compose.onNode(hasTestTag("nara-docked-right-panel")).assertIsDisplayed()

        compose.runOnIdle { width = 960.dp }
        compose.onNode(hasTestTag("nara-persistent-sidebar")).assertIsDisplayed()
        compose.onAllNodesWithTag("nara-docked-right-panel").assertCountEquals(0)
        compose.onNode(hasTestTag("nara-right-panel-toggle")).assertIsDisplayed()

        compose.runOnIdle { width = 680.dp }
        compose.onAllNodesWithTag("nara-persistent-sidebar").assertCountEquals(0)
        compose.onNode(hasTestTag("nara-nav-toggle")).assertIsDisplayed()
        compose.onNode(hasTestTag("nara-right-panel-toggle")).assertIsDisplayed()

        compose.runOnIdle { width = 1440.dp }
        compose.onNode(hasTestTag("nara-persistent-sidebar")).assertIsDisplayed()
        compose.onNode(hasTestTag("nara-docked-right-panel")).assertIsDisplayed()
    }

    @Test
    fun sessionParityViewModelSettlesQuestionOn409RequestAlreadySettledAndTurnNotActive() {
        val server = okhttp3.mockwebserver.MockWebServer()
        val responses = ArrayDeque(
            listOf(
                okhttp3.mockwebserver.MockResponse()
                    .setResponseCode(409)
                    .setBody("""{"error":{"code":"request_already_settled","message":"Already settled"}}"""),
                okhttp3.mockwebserver.MockResponse()
                    .setResponseCode(409)
                    .setBody("""{"error":{"code":"turn_not_active","message":"Turn not active"}}"""),
            ),
        )
        server.dispatcher = object : okhttp3.mockwebserver.Dispatcher() {
            override fun dispatch(request: okhttp3.mockwebserver.RecordedRequest) =
                if (request.path == "/api/sessions/s1/respond") responses.removeFirst()
                else okhttp3.mockwebserver.MockResponse().setBody("""{"approvals":[]}""")
        }
        server.start()
        try {
            val host = com.agentflow.mobile.core.model.HostProfile(
                id = "h1",
                displayName = "desk",
                baseUrl = server.url("/").toString().trimEnd('/'),
                transportKind = com.agentflow.mobile.core.model.TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
                isActive = true,
            )
            val registry = com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry().apply {
                update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs)
            }
            val json = com.agentflow.mobile.core.network.di.NetworkModule.provideJson()
            val client = com.agentflow.mobile.core.network.di.NetworkModule.provideOkHttpClient(
                com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor(registry),
            )
            val api = com.agentflow.mobile.core.network.di.NetworkModule.provideRetrofit(client, json)
                .create(com.agentflow.mobile.core.network.api.BotParityApi::class.java)
            val vm = com.agentflow.mobile.viewmodel.SessionParityViewModel(
                com.agentflow.mobile.data.repository.SessionParityRepositoryImpl(
                    InMemoryHostRepository(listOf(host)),
                    registry,
                    api,
                    com.agentflow.mobile.domain.repository.SessionExpiry(),
                    json,
                ),
            )
            vm.bind(host, "s1")
            var settledCallbacks = 0
            vm.answerQuestion("r-settled", mapOf("q0" to listOf("o0"))) { settledCallbacks += 1 }
            vm.answerQuestion("r-turn-ended", mapOf("q0" to listOf("o0"))) { settledCallbacks += 1 }
            val deadline = System.currentTimeMillis() + 10_000
            while (
                ("r-settled" !in vm.state.value.settledRequestIds ||
                    "r-turn-ended" !in vm.state.value.settledRequestIds) &&
                System.currentTimeMillis() < deadline
            ) {
                org.robolectric.shadows.ShadowLooper.idleMainLooper()
                Thread.sleep(20)
            }
            assertEquals(2, settledCallbacks)
            assertTrue("r-settled" in vm.state.value.settledRequestIds)
            assertTrue("r-turn-ended" in vm.state.value.settledRequestIds)
            assertTrue(vm.state.value.questionErrors["r-settled"].orEmpty().contains("이미 처리된 질문"))
            assertTrue(vm.state.value.questionErrors["r-turn-ended"].orEmpty().contains("대화가 이미 끝나"))
        } finally {
            server.shutdown()
        }
    }
}
