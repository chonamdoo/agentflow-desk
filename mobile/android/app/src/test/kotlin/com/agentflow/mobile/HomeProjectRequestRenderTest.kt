package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.pressKey
import com.agentflow.mobile.ui.screens.ProjectTargetList
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HomeProjectCandidate
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.screens.BriefingScreen
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class HomeProjectRequestRenderTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun loadedHome(bots: List<BotSummary> = emptyList()): HomeUiState =
        HomeUiState(
            activeHost = HostProfile(
                id = "host-1",
                displayName = "Test Desk",
                baseUrl = "http://127.0.0.1:41234",
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = "mobile:standard",
            ),
            snapshot = DeskSnapshot(
                serverVersion = "0.7.12",
                generatedAt = "2026-12-09T00:00:00Z",
                estop = EstopState(active = false),
                bots = bots,
                approvals = emptyList(),
                rooms = emptyList(),
                boardCards = emptyList(),
                notifications = emptyList(),
                evidence = emptyList(),
                orchestratorSessionId = "sess-orch-1",
            ),
        )

    private val sampleProjects = listOf(
        RegisteredProject(projectId = "p-alpha-1", name = "Alpha"),
        RegisteredProject(projectId = "p-beta-2", name = "Beta"),
    )

    @Test
    fun shortScreenReachesLastProjectAndImeSelectsOnlyUnambiguousMatches() {
        val longName = "결제-운영-프로덕션-작업공간-한글이름이아주긴프로젝트-마지막"
        val projects = List(100) { RegisteredProject("p$it", if (it == 99) longName else "결제 $it") }
        val choices = mutableListOf<String?>()
        var dark by mutableStateOf(false)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = dark) {
                ProjectTargetList(projects, "p99", { choices.add(it) }, {}, Modifier.width(360.dp).height(340.dp))
            }
        }
        composeRule.onNodeWithTag("project-target-list").performScrollToNode(hasText(longName))
        composeRule.onNodeWithText(longName).assertIsDisplayed().assertIsSelected().performClick()
        val field = composeRule.onNodeWithTag("project-target-query")
        field.performTextReplacement("없는 이름")
        composeRule.onNodeWithText("검색 결과가 없습니다").assertIsDisplayed()
        field.performImeAction()
        field.performTextReplacement("결제")
        field.performImeAction()
        assertEquals(listOf("p99"), choices)
        dark = true
        field.performTextReplacement("  마지막 ")
        field.performImeAction()
        assertEquals(listOf("p99", "p99"), choices)
    }

    @Test
    fun homePickerKeepsTheMentionDraftAndExposesProjectPermissionsOnDemand() {
        val draft = "@bot-b 요약해줘"
        var state by mutableStateOf(BriefingUiState(sessionId = "sess-orch-1", input = draft))
        val projects = listOf(RegisteredProject("p-alpha-1", "Alpha", autonomy = "read_only", defaultModel = "configured-model"))
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                BriefingScreen(
                    home = loadedHome(), state = state,
                    unreadCount = 0, pendingConfirmCount = 0, estopActive = false, nowMs = 1_733_700_000_000L,
                    onEdit = {}, onSend = {}, onRetry = {}, onOpenSettings = {}, onOpenNotifications = {},
                    onOpenHalt = {}, onOpenPairing = {}, onOpenApprovals = {}, activeScope = "mobile:standard",
                    projects = projects, onSelectProjectTarget = { state = BriefingReducer.selectProjectTarget(state, it) },
                )
            }
        }
        composeRule.onNodeWithText("홈 전체").assertDoesNotExist()
        composeRule.onNodeWithText("프로젝트 선택")
            .assertHasClickAction().assertIsDisplayed()
            .assertWidthIsAtLeast(48.dp).assertHeightIsAtLeast(48.dp)
            .performClick()
        composeRule.onNodeWithText("프로젝트 바꾸기").assertIsDisplayed()
        composeRule.onNodeWithText("홈 전체").assertDoesNotExist()
        composeRule.onNode(hasText("Alpha") and hasText("대화 0개")).assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        composeRule.runOnIdle { assertEquals("p-alpha-1", state.selectedProjectId) }
        composeRule.onNode(hasText("Alpha") and hasText("새 대화")).assertIsDisplayed()
        composeRule.onNodeWithText("configured-model").assertIsDisplayed()
        composeRule.onNodeWithTag("composer-model-picker").assertDoesNotExist()
        composeRule.onNode(hasText("안녕하세요! Alpha 프로젝트의") and hasText("AgentFlow PM이에요.")).assertExists()
        composeRule.onNodeWithText("읽기 전용").assertDoesNotExist()
        composeRule.onNodeWithContentDescription("읽기 전용")
            .assertHasClickAction().assertIsDisplayed()
            .assertWidthIsAtLeast(48.dp).assertHeightIsAtLeast(48.dp)
        composeRule.onNodeWithTag("home-project-target-picker").performClick()
        composeRule.onNode(hasText("Alpha") and hasText("현재 프로젝트")).assertIsDisplayed().assertIsSelected()
        composeRule.onNodeWithTag("project-target-all").assertDoesNotExist()
        composeRule.runOnIdle { state = BriefingReducer.selectProjectTarget(state, null) }
        composeRule.onNodeWithText("configured-model").assertDoesNotExist()
        composeRule.onNodeWithText(draft).assertIsDisplayed()
        assertEquals(null, state.selectedProjectId)
        composeRule.runOnIdle { state = state.copy(selectedProjectId = "removed") }
        composeRule.onNodeWithText("프로젝트 다시 선택").assertIsDisplayed().assertHasClickAction()
    }

    @Test
    @Config(qualifiers = "w320dp-h450dp-xhdpi")
    fun onlyAnUnambiguousHomeMentionPreparesADraftAndRequiresExplicitSend() {
        val bot = BotSummary(
            botId = "id-a", slug = "alpha", displayName = "조사 담당", role = "helper",
            cardState = CardState.IDLE, characterState = BotCharacterState.IDLE,
            hueSlot = AgentHueSlot.SLOT_1, policyEpoch = 1, stateRaw = "active", hasServerSlug = true,
        )
        val choice = "@alpha"
        val sent = mutableListOf<Pair<String?, String>>()
        var home by mutableStateOf(loadedHome())
        var state by mutableStateOf(BriefingUiState(sessionId = "sess-orch-1", input = "@"))
        var stopped by mutableStateOf(false)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                BriefingScreen(
                    home = home, state = state,
                    unreadCount = 0, pendingConfirmCount = 0, estopActive = stopped, nowMs = 1_733_700_000_000L,
                    onEdit = { state = BriefingReducer.edit(state, it) }, onSend = { sent.add(it to state.input) },
                    onRetry = {}, onOpenSettings = {}, onOpenNotifications = {},
                    onOpenHalt = {}, onOpenPairing = {}, onOpenApprovals = {}, activeScope = "mobile:standard",
                    projects = sampleProjects,
                )
            }
        }
        val category = composeRule.onNodeWithText("봇")
        val candidate = composeRule.onNodeWithText(choice)
        category.assertDoesNotExist()
        candidate.assertDoesNotExist()
        home = loadedHome(listOf(bot))
        category.assertIsDisplayed().assert(SemanticsMatcher.keyIsDefined(SemanticsProperties.Heading))
        candidate.assertIsDisplayed()
        val suggestions = composeRule.onNodeWithTag("home-bot-mentions")
        val composer = composeRule.onNodeWithTag("composer-container")
        assertEquals(composer.fetchSemanticsNode().boundsInRoot.width, suggestions.fetchSemanticsNode().boundsInRoot.width)
        home = loadedHome(List(8) { bot.copy(botId = "bot-$it", slug = "bot-$it", displayName = "봇 $it") })
        suggestions.performScrollToNode(hasText("@bot-7"))
        category.assertIsDisplayed()
        composer.assertIsDisplayed()
        composeRule.onNodeWithText("@bot-7").assertIsDisplayed().assertHasClickAction().performClick()
        category.assertDoesNotExist()
        suggestions.assertDoesNotExist()
        assertEquals("@bot-7 ", state.input)
        assertEquals(0, sent.size)
        home = loadedHome(listOf(bot))
        for (text in listOf("`태그`\n@", "me@example.com\n@조", "```\n`\n```\n@", "`@other` @a")) {
            state = state.copy(input = text)
            candidate.assertIsDisplayed()
        }
        state = state.copy(input = "@")
        for (other in listOf(
            bot.copy(stateRaw = "paused"),
            bot.copy(hasServerSlug = false),
        )) {
            home = loadedHome(listOf(other))
            candidate.assertDoesNotExist()
        }
        home = loadedHome(listOf(bot, bot.copy(botId = "b", slug = "other", displayName = "AL PHA")))
        candidate.assertDoesNotExist()
        home = loadedHome(listOf(bot)).copy(connectionLost = true)
        candidate.assertDoesNotExist()
        val loaded = loadedHome(listOf(bot))
        home = loaded.copy(activeHost = loaded.activeHost?.copy(scope = "mobile:readonly"))
        candidate.assertDoesNotExist()
        home = loaded
        stopped = true
        candidate.assertDoesNotExist()
        stopped = false
        state = state.copy(selectedProjectId = "p-alpha-1")
        category.assertDoesNotExist()
        candidate.assertDoesNotExist()
        state = state.copy(selectedProjectId = null)
        for (text in listOf("/pm Alpha @", "me@a", "@first @", "`code @", "```\n@", "```\n`\n@", "@alpha\n")) {
            state = state.copy(input = text)
            candidate.assertDoesNotExist()
        }
        state = state.copy(input = "진행 확인 @조사")
        candidate.assertIsDisplayed().assertHeightIsAtLeast(48.dp).performClick()
        composeRule.waitForIdle()
        assertEquals("진행 확인 @alpha ", state.input)
        assertEquals(0, sent.size)
        home = loadedHome(listOf(bot.copy(botId = "replacement")))
        val send = composeRule.onNodeWithTag("composer-primary-action")
        send.assertIsNotEnabled()
        val original = state.input
        for (text in listOf("@alpha, 확인", "@alpha에게 확인", "「@ALPHA님께」", "테스트\n@alpha！")) {
            state = state.copy(input = text)
            send.assertIsNotEnabled()
        }
        for (text in listOf("@alpha2", "@alpha-review", "@alpha_1", "@alpha에게도", "`문서 @alpha`", "/pm Alpha @alpha 요청")) {
            state = state.copy(input = text)
            send.assertIsEnabled()
        }
        state = state.copy(input = original)
        home = loaded
        composeRule.onNodeWithTag("composer-primary-action").performClick()
        assertEquals(listOf("sess-orch-1" to "진행 확인 @alpha "), sent)
        home = loadedHome(listOf(bot.copy(botId = "replacement")))
        state = state.copy(input = "진행 확인 @alpha")
        send.assertIsNotEnabled()
        candidate.assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        assertEquals("진행 확인 @alpha ", state.input)
        send.assertIsEnabled().performClick()
        assertEquals("sess-orch-1" to "진행 확인 @alpha ", sent.last())
    }

    @Test
    fun keyboardCancelRestoresPickerAndDoesNotChangeTarget() {
        val choices = mutableListOf<String?>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                BriefingScreen(
                    home = loadedHome(), state = BriefingUiState(selectedProjectId = "p-alpha-1"),
                    unreadCount = 0, pendingConfirmCount = 0, estopActive = false, nowMs = 1_733_700_000_000L,
                    onEdit = {}, onSend = {}, onRetry = {}, onOpenSettings = {}, onOpenNotifications = {},
                    onOpenHalt = {}, onOpenPairing = {}, onOpenApprovals = {}, activeScope = "mobile:standard",
                    projects = sampleProjects, onSelectProjectTarget = { choices.add(it) },
                )
            }
        }
        val opener = composeRule.onNodeWithTag("home-project-target-picker")
        opener.performClick()
        composeRule.onNodeWithTag("project-target-query").performClick().performTextReplacement("Beta")
        composeRule.onNodeWithTag("project-target-query").performKeyInput { pressKey(Key.Escape) }
        composeRule.onAllNodesWithTag("project-target-query").assertCountEquals(0)
        opener.assertIsFocused()
        assertEquals(emptyList<String?>(), choices)
    }

    @Test
    fun pickerSwitchAmbiguityDeliveredAndErrorStatesRenderAndDispatchCallbacks() {
        var switchedTo: String? = null
        var confirmedCandidate: HomeProjectCandidate? = null
        var openedSession: Triple<String, String, String>? = null
        var dismissedCount = 0
        var darkTheme by mutableStateOf(true)
        var screenState by mutableStateOf(
            BriefingUiState(
                sessionId = "sess-orch-1",
                selectedProjectId = "p-alpha-1",
                projectRequestState = HomeProjectRequestUiState.Ambiguous(
                    bindingId = "bind-1",
                    reason = "multiple_matches",
                    content = "상태 점검",
                    candidates = persistentListOf(
                        HomeProjectCandidate("p-alpha-1", "Alpha Core", "epoch-1"),
                        HomeProjectCandidate("p-alpha-2", "Alpha Web", "epoch-1"),
                    ),
                ),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.width(360.dp)) {
                    BriefingScreen(
                        home = loadedHome(),
                        state = screenState,
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_733_700_000_000L,
                        onEdit = {},
                        onSend = {},
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = "mobile:standard",
                        projects = sampleProjects,
                        onSelectProjectTarget = { switchedTo = it },
                        onConfirmProjectCandidate = { confirmedCandidate = it },
                        onDismissProjectRequestCard = { dismissedCount += 1 },
                        onOpenProjectSession = { p, n, s -> openedSession = Triple(p, n, s) },
                    )
                }
            }
        }

        composeRule.onNodeWithTag("home-project-target-picker").assertIsDisplayed().performClick()
        composeRule.onNode(hasText(sampleProjects.last().name) and hasText("대화 0개")).assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        assertEquals(sampleProjects.last().projectId, switchedTo)

        composeRule.onNodeWithTag("home-project-ambiguity-card").assertIsDisplayed()
        composeRule.onNodeWithTag("home-project-ambiguity-candidates").assertIsDisplayed()
        composeRule.onNodeWithTag("home-project-candidate-p-alpha-1").performClick()
        assertEquals("p-alpha-1", confirmedCandidate?.projectId)
        composeRule.onNodeWithContentDescription("선택 취소").performClick()
        assertEquals(1, dismissedCount)
        composeRule.onAllNodesWithTag("home-project-request-delivered").assertCountEquals(0)
        composeRule.onAllNodesWithTag("home-project-request-error").assertCountEquals(0)

        composeRule.mainClock.autoAdvance = true
        screenState = BriefingUiState(
            sessionId = "sess-orch-1",
            projectRequestState = HomeProjectRequestUiState.Sending(
                targetLabel = "Alpha",
                content = "전달 중 점검",
            ),
        )
        composeRule.mainClock.advanceTimeByFrame()
        composeRule.onNodeWithTag("home-project-request-sending").assertIsDisplayed()

        screenState = BriefingUiState(
            sessionId = "sess-orch-1",
            projectRequestState = HomeProjectRequestUiState.Ambiguous(
                bindingId = "bind-2",
                reason = "no_match",
                content = "없음 점검",
                candidates = emptyList(),
                error = "프로젝트 상태가 바뀌어 요청을 전달하지 못했어요. 목록을 확인한 뒤 다시 시도해 주세요.",
            ),
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-project-ambiguity-error").assertIsDisplayed()
        composeRule.onNodeWithText("선택할 수 있는 활성 프로젝트가 없어요. 먼저 프로젝트를 추가해 주세요.").assertIsDisplayed()

        darkTheme = false
        screenState = BriefingUiState(
            sessionId = "sess-orch-1",
            projectRequestState = HomeProjectRequestUiState.Delivered(
                bindingId = "bind-1",
                projectId = "p-alpha-1",
                projectName = "Alpha Core",
                sessionId = "sess-pm-1",
                content = "상태 점검",
            ),
        )
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("home-project-request-delivered").assertIsDisplayed()
        composeRule.onNodeWithTag("home-project-open-session").performClick()
        assertEquals(Triple("p-alpha-1", "Alpha Core", "sess-pm-1"), openedSession)
        composeRule.onNodeWithContentDescription("결과 닫기").performClick()
        assertEquals(2, dismissedCount)

        darkTheme = true
        screenState = BriefingUiState(
            sessionId = "sess-orch-1",
            projectRequestState = HomeProjectRequestUiState.Error(
                targetLabel = "Beta",
                content = "상태 점검",
                message = "일시정지 해제 후 다시 시도하세요.",
            ),
        )
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("home-project-request-error").assertIsDisplayed()
        composeRule.onNodeWithText("일시정지 해제 후 다시 시도하세요.", substring = true).assertIsDisplayed()
        composeRule.onNodeWithContentDescription("오류 닫기").performClick()
        assertEquals(3, dismissedCount)
    }
}
