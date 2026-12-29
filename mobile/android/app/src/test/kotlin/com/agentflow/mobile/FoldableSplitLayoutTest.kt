package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDock
import com.agentflow.mobile.core.designsystem.components.nara.NaraQuestionDockState
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.A2UiExpressQuestionParser
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionQuestionOption
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionParityUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toPersistentMap
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w840dp-h900dp-xhdpi")
class FoldableSplitLayoutTest {
    @get:Rule
    val compose = createComposeRule()

    private fun sampleMultiQuestion(requestId: String = "req-fold"): SessionUserQuestion =
        SessionUserQuestion(
            requestId = requestId,
            status = "in_progress",
            questions = persistentListOf(
                SessionQuestion(
                    id = "q0",
                    question = "어느 순서로 진행할까요?",
                    options = persistentListOf(
                        SessionQuestionOption("q0_o0", "폴더블 레이아웃 먼저", "가장 큰 잘림부터 수정"),
                        SessionQuestionOption("q0_o1", "키보드 전환 먼저", "회전과 분할 창 검증"),
                        SessionQuestionOption("q0_o2", "둘 다 함께 점검", "한 번에 실측 확인"),
                    ),
                    multiSelect = false,
                    allowFreeText = true,
                ),
                SessionQuestion(
                    id = "q1",
                    question = "검증할 폭을 고르세요",
                    options = persistentListOf(
                        SessionQuestionOption("q1_o0", "280dp · 320dp"),
                        SessionQuestionOption("q1_o1", "512dp · 600dp"),
                        SessionQuestionOption("q1_o2", "720dp · 840dp"),
                    ),
                    multiSelect = true,
                    allowFreeText = true,
                ),
            ),
        )

    private fun boundsOf(tag: String): DpRect? {
        if (compose.onAllNodesWithTag(tag, useUnmergedTree = true).fetchSemanticsNodes().isEmpty()) {
            return null
        }
        return compose.onNodeWithTag(tag, useUnmergedTree = true).getUnclippedBoundsInRoot()
    }

    private fun checkBoundsIssue(name: String, rect: DpRect?, maxW: Dp, maxH: Dp, issues: MutableList<String>, minH: Float = 20f, minW: Float = 20f) {
        if (rect == null) {
            issues.add("$name:MISSING")
            return
        }
        if (rect.left.value < -1f) issues.add("$name:left<0(${rect.left.value})")
        if (rect.top.value < -1f) issues.add("$name:top<0(${rect.top.value})")
        if (rect.right.value > maxW.value + 1f) issues.add("$name:right>${maxW.value}(${rect.right.value})")
        if (rect.bottom.value > maxH.value + 1f) issues.add("$name:bottom>${maxH.value}(${rect.bottom.value})")
        if (rect.width.value < minW) issues.add("$name:w<$minW(${rect.width.value})")
        if (rect.height.value < minH) issues.add("$name:h<$minH(${rect.height.value})")
    }

    @Test
    fun questionAndComposerFitSplitViewports() {
        val viewports = listOf(
            280 to 640,
            320 to 640,
            360 to 740,
            512 to 680,
            600 to 720,
            720 to 840,
            840 to 720,
            640 to 280,
            667 to 320,
            512 to 300,
            720 to 340,
            840 to 360,
            360 to 320,
            280 to 300,
        )
        var widthDp by mutableStateOf(360)
        var heightDp by mutableStateOf(740)
        val question = sampleMultiQuestion("req-fold")
        val source = A2UiExpressQuestionParser.fromSessionUserQuestion(question)

        var composerDraft by mutableStateOf("추가 질문 초안입니다 한글 입력 확인용")
        val longQuestionDraft = "긴 직접 입력 테스트 ".repeat(10).trim()
        var dockStates by mutableStateOf(mapOf(
            source.key to NaraQuestionDockState(
                source = source,
                currentIndex = 1,
                typedByIndex = mapOf(0 to longQuestionDraft, 1 to longQuestionDraft),
            ),
        ))

        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.size(widthDp.dp, heightDp.dp)) {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = "s-fold",
                            session = ProjectSessionSummary("s-fold", "p1", "폴더블 테스트", "running"),
                            messages = persistentListOf(
                                ProjectSessionMessage(
                                    messageId = "m-1",
                                    role = BotChatRole.ASSISTANT,
                                    content = "진행 방법을 알려 주세요",
                                    userQuestion = question,
                                ),
                            ),
                            inputText = composerDraft,
                        ),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = { composerDraft = it },
                        onSendMessage = {},
                        onInterrupt = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        sideChatAvailable = true,
                        providerSupportsReadOnly = true,
                        parityState = SessionParityUiState(
                            sessionId = "s-fold",
                            writable = true,
                            questionDockStates = dockStates.toPersistentMap(),
                        ),
                        onUpdateQuestionDockState = { k, v -> dockStates = dockStates + (k to v) },
                        onAnswerQuestion = { _, _ -> },
                    )
                }
            }
        }

        val allFailures = mutableListOf<String>()
        for ((w, h) in viewports) {
            compose.runOnIdle {
                widthDp = w
                heightDp = h
            }
            compose.waitForIdle()
            val dock = boundsOf("nara-question-dock-req-fold")
            val qComposer = boundsOf("nara-question-composer-req-fold")
            val qInput = boundsOf("session-question-text-req-fold-q1")
            val qPrev = boundsOf("nara-question-prev-req-fold")
            val qStop = boundsOf("nara-question-stop-req-fold")
            val qSubmit = boundsOf("session-question-submit-req-fold")
            val cContainer = boundsOf("composer-container")
            val cInput = boundsOf("composer-input")
            val cContext = boundsOf("composer-context-row")
            val cPlus = boundsOf("composer-plus-button")
            val cPrimary = boundsOf("composer-primary-action")
            val issues = mutableListOf<String>()
            checkBoundsIssue("dock", dock, w.dp, h.dp, issues, minH = 44f, minW = 100f)
            checkBoundsIssue("qComposer", qComposer, w.dp, h.dp, issues, minH = 20f, minW = 60f)
            checkBoundsIssue("qInput", qInput, w.dp, h.dp, issues, minH = 16f, minW = 40f)
            checkBoundsIssue("qPrev", qPrev, w.dp, h.dp, issues, minH = 36f, minW = 30f)
            checkBoundsIssue("qStop", qStop, w.dp, h.dp, issues, minH = 36f, minW = 36f)
            checkBoundsIssue("qSubmit", qSubmit, w.dp, h.dp, issues, minH = 36f, minW = 44f)
            checkBoundsIssue("cContainer", cContainer, w.dp, h.dp, issues, minH = 60f, minW = 100f)
            checkBoundsIssue("cInput", cInput, w.dp, h.dp, issues, minH = 16f, minW = 60f)
            checkBoundsIssue("cContext", cContext, w.dp, h.dp, issues, minH = 36f, minW = 100f)
            checkBoundsIssue("cPlus", cPlus, w.dp, h.dp, issues, minH = 36f, minW = 36f)
            checkBoundsIssue("cPrimary", cPrimary, w.dp, h.dp, issues, minH = 36f, minW = 36f)
            if (dock != null && cContainer != null && dock.bottom.value > cContainer.top.value + 1f) {
                issues.add("overlap_dock_composer(${dock.bottom.value}>${cContainer.top.value})")
            }
            if (qPrev != null && qStop != null && qPrev.right.value > qStop.left.value + 1f) {
                issues.add("overlap_prev_stop(${qPrev.right.value}>${qStop.left.value})")
            }
            if (qStop != null && qSubmit != null && qStop.right.value > qSubmit.left.value + 1f) {
                issues.add("overlap_stop_submit(${qStop.right.value}>${qSubmit.left.value})")
            }
            if (qComposer != null && qPrev != null && qComposer.top.value < qPrev.bottom.value - 1f && qComposer.bottom.value > qPrev.top.value + 1f && qComposer.right.value > qPrev.left.value + 1f) {
                issues.add("overlap_qComposer_prev(${qComposer.right.value}>${qPrev.left.value})")
            }
            if (dock != null && qSubmit != null && qSubmit.bottom.value > dock.bottom.value + 0.5f) {
                issues.add("clip_qSubmit_bottom(${qSubmit.bottom.value}>${dock.bottom.value})")
            }
            if (dock != null && qPrev != null && qPrev.bottom.value > dock.bottom.value + 0.5f) {
                issues.add("clip_qPrev_bottom(${qPrev.bottom.value}>${dock.bottom.value})")
            }
            if (dock != null && qStop != null && qStop.bottom.value > dock.bottom.value + 0.5f) {
                issues.add("clip_qStop_bottom(${qStop.bottom.value}>${dock.bottom.value})")
            }
            val qHeader = boundsOf("nara-question-collapse-req-fold")
            if (dock != null && qHeader != null && qHeader.top.value < dock.top.value - 0.5f) {
                issues.add("clip_qHeader_top(${qHeader.top.value}<${dock.top.value})")
            }
            if (issues.isNotEmpty()) {
                allFailures.add("${w}x${h}: $issues")
            }
        }
        assertTrue("Dual layout issues found:\n${allFailures.joinToString("\n")}", allFailures.isEmpty())
    }

    @Test
    fun questionAndChatDraftsStaySeparateAcrossRotation() {
        val question = sampleMultiQuestion("req-ime")
        val source = A2UiExpressQuestionParser.fromSessionUserQuestion(question)
        var dockState by mutableStateOf(NaraQuestionDockState(source))
        var composerDraft by mutableStateOf("별도 입력창 한글 초안")
        var widthDp by mutableStateOf(280)
        var heightDp by mutableStateOf(640)
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.size(widthDp.dp, heightDp.dp)) {
                    Column(Modifier.fillMaxSize()) {
                        NaraQuestionDock(
                            state = dockState,
                            onStateChange = { dockState = it },
                            onSubmit = {},
                            availableHeight = (heightDp * 0.6f).dp,
                            isPhone = widthDp < 600,
                            onStop = {},
                        )
                        com.agentflow.mobile.ui.components.UnifiedChatComposer(
                            value = composerDraft,
                            placeholder = "이어서 시키기",
                            canSend = true,
                            isSending = false,
                            onEdit = { composerDraft = it },
                            onSend = {},
                            onOpenPlus = {},
                        )
                    }
                }
            }
        }
        val q0Input = compose.onNodeWithTag("session-question-text-req-ime-q0")
        q0Input.performClick()
        q0Input.performTextInput("첫번째질문초안")
        compose.waitForIdle()
        compose.onNodeWithTag("session-question-submit-req-ime").performClick()
        compose.waitForIdle()
        val q1Input = compose.onNodeWithTag("session-question-text-req-ime-q1")
        q1Input.performClick()
        q1Input.performTextInput("두번째질문초안")
        compose.waitForIdle()
        compose.runOnIdle {
            widthDp = 840
            heightDp = 360
        }
        compose.waitForIdle()
        compose.onNodeWithTag("nara-question-prev-req-ime").performClick()
        compose.waitForIdle()
        assertTrue(dockState.typedByIndex[0] == "첫번째질문초안")
        assertTrue(dockState.typedByIndex[1] == "두번째질문초안")
        assertTrue(composerDraft == "별도 입력창 한글 초안")
    }
}
