package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QueuedSessionMessage
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.core.model.SessionMessageTurnState
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.core.network.dto.SessionTurnDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.appendUnsentTextToDraft
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
class SessionQueuedCancelledTest {
    @get:Rule
    val compose = createComposeRule()

    private val json = Json { ignoreUnknownKeys = true }

    private fun savePng(hostView: View, fileName: String) {
        val dirProp = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val outDir = File(dirProp).apply { mkdirs() }
        val width = hostView.width.takeIf { it > 0 } ?: hostView.measuredWidth
        val height = hostView.height.takeIf { it > 0 } ?: hostView.measuredHeight
        if (width <= 0 || height <= 0) return
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        try {
            hostView.draw(Canvas(bitmap))
            FileOutputStream(File(outDir, fileName)).use { stream ->
                assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream))
            }
        } finally {
            bitmap.recycle()
        }
    }

    @Test
    fun mapperOrdersQueuedBelowReplyTracksCancelledAttachmentsAndUsesLastSentForChoices() {
        val dto = SessionDetailResponseDto(
            session = SessionDto(id = "s-1", status = "running", title = "대화"),
            turns = listOf(
                SessionTurnDto(id = "t-sent", status = "completed"),
                SessionTurnDto(id = "t-queued", status = "queued"),
                SessionTurnDto(id = "t-cancelled", status = "cancelled"),
            ),
            items = listOf(
                SessionItemDto(
                    sessionId = "s-1",
                    turnId = "t-queued",
                    position = 1,
                    item = json.parseToJsonElement("""{"id":"m-q","kind":"user_message","input":{"text":"줄 선 질문"}}"""),
                ),
                SessionItemDto(
                    sessionId = "s-1",
                    turnId = "t-sent",
                    position = 2,
                    item = json.parseToJsonElement("""{"id":"m-a","kind":"assistant_message","text":"이전 답변"}"""),
                ),
                SessionItemDto(
                    sessionId = "s-1",
                    turnId = "t-cancelled",
                    position = 3,
                    item = json.parseToJsonElement("""{"id":"m-c","kind":"user_message","input":{"text":"취소된 질문","attachments":[{"name":"shot.png"}]}}"""),
                ),
            ),
        )
        val detail = DeskMappers.mapSessionDetail(dto, "s-1")
        assertEquals(listOf("m-a", "m-c", "m-q"), detail.messages.map { it.messageId })
        assertEquals(SessionMessageTurnState.SENT, detail.messages[0].turnState)
        assertEquals(SessionMessageTurnState.CANCELLED, detail.messages[1].turnState)
        assertTrue(detail.messages[1].hasAttachments)
        assertEquals("취소된 질문", detail.messages[1].rawUserText)
        assertEquals(SessionMessageTurnState.QUEUED, detail.messages[2].turnState)

        val idleSession = detail.session.copy(status = "idle")
        val uiState = ProjectSessionUiState(
            sessionId = "s-1",
            session = idleSession,
            messages = detail.messages,
        )
        assertEquals(0, uiState.lastSentMessageIndex)
        assertEquals("m-a", uiState.lastSentMessage?.messageId)
        assertTrue(uiState.canSubmitChoice)
    }

    @Test
    fun mapperMarksUserMessageCancelledWhenItemStatusIsCancelledEvenIfTurnCompleted() {
        val dto = SessionDetailResponseDto(
            session = SessionDto(id = "s-item-cancel", status = "idle", title = "취소 상태"),
            turns = listOf(SessionTurnDto(id = "t-done", status = "completed")),
            items = listOf(
                SessionItemDto(
                    sessionId = "s-item-cancel",
                    turnId = "t-done",
                    position = 1,
                    item = json.parseToJsonElement(
                        """{"id":"m-item-cancel","kind":"user_message","status":"cancelled","input":{"text":"중단된 질문"}}""",
                    ),
                ),
            ),
        )
        val detail = DeskMappers.mapSessionDetail(dto, "s-item-cancel")
        assertEquals(SessionMessageTurnState.CANCELLED, detail.messages.single().turnState)
    }

    @Test
    fun submitChoiceUsesLastSentMessageIdAndCancelQueueRefreshes() = runTest {
        val testDispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(testDispatcher)
        try {
            val sentChoiceIds = mutableListOf<String?>()
            var loadCount = 0
            val repo = object : ProjectSessionRepository {
                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> {
                    loadCount += 1
                    return Result.success(
                        ProjectSessionDetail(
                            session = ProjectSessionSummary(sessionId = sessionId, projectId = "p-1", title = "T", status = "idle"),
                            messages = persistentListOf(
                                ProjectSessionMessage("m-assistant", BotChatRole.ASSISTANT, "선택하세요"),
                                ProjectSessionMessage("m-cancelled-tail", BotChatRole.USER, "취소 말", turnState = SessionMessageTurnState.CANCELLED),
                            ),
                            queuedMessages = persistentListOf(
                                QueuedSessionMessage(messageId = "q-1", text = "대기 말"),
                            ),
                        ),
                    )
                }
                override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> {
                    sentChoiceIds += null
                    return Result.success("turn-1")
                }
                override suspend fun sendMessage(
                    sessionId: String,
                    text: String,
                    selection: ChatModelOption?,
                    attachments: List<ChatAttachmentDraft>,
                    quoteRefs: List<QuoteRef>,
                    excludeMemoryIds: List<String>,
                    clientMessageId: String?,
                ): Result<String> {
                    sentChoiceIds += clientMessageId
                    return Result.success("turn-1")
                }
                override suspend fun cancelQueuedMessage(sessionId: String, messageId: String): Result<Unit> = Result.success(Unit)
                override suspend fun interruptSession(sessionId: String): Result<String> = Result.success("stopped")
                override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String) =
                    Result.failure<com.agentflow.mobile.core.model.SubagentStopResult>(UnsupportedOperationException())
                override suspend fun sendQueuedMessageNow(sessionId: String, messageId: String) = Result.success(Unit)
            }
            val vm = ProjectSessionViewModel(repository = repo)
            try {
                vm.openSession("s-choice")
                runCurrent()
                assertEquals(1, loadCount)

                vm.cancelQueuedMessage("q-1")
                runCurrent()
                assertEquals("cancelQueuedMessage must trigger refresh", 2, loadCount)

                vm.submitChoice("옵션 A")
                runCurrent()
                assertEquals(1, sentChoiceIds.size)
                assertEquals("m-assistant", vm.state.value.submittedChoiceMessageId)
            } finally {
                vm.closeSession("s-choice")
                runCurrent()
            }
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun appendUnsentTextPreservesExistingDraft() {
        assertEquals("새 말", appendUnsentTextToDraft("", "새 말"))
        assertEquals("쓰던 글\n새 말", appendUnsentTextToDraft("쓰던 글", "새 말"))
        assertEquals("쓰던 글", appendUnsentTextToDraft("쓰던 글", "   "))
    }

    @Test
    fun projectSessionRendersQueuedCancelledLightAndDarkAt320dp() {
        var editedDraft = "쓰던 글"
        var sentCount = 0
        var darkMode by mutableStateOf(false)
        var hostView: View? = null
        val messages = persistentListOf(
            ProjectSessionMessage("m-a", BotChatRole.ASSISTANT, "완료된 답변"),
            ProjectSessionMessage(
                messageId = "m-c-plain",
                role = BotChatRole.USER,
                content = "단순 취소",
                turnState = SessionMessageTurnState.CANCELLED,
                hasAttachments = false,
                rawUserText = "단순 취소",
            ),
            ProjectSessionMessage(
                messageId = "m-c-att",
                role = BotChatRole.USER,
                content = "첨부 취소\n[첨부: shot.png]",
                turnState = SessionMessageTurnState.CANCELLED,
                hasAttachments = true,
                rawUserText = "첨부 취소",
            ),
            ProjectSessionMessage(
                messageId = "m-q",
                role = BotChatRole.USER,
                content = "대기 질문",
                turnState = SessionMessageTurnState.QUEUED,
            ),
        )
        compose.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = darkMode) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-1",
                        projectName = "P",
                        session = ProjectSessionSummary(sessionId = "s-1", projectId = "p-1", title = "T", status = "idle"),
                        messages = messages,
                        inputText = editedDraft,
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = { editedDraft = it },
                    onSendMessage = { sentCount += 1 },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithText("아직 보내지 않았어요").assertIsDisplayed()
        compose.onNodeWithText("보내지 않은 말이에요.").assertIsDisplayed()
        compose.onNodeWithText("보내지 않은 말이에요. 첨부는 다시 골라 주세요.").assertIsDisplayed()
        compose.runOnIdle { hostView?.let { savePng(it, "queued-cancelled-light-320.png") } }
        compose.runOnIdle { darkMode = true }
        compose.waitForIdle()
        compose.runOnIdle { hostView?.let { savePng(it, "queued-cancelled-dark-320.png") } }
        compose.onAllNodesWithTag("session-msg-restore-button").assertCountEquals(2)
        compose.onAllNodesWithTag("session-msg-restore-button")[1].performClick()
        assertEquals("쓰던 글\n첨부 취소", editedDraft)
        assertEquals(0, sentCount)
    }

    @Test
    fun readonlyScopeShowsCancelledNoticeWithoutRestoreButtonAndActiveQueueCopy() {
        val messages = persistentListOf(
            ProjectSessionMessage("m-c", BotChatRole.USER, "취소 말", turnState = SessionMessageTurnState.CANCELLED),
            ProjectSessionMessage("m-q", BotChatRole.USER, "줄 선 말", turnState = SessionMessageTurnState.QUEUED),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-1",
                        projectName = "P",
                        session = ProjectSessionSummary(sessionId = "s-1", projectId = "p-1", title = "T", status = "running"),
                        messages = messages,
                        isSending = true,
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
                )
            }
        }
        compose.onNodeWithText("답변이 끝나면 이어서 볼게요").assertIsDisplayed()
        compose.onNodeWithText("보내지 않은 말이에요.").assertIsDisplayed()
        compose.onAllNodesWithTag("session-msg-restore-button").assertCountEquals(0)
    }
}
