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
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CompletionCheck
import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.CompletionCheckUsageFailure
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.ui.components.ComposerUsageSource
import com.agentflow.mobile.ui.components.LocalComposerUsage
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class CompletionCheckUsageScreenTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val asked = mutableListOf<String>()
    private var answer: suspend (String) -> Result<CompletionCheckUsage?> = { Result.success(null) }
    private var shown by mutableStateOf(state("s-1", returned("t-2")))
    private var isOpen by mutableStateOf(true)
    private var hostId by mutableStateOf("host")

    private fun returned(vararg turns: String) = CompletionCheck(
        id = "cc_1",
        state = "reported",
        status = "passed",
        returnedCount = turns.size,
        autoTurnIds = persistentListOf(*turns),
        afterMessageId = "a-1",
    )

    private fun state(session: String, check: CompletionCheck) = ProjectSessionUiState(
        sessionId = session,
        messages = persistentListOf(ProjectSessionMessage("a-1", BotChatRole.ASSISTANT, "고쳤어요")),
        completionChecks = persistentListOf(check),
    )

    private fun show(fontScale: Float = 1f) {
        composeRule.setContent {
            val source = ComposerUsageSource(
                hostId,
                "local",
                1L,
                readChecks = { id ->
                    asked += id
                    answer(id)
                },
            ) { Result.failure(IllegalStateException("offline")) }
            CompositionLocalProvider(
                LocalComposerUsage provides source,
                LocalDensity provides Density(LocalDensity.current.density, fontScale),
            ) {
                AgentFlowTheme(darkTheme = false) {
                    Box(Modifier.width(360.dp).height(800.dp)) {
                        ProjectSessionScreen(
                            state = shown,
                            scope = MobileScope.MOBILE_READONLY.wire,
                            estopActive = false,
                            hostMode = HostMode.NORMAL,
                            onEditInput = {},
                            onSendMessage = {},
                            onLoadModels = { Result.success(emptyList()) },
                            onSelectModel = {},
                            onRetry = {},
                            onBack = {},
                            showsCompletionChecks = isOpen,
                        )
                    }
                }
            }
        }
    }

    private fun assertCardSays(vararg words: String) {
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("completion_check_cc_1"))
        words.forEach { composeRule.onAllNodesWithText(it).assertCountEquals(1) }
    }

    private fun assertCardOmits(vararg words: String) =
        words.forEach { composeRule.onAllNodesWithText(it).assertCountEquals(0) }

    @Test
    fun theAmountIsReadWhenTheConversationOpensAndAgainOnlyWhenTheResultChanges() {
        answer = { Result.success(CompletionCheckUsage(1, 0, 9_100, 0.15)) }
        show()
        assertCardSays("토큰 9,100 · 약 $0.15")
        composeRule.runOnIdle {
            shown = shown.copy(
                messages = persistentListOf(
                    ProjectSessionMessage("a-1", BotChatRole.ASSISTANT, "고쳤어요"),
                    ProjectSessionMessage("a-2", BotChatRole.ASSISTANT, "다시 고쳤어요"),
                ),
            )
        }
        composeRule.waitForIdle()
        assertEquals(listOf("s-1"), asked)

        answer = { Result.success(CompletionCheckUsage(2, 0, 18_400, 0.31)) }
        composeRule.runOnIdle { shown = shown.copy(completionChecks = persistentListOf(returned("t-2", "t-3"))) }
        assertCardSays("토큰 18,400 · 약 $0.31")
        assertEquals(listOf("s-1", "s-1"), asked)
    }

    @Test
    fun aConversationWithoutAutomaticTurnsOrWithAClosedFeatureAsksForNothing() {
        shown = state("s-1", returned())
        show()
        assertCardSays("없음")
        composeRule.runOnIdle {
            isOpen = false
            shown = state("s-1", returned("t-2"))
        }
        composeRule.waitForIdle()
        assertEquals(emptyList<String>(), asked)
    }

    @Test
    fun aFailedReadKeepsTheConversationAndTheResult() {
        answer = { Result.failure(IllegalStateException("offline")) }
        show()
        assertCardSays("검사 통과", "모름", "사용량을 불러오지 못했어요.")
        assertCardOmits("불러오는 중…", "이 대화의 합계만 알 수 있어요.", "offline")
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("고쳤어요"))
    }

    @Test
    fun aRefusedReadShowsThePermissionReason() {
        val reason = "보기만 권한으로 연결된 기기에서는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요."
        answer = { Result.failure(CompletionCheckUsageFailure(reason)) }
        show()
        assertCardSays("모름", reason)
        assertCardOmits("사용량을 불러오지 못했어요.", "이 대화의 합계만 알 수 있어요.")
    }

    @Test
    fun aReadThatOnlyKnowsTheTotalSaysSo() {
        answer = { Result.success(null) }
        show()
        assertCardSays("모름", "이 대화의 합계만 알 수 있어요.")
        assertCardOmits("사용량을 불러오지 못했어요.")
    }

    @Test
    fun theConversationShowsWhileTheAmountHasNotArrived() {
        val pending = CompletableDeferred<Result<CompletionCheckUsage?>>()
        answer = { pending.await() }
        show()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("고쳤어요"))
        assertCardSays("검사 통과", "그동안 쓴 양", "불러오는 중…")
        assertCardOmits("모름", "이 대화의 합계만 알 수 있어요.")

        pending.complete(Result.success(CompletionCheckUsage(1, 0, 9_100, 0.15)))
        assertCardSays("토큰 9,100 · 약 $0.15")
        assertCardOmits("불러오는 중…")
    }

    @Test
    fun aLateAnswerDoesNotMoveToTheNextConversation() {
        assertLateAnswerIsDropped { shown = state("s-2", returned("t-9")) }
        assertEquals(listOf("s-1", "s-2"), asked)
    }

    @Test
    fun aLateAnswerDoesNotMoveToTheNextComputer() {
        assertLateAnswerIsDropped { hostId = "other-host" }
        assertEquals(listOf("s-1", "s-1"), asked)
    }

    private fun assertLateAnswerIsDropped(move: () -> Unit) {
        val answers = List(2) { CompletableDeferred<Result<CompletionCheckUsage?>>() }
        answer = { answers[asked.lastIndex].await() }
        show()
        assertCardSays("불러오는 중…")
        composeRule.runOnIdle(move)
        composeRule.waitForIdle()
        answers[0].complete(Result.success(CompletionCheckUsage(1, 0, 9_100, 0.15)))
        composeRule.waitForIdle()
        assertCardSays("불러오는 중…")
        assertCardOmits("토큰 9,100 · 약 $0.15")
        answers[1].complete(Result.success(CompletionCheckUsage(1, 0, 200)))
        assertCardSays("토큰 200")
    }

    @Test
    fun aShownAmountDoesNotStayInTheNextConversation() {
        answer = { id -> Result.success(CompletionCheckUsage(1, 0, 9_100, 0.15).takeIf { id == "s-1" }) }
        show()
        assertCardSays("토큰 9,100 · 약 $0.15")
        composeRule.runOnIdle { shown = state("s-2", returned("t-9")) }
        assertCardSays("모름")
    }

    @Test
    fun aProviderTheAppHasNeverSeenShowsTheWholeAmountWithLargeText() {
        val body = """{"session":{"id":"s-1","projectId":"proj-1","title":"대화","status":"idle","provider":"local-llm"},
            "turns":[],"items":[{"sessionId":"s-1","turnId":"t-1","position":1,"item":{"id":"cc_1","kind":"completion_check",
            "state":"reported","status":"passed","returnedCount":2,"maxReturns":3,"failures":[],"autoTurnIds":["t-2","t-3"]}}]}"""
        val dto = Json { ignoreUnknownKeys = true }.decodeFromString(SessionDetailResponseDto.serializer(), body)
        val detail = DeskMappers.mapSessionDetail(dto, "s-1")
        assertEquals("local-llm", detail.session.provider)
        shown = ProjectSessionUiState(
            sessionId = "s-1",
            session = detail.session,
            messages = persistentListOf(ProjectSessionMessage("a-1", BotChatRole.ASSISTANT, "고쳤어요")),
            completionChecks = detail.completionChecks,
        )
        answer = { Result.success(CompletionCheckUsage(2, 1, 18_400, 0.31)) }
        show(fontScale = 2f)
        assertCardSays("토큰 18,400 · 약 $0.31", "1개 턴은 모름")
        for (words in listOf("토큰 18,400 · 약 $0.31", "1개 턴은 모름")) {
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
    }

    @Test
    fun partialHistoryDoesNotAttributeSessionUsageToVisibleCheck() {
        answer = { Result.success(CompletionCheckUsage(1, 0, 9_100, 0.15)) }
        shown = state("s-1", returned("t-2")).copy(hasEarlierTurns = true)
        show()
        assertCardSays("이 대화의 합계만 알 수 있어요.", "모름")
        assertCardOmits("토큰 9,100 · 약 $0.15")
        assertEquals(emptyList<String>(), asked)
    }
}
