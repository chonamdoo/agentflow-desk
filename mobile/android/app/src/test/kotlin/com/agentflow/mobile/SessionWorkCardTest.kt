package com.agentflow.mobile

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionWorkRow
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.SessionMessageRow
import com.agentflow.mobile.ui.screens.SessionWorkMessage
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SessionWorkCardTest {
    @get:Rule
    val compose = createComposeRule()

    private fun show(message: ProjectSessionMessage) = compose.setContent {
        val density = LocalDensity.current
        CompositionLocalProvider(LocalDensity provides Density(density.density, fontScale = 2f)) {
            AgentFlowTheme {
                SessionWorkMessage(message) { SessionMessageRow(message, onChoiceSubmit = null) }
            }
        }
    }

    @Test
    fun workStaysFoldedAndOpensOneStepAtATime() {
        show(
            ProjectSessionMessage(
                messageId = "a1",
                role = BotChatRole.ASSISTANT,
                content = "끝났어요",
                work = persistentListOf(
                    SessionWorkRow(rowId = "c1", title = "명령 실행", status = "실패", summary = "ls", detail = "긴 출력", isFailed = true),
                    SessionWorkRow(rowId = "n1", title = "brand_new_kind", status = "waiting_on_moon"),
                ),
            ),
        )
        compose.onNodeWithText("작업 2건 · 실패 1건").assertIsDisplayed()
        compose.onNodeWithText("끝났어요").assertIsDisplayed()
        compose.onNodeWithText("명령 실행 · 실패").assertDoesNotExist()
        compose.onNodeWithTag("session_work_toggle").assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("brand_new_kind · waiting_on_moon").assertIsDisplayed()
        compose.onNodeWithText("긴 출력").assertDoesNotExist()
        compose.onNodeWithTag("session_work_row_c1").assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("긴 출력").assertIsDisplayed()
    }

    @Test
    @Config(qualifiers = "w320dp-h1400dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun largeTextOnANarrowPhoneGivesTheHeadlineItsOwnLine() {
        show(
            ProjectSessionMessage(
                messageId = "a1",
                role = BotChatRole.ASSISTANT,
                content = "끝",
                work = persistentListOf(
                    SessionWorkRow(rowId = "c1", title = "파일 수정", status = "적용됨"),
                    SessionWorkRow(rowId = "c2", title = "파일 추가", status = "적용됨"),
                    SessionWorkRow(rowId = "c3", title = "파일 수정", status = "실패", isFailed = true),
                ),
            ),
        )
        val headline = compose.onNodeWithText("작업 3건 · 실패 1건").assertIsDisplayed().getUnclippedBoundsInRoot()
        val toggle = compose.onNodeWithTag("session_work_toggle").assertHeightIsAtLeast(48.dp).getUnclippedBoundsInRoot()
        assertTrue("toggle shares the headline line", toggle.top >= headline.bottom)
        assertTrue("headline leaves the screen", headline.right <= 320.dp)
        assertTrue("toggle leaves the screen", toggle.right <= 320.dp)
    }

    @Test
    fun aMissingFileListIsNamedInTheHeadline() {
        show(
            ProjectSessionMessage(
                messageId = "a1",
                role = BotChatRole.ASSISTANT,
                content = "끝",
                work = persistentListOf(SessionWorkRow(rowId = "a1:file:more", title = "파일 기록 일부만 표시", isNote = true)),
            ),
        )
        compose.onNodeWithText("파일 기록이 일부 빠졌습니다").assertIsDisplayed()
        compose.onNodeWithText("작업 0건").assertDoesNotExist()
    }

    @Test
    fun theHomeConversationShowsAStoppedAnswersFilesWithoutAnEmptyLine() {
        val detail = ProjectSessionDetail(
            session = ProjectSessionSummary(sessionId = "sess-orch-1", projectId = "", title = "홈", status = "idle"),
            messages = persistentListOf(
                ProjectSessionMessage(messageId = "u1", role = BotChatRole.USER, content = "해 줘"),
                ProjectSessionMessage(
                    messageId = "work-a1",
                    role = BotChatRole.SYSTEM,
                    content = "",
                    work = persistentListOf(SessionWorkRow(rowId = "a1:file:0", title = "파일 추가", status = "적용됨", summary = "a.kt")),
                ),
            ),
        )
        val state = BriefingReducer.messagesLoaded(BriefingUiState(), detail)
        assertFalse(state.canSubmitChoice)
        assertTrue(state.copy(messages = state.messages.map { it.copy(displayText = "골라 주세요") }).canSubmitChoice)
        compose.setContent {
            AgentFlowTheme {
                BriefingScreen(
                    home = HomeUiState(
                        activeHost = HostProfile(
                            id = "host-1",
                            displayName = "Studio Mac",
                            baseUrl = "http://127.0.0.1:19129",
                            transportKind = TailscaleTransportKind.LAN_FALLBACK,
                            scope = "mobile:standard",
                        ),
                        snapshot = DeskSnapshot(
                            serverVersion = "0.7.14",
                            generatedAt = "2026-12-23T00:00:00Z",
                            estop = EstopState(active = false),
                            bots = emptyList(),
                            approvals = emptyList(),
                            rooms = emptyList(),
                            boardCards = emptyList(),
                            notifications = emptyList(),
                            evidence = emptyList(),
                            orchestratorSessionId = "sess-orch-1",
                        ),
                    ),
                    state = state,
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = false,
                    nowMs = 1_734_000_000_000L,
                    onEdit = {},
                    onSend = {},
                    onRetry = {},
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenPairing = {},
                    onOpenApprovals = {},
                    activeScope = "mobile:standard",
                )
            }
        }
        compose.onNodeWithText("작업 1건").assertIsDisplayed()
        compose.onAllNodesWithTag("home_assistant_prose").assertCountEquals(0)
        compose.onNodeWithText("다음에 할 일 정리하기").assertDoesNotExist()
    }

    @Test
    fun anAnswerWithoutWorkHasNoCard() {
        show(ProjectSessionMessage(messageId = "a1", role = BotChatRole.ASSISTANT, content = "안녕"))
        compose.onNodeWithText("안녕").assertIsDisplayed()
        compose.onNodeWithTag("session_work_card").assertDoesNotExist()
    }
}
