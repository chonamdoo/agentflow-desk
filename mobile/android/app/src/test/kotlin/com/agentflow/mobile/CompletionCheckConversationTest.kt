package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AutomaticReturn
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.ui.components.ComposerUsageSource
import com.agentflow.mobile.ui.components.LocalComposerUsage
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.sessionTranscriptRows
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.serialization.json.Json
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class CompletionCheckConversationTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()
    private val json = Json { ignoreUnknownKeys = true }
    private val longCommand = "pnpm --filter app exec vitest run " + "src/very/long/path/to/a/single/check.test.ts ".repeat(4).trim()

    @Before
    fun setUp() = Dispatchers.setMain(testDispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun check(state: String, status: String?, reason: String?, returned: Int, autoTurns: String) =
        """{"id":"cc_1","kind":"completion_check","chainId":"cc_1","sessionId":"s-1","projectId":"proj-1","originTurnId":"t-1",
            "state":"$state","status":${quoted(status)},"reason":${quoted(reason)},"stoppedBy":null,"stopDetail":null,
            "returnedCount":$returned,"maxReturns":3,"commandsHash":"aaaa",
            "failures":[{"index":0,"command":"$longCommand","exitCode":1,"timedOut":false,"logTailBytes":8192}],
            "autoTurnIds":$autoTurns,"updatedAt":"2026-12-22T04:00:00Z"}"""

    private fun quoted(value: String?) = value?.let { "\"$it\"" } ?: "null"

    private fun detail(check: String, withRetry: Boolean): ProjectSessionDetail {
        fun row(position: Int, turnId: String, item: String) =
            """{"sessionId":"s-1","threadId":"th-1","turnId":"$turnId","position":$position,"item":$item,
                "createdAt":"2026-12-22T04:00:00Z","updatedAt":"2026-12-22T04:00:00Z"}"""
        val rows = listOf(
            row(1, "t-1", """{"id":"u-1","kind":"user_message","status":"completed","input":{"text":"고쳐 줘","attachments":[]}}"""),
            row(2, "t-1", """{"id":"a-1","kind":"assistant_message","status":"completed","text":"고쳤어요"}"""),
            row(3, "t-1", check),
        ) + if (withRetry) {
            listOf(
                row(
                    4,
                    "t-2",
                    """{"id":"u-2","kind":"user_message","status":"completed","clientMessageId":"dedup",
                        "input":{"text":"자동으로 보낸 실패 로그","attachments":[],"origin":"completion_check"}}""",
                ),
                row(5, "t-2", """{"id":"a-2","kind":"assistant_message","status":"completed","text":"다시 고쳤어요"}"""),
            )
        } else {
            emptyList()
        }
        val body = """{"session":{"id":"s-1","projectId":"proj-1","title":"대화","status":"idle","provider":"local-llm"},
            "threads":[],"turns":[{"id":"t-1","kind":null},{"id":"t-2","kind":"completion_check"}],
            "items":[${rows.joinToString(",")}]}"""
        return DeskMappers.mapSessionDetail(json.decodeFromString(SessionDetailResponseDto.serializer(), body), "s-1")
    }

    private val running = detail(check("check_running", null, null, 0, "[]"), withRetry = false)
    private val retrying = detail(check("retry_running", null, null, 1, """["t-2"]"""), withRetry = true)
    private val failed = detail(check("reported", "failed", "no_progress", 1, """["t-2"]"""), withRetry = true)

    private class Desk(var stored: ProjectSessionDetail) : TestProjectSessionRepository {
        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(stored)
        override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
            Result.success("queued")
    }

    private class Realtime : DeskRealtimeRepository {
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        override fun observeEvents(): Flow<DeskRealtimeEvent> = events
        override fun observeSessionEvents(): Flow<DeskRealtimeEvent> = events
    }

    private fun serverEvent(type: String) = DeskRealtimeEventParser.parseFrame(
        """{"type":"$type","payload":{"type":"$type","sessionId":"s-1","threadId":"th-1","turnId":"t-1",
            "item":{"id":"cc_1","kind":"completion_check"}}}""",
        fallbackNowMs = 1_000L,
    ).single()

    @Test
    fun oneResultChangesInPlaceAndIsStillThereAfterReopening() = runTest(testDispatcher) {
        val desk = Desk(running)
        val realtime = Realtime()
        val viewModel = ProjectSessionViewModel(repository = desk, realtimeRepository = realtime)
        viewModel.openSession("s-1", "프로젝트")
        runCurrent()
        assertEquals(listOf("check_running"), viewModel.state.value.completionChecks.map { it.state })

        desk.stored = retrying
        realtime.events.emit(serverEvent("agent.item.started"))
        runCurrent()
        assertEquals(listOf("retry_running"), viewModel.state.value.completionChecks.map { it.state })
        assertEquals(listOf(AutomaticReturn("u-2", 1, "a-1")), viewModel.state.value.automaticReturns)
        assertEquals(listOf("u-1", "a-1", "a-2"), viewModel.state.value.messages.map { it.messageId })

        desk.stored = failed
        realtime.events.emit(serverEvent("agent.item.completed"))
        runCurrent()
        val shown = viewModel.state.value.completionChecks
        assertEquals(listOf("failed"), shown.map { it.status })
        viewModel.closeSession("s-1")

        val reopened = ProjectSessionViewModel(repository = desk, realtimeRepository = Realtime())
        reopened.openSession("s-1", "프로젝트")
        runCurrent()
        assertEquals(shown, reopened.state.value.completionChecks)
        assertEquals(listOf("u-2"), reopened.state.value.automaticReturns.map { it.id })
        reopened.closeSession("s-1")
    }

    @Test
    fun anAutomaticMessageThatArrivesLiveIsOneThinLineAndNeverABubble() = runTest(testDispatcher) {
        val live = DeskRealtimeEventParser.parseFrame(
            """{"type":"agent.item.completed","payload":{"type":"item.completed","sessionId":"s-1","threadId":"th-1","turnId":"t-2",
                "item":{"id":"u-2","kind":"user_message","status":"completed","clientMessageId":"dedup",
                "input":{"text":"자동으로 보낸 실패 로그","attachments":[],"origin":"completion_check"}}}}""",
            fallbackNowMs = 1_000L,
        ).single()
        val desk = Desk(running)
        val realtime = Realtime()
        val viewModel = ProjectSessionViewModel(repository = desk, realtimeRepository = realtime)
        viewModel.openSession("s-1", "프로젝트")
        runCurrent()

        realtime.events.emit(live)
        runCurrent()
        assertEquals(listOf("u-1", "a-1"), viewModel.state.value.messages.map { it.messageId })
        assertEquals(emptyList<AutomaticReturn>(), viewModel.state.value.automaticReturns)

        desk.stored = retrying
        repeat(2) {
            realtime.events.emit(live)
            runCurrent()
            val state = viewModel.state.value
            assertEquals(listOf("u-1", "a-1", "a-2"), state.messages.map { it.messageId })
            assertEquals(listOf(AutomaticReturn("u-2", 1, "a-1")), state.automaticReturns)
            assertEquals(
                listOf("u-1", "a-1", "completion-check-cc_1", "automatic-return-u-2", "a-2"),
                sessionTranscriptRows(state.messages, state.completionChecks, state.automaticReturns).map { it.key },
            )
        }
        viewModel.closeSession("s-1")
    }

    @Test
    fun aClosedFeatureShowsNoResultAndNoAutomaticMessage() {
        show(failed, open = false)
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("다시 고쳤어요"))
        composeRule.onAllNodesWithTag("completion_check_cc_1").assertCountEquals(0)
        composeRule.onAllNodesWithTag("automatic_return_u-2").assertCountEquals(0)
        composeRule.onAllNodesWithText("자동으로 보낸 실패 로그", substring = true).assertCountEquals(0)
        assertEquals(listOf("u-1", "a-1", "a-2"), failed.messages.map { it.messageId })
    }

    @Test
    fun aFailedResultKeepsItsWholeCommandInBothThemesWithLargeText() {
        var dark by mutableStateOf(false)
        show(failed, open = true, fontScale = 2f, dark = { dark })
        for (theme in listOf(false, true)) {
            composeRule.runOnIdle { dark = theme }
            composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("completion_check_cc_1"))
            composeRule.onNodeWithTag("completion_check_cc_1")
                .assert(hasText("검사 실패"))
                .assert(hasText("바뀐 것이 없어 멈췄어요", substring = true))
                .assert(hasText("저절로 이어 한 횟수"))
                .assert(hasText("1번"))
                .assert(hasText("그동안 쓴 양"))
                .assert(hasText("모름"))
            for (words in listOf(longCommand, "저절로 이어 한 횟수", "모름")) assertWhole(words)
        }
    }

    @Test
    fun anAutomaticMessageIsAThinLineInItsPlaceInsteadOfABubble() {
        var dark by mutableStateOf(false)
        show(failed, open = true, fontScale = 2f, dark = { dark })
        val words = "검사 결과를 봇에게 저절로 돌려줬어요 · 1번째"
        for (theme in listOf(false, true)) {
            composeRule.runOnIdle { dark = theme }
            composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("automatic_return_u-2"))
            composeRule.onNodeWithText(words).assertIsDisplayed()
            assertWhole(words)
        }
        composeRule.onAllNodesWithText("자동으로 보낸 실패 로그", substring = true).assertCountEquals(0)
    }

    @Test
    fun aFailedAmountIsReadAgainOnRefreshAndShowsTheNumber() {
        answer = { Result.failure(IllegalStateException("offline")) }
        val viewModel = openWithUsage()
        assertCardSays("모름", "사용량을 불러오지 못했어요.")
        settle(viewModel)
        assertEquals(1, asked)

        answer = { Result.success(CompletionCheckUsage(1, 0, 9_100)) }
        viewModel.refresh()
        settle(viewModel)
        assertCardSays("토큰 9,100")
        assertEquals(2, asked)
        viewModel.closeSession("s-1")
    }

    @Test
    fun aFailedAmountIsReadAgainWhenTheAppComesBack() {
        answer = { Result.failure(IllegalStateException("offline")) }
        val viewModel = openWithUsage()

        viewModel.setVisible("s-1", false)
        settle(viewModel)
        assertEquals(1, asked)

        answer = { Result.success(CompletionCheckUsage(1, 0, 9_100)) }
        viewModel.setVisible("s-1", true)
        settle(viewModel)
        assertCardSays("토큰 9,100")
        assertEquals(2, asked)
        viewModel.closeSession("s-1")
    }

    @Test
    fun anAmountThatWasReadIsNotReadAgain() {
        answer = { Result.success(CompletionCheckUsage(1, 0, 9_100)) }
        val viewModel = openWithUsage()

        viewModel.refresh()
        settle(viewModel)
        viewModel.setVisible("s-1", false)
        viewModel.setVisible("s-1", true)
        settle(viewModel)

        assertCardSays("토큰 9,100")
        assertEquals(1, asked)
        viewModel.closeSession("s-1")
    }

    @Test
    fun aLateSecondAnswerDoesNotMoveToTheNextConversation() =
        assertLateSecondAnswerIsDropped { shownState = shownState.copy(sessionId = "s-2") }

    @Test
    fun aLateSecondAnswerDoesNotMoveToTheNextComputer() =
        assertLateSecondAnswerIsDropped { computer = "other-host" }

    private fun assertLateSecondAnswerIsDropped(move: () -> Unit) {
        val second = CompletableDeferred<Result<CompletionCheckUsage?>>()
        answer = { Result.failure(IllegalStateException("offline")) }
        val viewModel = openWithUsage()
        answer = { second.await() }
        viewModel.refresh()
        settle(viewModel)
        assertCardSays("불러오는 중…")

        answer = { Result.success(CompletionCheckUsage(1, 0, 200)) }
        composeRule.runOnIdle(move)
        composeRule.waitForIdle()
        second.complete(Result.success(CompletionCheckUsage(1, 0, 9_100)))
        composeRule.waitForIdle()

        assertCardSays("토큰 200")
        composeRule.onAllNodesWithText("토큰 9,100").assertCountEquals(0)
        assertEquals(3, asked)
        viewModel.closeSession("s-1")
    }

    private var shownState by mutableStateOf(ProjectSessionUiState())
    private var computer by mutableStateOf("host")
    private var asked = 0
    private var answer: suspend () -> Result<CompletionCheckUsage?> = { Result.success(null) }

    private fun openWithUsage(): ProjectSessionViewModel {
        val viewModel = ProjectSessionViewModel(repository = Desk(failed), realtimeRepository = Realtime())
        viewModel.openSession("s-1", "프로젝트")
        testDispatcher.scheduler.runCurrent()
        shownState = viewModel.state.value
        composeRule.setContent {
            val source = ComposerUsageSource(
                computer,
                "local",
                1L,
                readChecks = {
                    asked += 1
                    answer()
                },
            ) { Result.failure(IllegalStateException("offline")) }
            CompositionLocalProvider(LocalComposerUsage provides source) {
                AgentFlowTheme(darkTheme = false) {
                    Box(Modifier.width(360.dp).height(800.dp)) {
                        ProjectSessionScreen(
                            state = shownState,
                            scope = MobileScope.MOBILE_READONLY.wire,
                            estopActive = false,
                            hostMode = HostMode.NORMAL,
                            onEditInput = {},
                            onSendMessage = {},
                            onLoadModels = { Result.success(emptyList()) },
                            onSelectModel = {},
                            onRetry = {},
                            onBack = {},
                            showsCompletionChecks = true,
                        )
                    }
                }
            }
        }
        composeRule.waitForIdle()
        return viewModel
    }

    private fun settle(viewModel: ProjectSessionViewModel) {
        testDispatcher.scheduler.runCurrent()
        composeRule.runOnIdle { shownState = viewModel.state.value }
        composeRule.waitForIdle()
    }

    private fun assertCardSays(vararg words: String) {
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("completion_check_cc_1"))
        words.forEach { composeRule.onAllNodesWithText(it).assertCountEquals(1) }
    }

    private fun assertWhole(words: String) {
        val layouts = mutableListOf<TextLayoutResult>()
        composeRule.onNode(hasText(words), useUnmergedTree = true)
            .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        val layout = layouts.single()
        val maxLineWidth = (0 until layout.lineCount).maxOf { layout.getLineRight(it) - layout.getLineLeft(it) }
        assertFalse(
            words,
            layout.didOverflowHeight || layout.multiParagraph.didExceedMaxLines || maxLineWidth > layout.size.width + 1f,
        )
    }

    private fun show(
        detail: ProjectSessionDetail,
        open: Boolean,
        fontScale: Float = 1f,
        dark: () -> Boolean = { false },
    ) {
        composeRule.setContent {
            CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale)) {
                AgentFlowTheme(darkTheme = dark()) {
                    Box(Modifier.width(360.dp).height(800.dp)) {
                        ProjectSessionScreen(
                            state = ProjectSessionUiState(
                                sessionId = "s-1",
                                session = detail.session,
                                messages = detail.messages,
                                completionChecks = detail.completionChecks,
                                automaticReturns = detail.automaticReturns,
                            ),
                            scope = MobileScope.MOBILE_READONLY.wire,
                            estopActive = false,
                            hostMode = HostMode.NORMAL,
                            onEditInput = {},
                            onSendMessage = {},
                            onLoadModels = { Result.success(emptyList()) },
                            onSelectModel = {},
                            onRetry = {},
                            onBack = {},
                            showsCompletionChecks = open,
                        )
                    }
                }
            }
        }
    }
}
