package com.agentflow.mobile

import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.activity.OnBackPressedDispatcher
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
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.focus.FocusManager
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.click
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.Density
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.compose.runtime.collectAsState
import com.agentflow.mobile.core.designsystem.components.nara.NaraLayoutFoldState
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDock
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDockState
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.A2UiExpressBlockKey
import com.agentflow.mobile.core.model.A2UiExpressQuestionParser
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiSelectOption
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QueuedSessionMessage
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.ToolApprovalRiskLevel
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.navigation.TopLevelTab
import com.agentflow.mobile.navigation.shellUiState
import com.agentflow.mobile.ui.ShellScreen
import com.agentflow.mobile.ui.components.NaraResponsiveNavPane
import com.agentflow.mobile.ui.hostPermissionScope
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionParityUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
        compose.onNodeWithText("답변 보내기").assertIsDisplayed()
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
        compose.onAllNodesWithContentDescription("대화").assertCountEquals(0)
        compose.onAllNodesWithContentDescription("확인").assertCountEquals(0)
        compose.onAllNodesWithContentDescription("프로젝트").assertCountEquals(0)
        compose.onAllNodesWithTag("nara-question-title-compact-1").assertCountEquals(0)
        compose.onNodeWithText("답변 보내기").assertIsDisplayed()
        compose.runOnIdle { expanded = false }
        compose.onAllNodesWithContentDescription("대화").assertCountEquals(1)
        compose.onAllNodesWithContentDescription("확인").assertCountEquals(1)
        compose.onAllNodesWithContentDescription("프로젝트").assertCountEquals(1)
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
        server.dispatcher = object : okhttp3.mockwebserver.Dispatcher() {
            override fun dispatch(request: okhttp3.mockwebserver.RecordedRequest): okhttp3.mockwebserver.MockResponse {
                if (request.path != "/api/sessions/s1/respond") {
                    return okhttp3.mockwebserver.MockResponse().setBody("""{"approvals":[]}""")
                }
                val body = request.body.readUtf8()
                return if (body.contains("r-settled")) {
                    okhttp3.mockwebserver.MockResponse()
                        .setResponseCode(409)
                        .setBody("""{"error":{"code":"request_already_settled","message":"Already settled"}}""")
                } else {
                    okhttp3.mockwebserver.MockResponse()
                        .setResponseCode(409)
                        .setBody("""{"error":{"code":"turn_not_active","message":"Turn not active"}}""")
                }
            }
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

    @Test
    @Config(qualifiers = "w360dp-h320dp-xhdpi")
    fun imeOpenShortViewportKeepsComposerAndSubmitVisibleWithoutClipping() {
        val source = A2UiExpressQuestionParser.parseFlatJson(
            Json.parseToJsonElement(
                """
                {
                  "version":"1.0","root":"root",
                  "components":[
                    {"id":"root","component":"Card","child":"c1"},
                    {"id":"c1","component":"Column","children":["q","send"]},
                    {"id":"q","component":"ChoicePicker","label":"선택하세요","options":[
                      {"id":"a","label":"항목 A"},{"id":"b","label":"항목 B"},{"id":"c","label":"항목 C"},
                      {"id":"d","label":"항목 D"},{"id":"e","label":"항목 E"},{"id":"f","label":"항목 F"}
                    ],"value":{"@path":"/q"}},
                    {"id":"send","component":"Button","label":"보내기","action":{"event":{"name":"choice.submit","context":{}}}}
                  ],"dataModel":{"q":""}
                }
                """.trimIndent(),
            ).jsonObject,
            sourceKey = "ime-1",
            blockId = "ime-1",
        )!!
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                var dockState by remember { mutableStateOf(NaraQuestionDockState(source)) }
                Box(Modifier.size(width = 360.dp, height = 320.dp)) {
                    NaraQuestionDock(
                        state = dockState,
                        onStateChange = { dockState = it },
                        onSubmit = {},
                        availableHeight = 320.dp,
                        errorMessage = "보내지 못했어요. 다시 시도해 주세요.",
                    )
                }
            }
        }
        val composerBounds = compose.onNodeWithTag("nara-question-composer-ime-1").getUnclippedBoundsInRoot()
        val submitBounds = compose.onNodeWithTag("nara-question-submit-ime-1").getUnclippedBoundsInRoot()
        val inputBounds = compose.onNodeWithTag("nara-question-text-ime-1-q").getUnclippedBoundsInRoot()
        assertTrue(composerBounds.bottom <= 320.dp)
        assertTrue(submitBounds.bottom <= 320.dp)
        assertTrue(inputBounds.bottom <= 320.dp)
        assertTrue(composerBounds.height >= 48.dp)
        assertTrue(inputBounds.height >= 48.dp)
        assertTrue(submitBounds.height >= 48.dp)
        compose.onNodeWithTag("nara-question-submit-ime-1").assertIsDisplayed()
        compose.onNodeWithTag("nara-question-text-ime-1-q").assertIsDisplayed()
    }

    @Test
    @Config(qualifiers = "w390dp-h844dp-xhdpi")
    fun questionDockInputTargetOuterPaddingFocusesAndNextPillMatchesApprovedBoundsInLightAndDark() {
        val multiSource = A2UiExpressQuestionParser.parseFlatJson(
            Json.parseToJsonElement(
                """
                {
                  "version":"1.0","root":"root",
                  "components":[
                    {"id":"root","component":"Card","child":"c1"},
                    {"id":"c1","component":"Column","children":["q1","q2","send"]},
                    {"id":"q1","component":"ChoicePicker","label":"첫 질문","options":[{"id":"a1","label":"하나"}],"value":{"@path":"/q1"}},
                    {"id":"q2","component":"ChoicePicker","label":"둘째 질문","options":[{"id":"b1","label":"둘"}],"value":{"@path":"/q2"}},
                    {"id":"send","component":"Button","label":"보내기","action":{"event":{"name":"choice.submit","context":{}}}}
                  ],"dataModel":{"q1":"","q2":""}
                }
                """.trimIndent(),
            ).jsonObject,
            sourceKey = "bounds-1",
            blockId = "bounds-1",
        )!!
        lateinit var focus: FocusManager
        var darkTheme by mutableStateOf(false)
        compose.setContent {
            focus = LocalFocusManager.current
            AgentFlowTheme(darkTheme = darkTheme) {
                var dockState by remember { mutableStateOf(NaraQuestionDockState(multiSource)) }
                Box(Modifier.size(width = 390.dp, height = 844.dp)) {
                    NaraQuestionDock(
                        state = dockState,
                        onStateChange = { dockState = it },
                        onSubmit = {},
                    )
                }
            }
        }
        for (dark in listOf(false, true)) {
            darkTheme = dark
            compose.waitForIdle()
            val composer = compose.onNodeWithTag("nara-question-composer-bounds-1").getUnclippedBoundsInRoot()
            val textField = compose.onNodeWithTag("nara-question-text-bounds-1-q1")
            val inputBounds = textField.getUnclippedBoundsInRoot()
            val submitBounds = compose.onNodeWithTag("nara-question-submit-bounds-1").getUnclippedBoundsInRoot()
            val submitBgBounds = compose.onNodeWithTag("nara-question-submit-bg-bounds-1", useUnmergedTree = true).getUnclippedBoundsInRoot()
            assertTrue("composer height >= 48dp (actual=${composer.height})", composer.height >= 48.dp)
            assertTrue("input height >= 48dp (actual=${inputBounds.height})", inputBounds.height >= 48.dp)
            assertEquals(composer.top.value, inputBounds.top.value, 0.5f)
            assertEquals(composer.bottom.value, inputBounds.bottom.value, 0.5f)
            assertTrue("submit touch height >= 48dp (actual=${submitBounds.height})", submitBounds.height >= 48.dp)
            assertTrue("submit touch width >= 84dp (actual=${submitBounds.width})", submitBounds.width >= 84.dp)
            assertEquals(80f, submitBgBounds.width.value, 0.5f)
            assertEquals(40f, submitBgBounds.height.value, 0.5f)
            compose.runOnIdle { focus.clearFocus(force = true) }
            textField.assertIsNotFocused()
            textField.performTouchInput { click(Offset(width / 2f, 4f)) }
            compose.waitForIdle()
            textField.assertIsFocused()
            compose.onNodeWithTag("nara-question-option-bounds-1-a1").performClick()
            compose.waitForIdle()
            compose.runOnIdle { focus.clearFocus(force = true) }
            textField.assertIsNotFocused()
            textField.performTouchInput { click(Offset(4f, height / 2f)) }
            compose.waitForIdle()
            textField.assertIsFocused()
        }
    }

    @Test
    @Config(qualifiers = "w568dp-h320dp-land-xhdpi")
    fun largeFontQuestionDockKeepsOptionsInputAndFooterUnclippedInCompactLandscape() {
        val multiSource = A2UiExpressQuestionParser.parseFlatJson(
            Json.parseToJsonElement(
                """
                {
                  "version":"1.0","root":"root",
                  "components":[
                    {"id":"root","component":"Card","child":"c1"},
                    {"id":"c1","component":"Column","children":["q1","q2","send"]},
                    {"id":"q1","component":"ChoicePicker","label":"낮은 가로 선택","options":[
                      {"id":"a1","label":"하나"},{"id":"a2","label":"둘"},{"id":"a3","label":"셋"}
                    ],"value":{"@path":"/q1"}},
                    {"id":"q2","component":"ChoicePicker","label":"둘째 질문","options":[{"id":"b1","label":"둘"}],"value":{"@path":"/q2"}},
                    {"id":"send","component":"Button","label":"보내기","action":{"event":{"name":"choice.submit","context":{}}}}
                  ],"dataModel":{"q1":"","q2":""}
                }
                """.trimIndent(),
            ).jsonObject,
            sourceKey = "lg-land",
            blockId = "lg-land",
        )!!
        compose.setContent {
            val baseDensity = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(baseDensity.density, fontScale = 1.5f)) {
                AgentFlowTheme(darkTheme = false) {
                    var dockState by remember { mutableStateOf(NaraQuestionDockState(multiSource)) }
                    Box(Modifier.size(width = 568.dp, height = 320.dp)) {
                        NaraQuestionDock(
                            state = dockState,
                            onStateChange = { dockState = it },
                            onSubmit = {},
                            availableHeight = 320.dp,
                        )
                    }
                }
            }
        }
        val options = compose.onNodeWithTag("nara-question-options-lg-land").assertIsDisplayed().getUnclippedBoundsInRoot()
        val composer = compose.onNodeWithTag("nara-question-composer-lg-land").assertIsDisplayed().getUnclippedBoundsInRoot()
        val footer = compose.onNodeWithTag("nara-question-footer-lg-land").assertIsDisplayed().getUnclippedBoundsInRoot()
        val submit = compose.onNodeWithTag("nara-question-submit-lg-land").assertIsDisplayed().getUnclippedBoundsInRoot()
        val submitBg = compose.onNodeWithTag("nara-question-submit-bg-lg-land", useUnmergedTree = true).assertIsDisplayed().getUnclippedBoundsInRoot()
        val textField = compose.onNodeWithTag("nara-question-text-lg-land-q1")
        val textBounds = textField.getUnclippedBoundsInRoot()
        assertTrue("options=${options.height} < 48dp", options.height >= 48.dp)
        assertTrue("composer=${composer.height} < 48dp", composer.height >= 48.dp)
        assertTrue("text=${textBounds.height} < 48dp", textBounds.height >= 48.dp)
        assertTrue("composer.top=${composer.top} < options.bottom=${options.bottom}", composer.top >= options.bottom - 0.5.dp)
        assertTrue("footer.bottom=${footer.bottom} > 320dp", footer.bottom <= 320.dp)
        assertTrue("submit.bottom=${submit.bottom} > 320dp", submit.bottom <= 320.dp)
        assertTrue("submitBg=${submitBg.width}x${submitBg.height}", submitBg.height >= 40.dp && submitBg.width >= 80.dp)
        assertTrue("submit.height=${submit.height} < 48dp", submit.height >= 48.dp)
    }

    @Test
    fun tightLandscapeHeightTransitionPreservesFocusAndTextWithoutCrushing() {
        val source = A2UiExpressQuestionParser.parseFlatJson(
            Json.parseToJsonElement(
                """
                {
                  "version":"1.0","root":"root",
                  "components":[
                    {"id":"root","component":"Card","child":"c1"},
                    {"id":"c1","component":"Column","children":["q","send"]},
                    {"id":"q","component":"ChoicePicker","label":"선택하세요","options":[
                      {"id":"a","label":"항목 A"},{"id":"b","label":"항목 B"}
                    ],"value":{"@path":"/q"}},
                    {"id":"send","component":"Button","label":"보내기","action":{"event":{"name":"choice.submit","context":{}}}}
                  ],"dataModel":{"q":""}
                }
                """.trimIndent(),
            ).jsonObject,
            sourceKey = "ime-130",
            blockId = "ime-130",
        )!!
        var containerHeight by mutableStateOf(320.dp)
        var capturedState by mutableStateOf<NaraQuestionDockState?>(null)
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                var dockState by remember { mutableStateOf(NaraQuestionDockState(source)) }
                Box(Modifier.size(width = 640.dp, height = containerHeight)) {
                    NaraQuestionDock(
                        state = dockState,
                        onStateChange = {
                            dockState = it
                            capturedState = it
                        },
                        onSubmit = {},
                        availableHeight = containerHeight,
                    )
                }
            }
        }
        val textField = compose.onNodeWithTag("nara-question-text-ime-130-q")
        textField.performClick()
        textField.performTextInput("한글초안")
        textField.assertIsFocused()
        assertEquals("한글초안", capturedState?.currentTypedText)

        compose.runOnIdle { containerHeight = 130.dp }
        compose.waitForIdle()
        textField.assertIsFocused()
        assertEquals("한글초안", capturedState?.currentTypedText)
        val composerBounds = compose.onNodeWithTag("nara-question-composer-ime-130").getUnclippedBoundsInRoot()
        val submitBounds = compose.onNodeWithTag("nara-question-submit-ime-130").getUnclippedBoundsInRoot()
        assertTrue(composerBounds.bottom <= 130.dp)
        assertTrue(submitBounds.bottom <= 130.dp)
        assertTrue(composerBounds.height >= 48.dp)
        assertTrue(submitBounds.height >= 48.dp)
        assertTrue(composerBounds.right <= submitBounds.left)
        compose.onNodeWithTag("nara-question-submit-ime-130").assertIsDisplayed()
        textField.assertIsDisplayed()

        compose.runOnIdle { containerHeight = 320.dp }
        compose.waitForIdle()
        textField.assertIsFocused()
        assertEquals("한글초안", capturedState?.currentTypedText)
    }

    @Test
    fun offlineOwnerEditsExpressCardWhileOfflineReadOnlyLocksEditingAndHidesSubmittedInline() {
        val block = GenUiGateResult.Allowed(
            id = "dup-id",
            botDisplayName = "Nara",
            kind = GenUiAllowedKind.SELECT_LIST,
            title = "하나 고르기",
            blockId = "b-express",
            payload = GenUiPayload(
                sessionInput = true,
                options = persistentListOf(
                    GenUiSelectOption("opt-a", "옵션 A"),
                    GenUiSelectOption("opt-b", "옵션 B"),
                ),
            ),
        )
        var scope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
        var offline by mutableStateOf(true)
        var submittedMessageId by mutableStateOf<String?>(null)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-off",
                        session = ProjectSessionSummary("s-off", "p1", "오프라인", "idle"),
                        messages = persistentListOf(
                            ProjectSessionMessage(
                                messageId = "m1",
                                role = BotChatRole.ASSISTANT,
                                content = "이전 질문",
                                genuiBlocks = persistentListOf(block),
                            ),
                            ProjectSessionMessage(
                                messageId = "m2",
                                role = BotChatRole.ASSISTANT,
                                content = "현재 질문",
                                genuiBlocks = persistentListOf(block),
                            ),
                        ),
                        submittedChoiceMessageId = submittedMessageId,
                        queuedMessages = persistentListOf(QueuedSessionMessage("q1", "기다리는 테스트")),
                    ),
                    scope = scope,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    isOffline = offline,
                    onEditInput = {},
                    onSendMessage = {},
                    onChoiceSelected = { submittedMessageId = "m2" },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithTag("nara-question-option-b-express-opt-a").assertIsEnabled()
        compose.onNodeWithTag("nara-question-submit-b-express").assertIsNotEnabled()
        compose.onAllNodesWithText("기다리는 테스트").assertCountEquals(0)

        compose.runOnIdle { scope = MobileScope.MOBILE_READONLY.wire }
        compose.onNodeWithTag("nara-question-option-b-express-opt-a").assertIsNotEnabled()
        compose.onNodeWithTag("nara-question-submit-b-express").assertIsNotEnabled()

        compose.runOnIdle {
            scope = MobileScope.MOBILE_STANDARD.wire
            offline = false
        }
        compose.onNodeWithTag("nara-question-option-b-express-opt-a").performClick()
        compose.onNodeWithTag("nara-question-submit-b-express").assertIsEnabled().performClick()
        compose.waitForIdle()
        compose.onAllNodesWithTag("nara-question-submit-b-express").assertCountEquals(0)
        compose.onAllNodesWithTag("nara-question-dock-b-express").assertCountEquals(0)
        compose.onAllNodesWithText("옵션 A").assertCountEquals(1)
    }

    @Test
    @Config(qualifiers = "w1440dp-h900dp-xhdpi")
    fun adaptiveShellPreservesDraftAcrossResizeBlocksScrimTapThroughAndSplitsByCenterPane() {
        val server = okhttp3.mockwebserver.MockWebServer()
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
            val registry = com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry()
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
            vm.bind(host, "s-resize")
            var width by mutableStateOf(1180.dp)
            var observedSplit = true
            var fold by mutableStateOf(NaraLayoutFoldState.initial(1180, 900))
            val block = GenUiGateResult.Allowed(
                id = "b-res",
                botDisplayName = "Nara",
                kind = GenUiAllowedKind.SELECT_LIST,
                title = "크기 변경",
                blockId = "b-res",
                payload = GenUiPayload(
                    sessionInput = true,
                    options = persistentListOf(GenUiSelectOption("o1", "첫 선택")),
                ),
            )
            compose.setContent {
                val parity by vm.state.collectAsState()
                AgentFlowTheme(darkTheme = false) {
                    Box(Modifier.size(width = width, height = 900.dp)) {
                        ShellScreen(
                            state = shellUiState(AppDestination.Home, 0),
                            onAction = {},
                            snackbarHostState = remember { SnackbarHostState() },
                            layoutFoldState = fold,
                            onLayoutFoldStateChange = { fold = it },
                            navPane = { Text("nav") },
                            rightPane = { Text("right") },
                        ) { splitProjects ->
                            observedSplit = splitProjects
                            ProjectSessionScreen(
                                state = ProjectSessionUiState(
                                    sessionId = "s-resize",
                                    session = ProjectSessionSummary("s-resize", "p1", "세션", "idle"),
                                    messages = persistentListOf(
                                        ProjectSessionMessage(
                                            messageId = "mr1",
                                            role = BotChatRole.ASSISTANT,
                                            content = "질문",
                                            genuiBlocks = persistentListOf(block),
                                        ),
                                    ),
                                ),
                                scope = MobileScope.MOBILE_STANDARD.wire,
                                estopActive = false,
                                hostMode = HostMode.NORMAL,
                                onEditInput = {},
                                onSendMessage = {},
                                onLoadModels = { Result.success(emptyList()) },
                                onSelectModel = {},
                                onRetry = {},
                                onBack = {},
                                parityState = parity,
                                onUpdateQuestionDockState = vm::updateQuestionDockState,
                                onExpressQuestionSubmitted = vm::markExpressQuestionSubmitted,
                            )
                        }
                    }
                }
            }
            compose.waitForIdle()
            assertFalse(observedSplit)
            compose.onNodeWithTag("nara-question-text-b-res-b-res").performTextInput("유지할 초안")
            compose.runOnIdle { width = 1440.dp }
            compose.waitForIdle()
            assertTrue(observedSplit)
            compose.runOnIdle { width = 390.dp }
            compose.waitForIdle()
            assertEquals(
                "유지할 초안",
                vm.state.value.questionDockStates[A2UiExpressBlockKey("mr1", "b-res").toStorageKey()]?.currentTypedText,
            )

            compose.runOnIdle {
                width = 680.dp
                fold = NaraLayoutFoldState.initial(680, 900).setNavDrawerOpen(true)
            }
            compose.waitForIdle()
            compose.onNodeWithTag("nara-nav-drawer").performClick()
            compose.waitForIdle()
            assertTrue(fold.navDrawerOpen)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun offlineOwnerAdvancesMultiQuestionLocallyWhileFinalSubmitIsBlockedAndRetryStaysVisibleAfterFailure() {
        val multiSource = A2UiExpressQuestionParser.parseFlatJson(
            Json.parseToJsonElement(
                """
                {
                  "version":"1.0","root":"root",
                  "components":[
                    {"id":"root","component":"Card","child":"c1"},
                    {"id":"c1","component":"Column","children":["q1","q2","send"]},
                    {"id":"q1","component":"ChoicePicker","label":"첫 질문","options":[{"id":"a1","label":"하나"}],"value":{"@path":"/q1"}},
                    {"id":"q2","component":"ChoicePicker","label":"둘째 질문","options":[{"id":"b1","label":"둘"}],"value":{"@path":"/q2"}},
                    {"id":"send","component":"Button","label":"보내기","action":{"event":{"name":"choice.submit","context":{}}}}
                  ],"dataModel":{"q1":"","q2":""}
                }
                """.trimIndent(),
            ).jsonObject,
            sourceKey = A2UiExpressBlockKey("m-off", "expr-off").toStorageKey(),
            blockId = "expr-off",
        )!!.copy(expressKey = A2UiExpressBlockKey("m-off", "expr-off"))

        var offline by mutableStateOf(true)
        var submitCount by mutableStateOf(0)
        var dockState by mutableStateOf(NaraQuestionDockState(multiSource))
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraQuestionDock(
                    state = dockState,
                    onStateChange = { dockState = it },
                    onSubmit = { submitCount += 1 },
                    offline = offline,
                )
            }
        }
        compose.onNodeWithTag("nara-question-option-expr-off-a1").performClick()
        compose.onNodeWithText("다음").assertIsEnabled().performClick()
        compose.onNodeWithText("질문 2 / 2").assertIsDisplayed()
        compose.onNodeWithTag("nara-question-option-expr-off-b1").performClick()
        compose.onNodeWithText("답변 보내기").assertIsNotEnabled()
        assertEquals(0, submitCount)
        compose.runOnIdle { offline = false }
        compose.onNodeWithText("답변 보내기").assertIsEnabled().performClick()
        assertEquals(1, submitCount)
    }

    @Test
    fun expressQuestionRemainsVisibleAfterSubmitFailureAndClearsAfterSuccess() {
        val block = GenUiGateResult.Allowed(
            id = "fail-id",
            botDisplayName = "Nara",
            kind = GenUiAllowedKind.SELECT_LIST,
            title = "재시도 질문",
            blockId = "b-retry",
            payload = GenUiPayload(
                sessionInput = true,
                options = persistentListOf(GenUiSelectOption("r1", "옵션 1")),
            ),
        )
        var sending by mutableStateOf(false)
        var error by mutableStateOf<String?>(null)
        var submittedMsgId by mutableStateOf<String?>(null)
        val markedKeys = mutableListOf<A2UiExpressBlockKey>()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-retry",
                        session = ProjectSessionSummary("s-retry", "p1", "재시도", "idle"),
                        messages = persistentListOf(
                            ProjectSessionMessage(
                                messageId = "m-retry",
                                role = BotChatRole.ASSISTANT,
                                content = "골라 주세요",
                                genuiBlocks = persistentListOf(block),
                            ),
                        ),
                        isSending = sending,
                        errorMessage = error,
                        submittedChoiceMessageId = submittedMsgId,
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onChoiceSelected = {
                        sending = true
                    },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    onExpressQuestionSubmitted = { markedKeys.add(it) },
                )
            }
        }
        compose.onNodeWithTag("nara-question-option-b-retry-r1").performClick()
        compose.onNodeWithTag("nara-question-submit-b-retry").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("nara-question-dock-b-retry").assertIsDisplayed()

        compose.runOnIdle {
            error = "전송 실패"
            sending = false
        }
        compose.waitForIdle()
        assertTrue(markedKeys.isEmpty())
        compose.onNodeWithTag("nara-question-dock-b-retry").assertIsDisplayed()
        compose.onNodeWithTag("nara-question-error-b-retry").assertIsDisplayed()

        compose.onNodeWithTag("nara-question-submit-b-retry").performClick()
        compose.waitForIdle()
        compose.runOnIdle {
            error = null
            submittedMsgId = "m-retry"
            sending = false
        }
        compose.waitForIdle()
        assertEquals(listOf(A2UiExpressBlockKey("m-retry", "b-retry")), markedKeys)
        compose.onAllNodesWithTag("nara-question-dock-b-retry").assertCountEquals(0)
    }

    @Test
    @Config(qualifiers = "w680dp-h900dp-xhdpi")
    fun hostPermissionScopePreservesOwnerWhileOfflineAndBackClosesDrawerBeforeChild() {
        val ownerHost = HostProfile(
            id = "h-owner",
            displayName = "desk",
            baseUrl = "https://desk.example",
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = MobileScope.MOBILE_STANDARD.wire,
            isActive = true,
        )
        val offlineOwner = HomeUiState(activeHost = ownerHost, connectionLost = true)
        assertEquals(MobileScope.MOBILE_STANDARD.wire, offlineOwner.hostPermissionScope(MobileScope.MOBILE_STANDARD.wire))
        assertEquals(MobileScope.MOBILE_READONLY.wire, offlineOwner.hostPermissionScope(MobileScope.MOBILE_READONLY.wire))
        assertEquals(
            MobileScope.MOBILE_READONLY.wire,
            offlineOwner.copy(authExpired = true).hostPermissionScope(MobileScope.MOBILE_STANDARD.wire),
        )
        assertEquals(
            MobileScope.MOBILE_READONLY.wire,
            offlineOwner.copy(activeHost = null).hostPermissionScope(MobileScope.MOBILE_STANDARD.wire),
        )

        var fold by mutableStateOf(NaraLayoutFoldState.initial(680, 900).setNavDrawerOpen(true))
        var childBackCount = 0
        var dispatcher: OnBackPressedDispatcher? = null
        compose.setContent {
            dispatcher = LocalOnBackPressedDispatcherOwner.current?.onBackPressedDispatcher
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.size(width = 680.dp, height = 900.dp)) {
                    ShellScreen(
                        state = shellUiState(AppDestination.Home, 0),
                        onAction = {},
                        snackbarHostState = remember { SnackbarHostState() },
                        conversationKey = "session:s1",
                        layoutFoldState = fold,
                        onLayoutFoldStateChange = { fold = it },
                        navPane = {
                            NaraResponsiveNavPane(
                                activeKey = AppDestination.Projects(ProjectStart.NEW_CHAT),
                                pendingConfirmCount = 0,
                                unreadCount = 0,
                                projects = emptyList(),
                                onSelectTab = {},
                                onOpenDestination = {},
                                onOpenSession = { _, _ -> },
                                onOpenUsage = {},
                                onCloseDrawer = {},
                            )
                        },
                        rightPane = { Text("right") },
                    ) {
                        BackHandler(enabled = true) { childBackCount += 1 }
                        Text("child")
                    }
                }
            }
        }
        compose.waitForIdle()
        assertFalse(fold.rightPanelExplicitlyClosed)
        compose.onNodeWithText(TopLevelTab.HOME.labelKo).assertIsDisplayed()
        compose.onNodeWithText("새 대화").assertIsDisplayed()
        compose.runOnIdle { dispatcher?.onBackPressed() }
        compose.waitForIdle()
        assertFalse(fold.navDrawerOpen)
        assertEquals(0, childBackCount)
        compose.runOnIdle { dispatcher?.onBackPressed() }
        compose.waitForIdle()
        assertEquals(1, childBackCount)
    }

    @Test
    fun expandedApprovalCardHidesPendingQueueOnPhoneFrame() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-app",
                        session = ProjectSessionSummary("s-app", "p1", "승인", "idle"),
                        queuedMessages = persistentListOf(QueuedSessionMessage("q1", "숨겨질 대기 메시지")),
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    parityState = SessionParityUiState(
                        toolApprovals = persistentListOf(
                            SessionToolApproval(
                                approvalId = "ap1",
                                sessionId = "s-app",
                                turnId = "t1",
                                provider = "local",
                                requestId = "req1",
                                toolName = "bash",
                                toolInput = null,
                                riskLevel = ToolApprovalRiskLevel.MEDIUM,
                                mobileApprovable = true,
                                actionHash = "hash1",
                                status = "pending",
                                decision = null,
                                decisionReason = null,
                                decidedBy = null,
                                createdAt = "2026-12-28T00:00:00Z",
                                expiresAt = "2026-12-28T00:05:00Z",
                                decidedAt = null,
                                consumedAt = null,
                            ),
                        ),
                    ),
                )
            }
        }
        compose.waitForIdle()
        compose.onAllNodesWithText("숨겨질 대기 메시지").assertCountEquals(0)
    }
}
