package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.SubagentStopResult
import com.agentflow.mobile.core.model.appendQuotedReply
import com.agentflow.mobile.core.model.formatReplyQuote
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.resolveStartupDestination
import com.agentflow.mobile.ui.components.ChatAttachmentSheet
import com.agentflow.mobile.ui.components.SideChatSheetBody
import com.agentflow.mobile.ui.screens.SessionMessageRow
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class SideChatAndReplyQuoteTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun quoteHelperTruncatesAt280CharsAndAppendsBelowDraft() {
        val longReply = "가".repeat(300)
        val quote = formatReplyQuote(longReply)
        assertTrue(quote.startsWith("> "))
        assertTrue(quote.endsWith("…"))
        assertEquals(283, quote.length)

        val appended = appendQuotedReply("쓰던 글", "첫 줄\n둘째 줄")
        assertEquals("쓰던 글\n\n> 첫 줄\n> 둘째 줄", appended)
    }

    @Test
    fun startupRestoreSkipsSideChatSessionsWhileKeepingThemInList() {
        val normal = ProjectSessionSummary("s-main", "p1", "메인 대화", "idle", updatedAtEpochMs = 100L)
        val side = ProjectSessionSummary(
            sessionId = "s-side",
            projectId = "p1",
            title = "잠깐 질문",
            status = "idle",
            updatedAtEpochMs = 999L,
            parentSessionId = "s-main",
            forkKind = "side_chat",
        )
        val project = RegisteredProject("p1", "프로젝트", sessions = persistentListOf(normal, side))
        val target = resolveStartupDestination(listOf(project), null)
        assertEquals(AppDestination.ProjectSession("s-main", "프로젝트"), target)
        assertEquals(2, project.sessions.size)
    }

    @Test
    fun sideChatViewModelCreatesChildWithoutParentSendAndKeepsDraftOnFailure() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        try {
            runTest(dispatcher) {
                val sentParent = mutableListOf<String>()
                var failNext = true
                val parentSummary = ProjectSessionSummary("p-sess", "proj-1", "원래 대화", "running")
                val childSummary = ProjectSessionSummary(
                    sessionId = "c-sess",
                    projectId = "proj-1",
                    title = "원인 확인",
                    status = "idle",
                    parentSessionId = "p-sess",
                    forkKind = "side_chat",
                )
                val repo = object : ProjectSessionRepository {
                    override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                        if (sessionId == "p-sess") {
                            Result.success(ProjectSessionDetail(session = parentSummary))
                        } else {
                            Result.success(
                                ProjectSessionDetail(
                                    session = childSummary,
                                    messages = persistentListOf(
                                        ProjectSessionMessage("u1", BotChatRole.USER, "원인 확인"),
                                        ProjectSessionMessage("a1", BotChatRole.ASSISTANT, "타임아웃입니다."),
                                    ),
                                ),
                            )
                        }

                    override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?) =
                        Result.success(sessionId.also { if (it == "p-sess") sentParent += text })

                    override suspend fun sendMessage(
                        sessionId: String,
                        text: String,
                        selection: ChatModelOption?,
                        attachments: List<ChatAttachmentDraft>,
                        quoteRefs: List<QuoteRef>,
                        excludeMemoryIds: List<String>,
                        clientMessageId: String?,
                    ) = sendMessage(sessionId, text, selection)

                    override suspend fun interruptSession(sessionId: String) = Result.success("ok")
                    override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String): Result<SubagentStopResult> =
                        Result.failure(UnsupportedOperationException())

                    override suspend fun createSideChat(parentSessionId: String, question: String): Result<ProjectSessionSummary> =
                        if (failNext) {
                            Result.failure(IllegalStateException("잠깐 물어보기를 보내지 못했어요"))
                        } else {
                            Result.success(childSummary)
                        }
                }

                val vm = ProjectSessionViewModel(repo)
                vm.openSession("p-sess")
                try {
                    runCurrent()
                    vm.editInput("원래 입력 초안")

                    vm.openSideChat()
                    vm.editSideChatDraft("원인 확인")
                    vm.sendSideChatQuestion()
                    runCurrent()

                    assertEquals("원인 확인", vm.state.value.sideChat.draft)
                    assertEquals("잠깐 물어보기를 보내지 못했어요", vm.state.value.sideChat.errorMessage)
                    assertEquals("원래 입력 초안", vm.state.value.inputText)
                    assertTrue(sentParent.isEmpty())

                    failNext = false
                    vm.sendSideChatQuestion()
                    runCurrent()

                    assertEquals("c-sess", vm.state.value.sideChat.activeChildSessionId)
                    assertEquals("", vm.state.value.sideChat.draft)
                    assertEquals("원래 입력 초안", vm.state.value.inputText)
                    assertTrue(sentParent.isEmpty())
                    assertEquals(listOf("c-sess"), vm.state.value.sideChat.history.map { it.sessionId })

                    vm.closeSideChat()
                    assertFalse(vm.state.value.sideChat.isOpen)
                    vm.openSideChat()
                    runCurrent()
                    assertEquals("타임아웃입니다.", vm.state.value.sideChat.messages.last().content)
                } finally {
                    vm.closeSession("p-sess")
                    vm.resetConnection()
                }
            }
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun sideChatPollsUntilChildIdleCancelsOnCloseAndMergesPrefillWithExistingDraft() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        try {
            runTest(dispatcher) {
                var childPolls = 0
                val parentSummary = ProjectSessionSummary("p-sess", "proj-1", "원래 대화", "idle")
                val childRunning = ProjectSessionSummary(
                    sessionId = "c-poll",
                    projectId = "proj-1",
                    title = "폴링 질문",
                    status = "running",
                    parentSessionId = "p-sess",
                    forkKind = "side_chat",
                )
                val repo = object : ProjectSessionRepository {
                    override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                        if (sessionId == "p-sess") {
                            Result.success(ProjectSessionDetail(session = parentSummary))
                        } else {
                            childPolls += 1
                            val done = childPolls >= 2
                            Result.success(
                                ProjectSessionDetail(
                                    session = childRunning.copy(status = if (done) "idle" else "running"),
                                    messages = if (done) {
                                        persistentListOf(
                                            ProjectSessionMessage("u1", BotChatRole.USER, "폴링 질문"),
                                            ProjectSessionMessage("a1", BotChatRole.ASSISTANT, "비동기 답변 도착"),
                                        )
                                    } else {
                                        persistentListOf(ProjectSessionMessage("u1", BotChatRole.USER, "폴링 질문"))
                                    },
                                ),
                            )
                        }

                    override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?) = Result.success("ok")
                    override suspend fun sendMessage(
                        sessionId: String,
                        text: String,
                        selection: ChatModelOption?,
                        attachments: List<ChatAttachmentDraft>,
                        quoteRefs: List<QuoteRef>,
                        excludeMemoryIds: List<String>,
                        clientMessageId: String?,
                    ) = Result.success("ok")

                    override suspend fun interruptSession(sessionId: String) = Result.success("ok")
                    override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String): Result<SubagentStopResult> =
                        Result.failure(UnsupportedOperationException())

                    override suspend fun createSideChat(parentSessionId: String, question: String) = Result.success(childRunning)
                }

                val vm = ProjectSessionViewModel(repo, activePollIntervalMs = 500L)
                vm.openSession("p-sess")
                try {
                    runCurrent()

                    vm.openSideChat("쓰던 질문")
                    vm.openSideChat("> 인용 문장")
                    assertEquals("쓰던 질문\n\n> 인용 문장", vm.state.value.sideChat.draft)

                    vm.sendSideChatQuestion()
                    runCurrent()
                    assertEquals(1, childPolls)
                    assertEquals(1, vm.state.value.sideChat.messages.size)

                    advanceTimeBy(500L)
                    runCurrent()
                    assertEquals(2, childPolls)
                    assertEquals("비동기 답변 도착", vm.state.value.sideChat.messages.last().content)

                    val pollsAfterDone = childPolls
                    advanceTimeBy(2_000L)
                    runCurrent()
                    assertEquals(pollsAfterDone, childPolls)

                    vm.closeSideChat()
                } finally {
                    vm.closeSession("p-sess")
                    vm.resetConnection()
                }
            }
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun attachmentSheetRespectsCapabilityAndReadOnlyFlag() {
        var show by mutableStateOf(false)
        var enabled by mutableStateOf(false)
        var subtitle by mutableStateOf("이 AI는 읽기 전용 모드를 지원하지 않아 잠깐 물어보기를 쓸 수 없어요.")

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ChatAttachmentSheet(
                    onDismiss = {},
                    onTakePhoto = {},
                    onPickPhoto = {},
                    onPickFile = {},
                    showSideChat = show,
                    sideChatEnabled = enabled,
                    sideChatSubtitle = subtitle,
                    onOpenSideChat = {},
                )
            }
        }

        compose.onAllNodesWithTag("composer-side-chat-option").assertCountEquals(0)
        compose.runOnIdle { show = true }
        compose.onNodeWithTag("composer-side-chat-option").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithText(subtitle).assertIsDisplayed()
        compose.onAllNodesWithText("PM 대화에 알려 주기", substring = true).assertCountEquals(0)
    }

    @Test
    fun assistantMoreMenuHasOnlyQuoteAndSideChatWith44dpTargetAndHidesOnUserAndError() {
        var quoted = ""
        val assistantMsg = ProjectSessionMessage("m-a", BotChatRole.ASSISTANT, "핵심 답변 내용")
        val userMsg = ProjectSessionMessage("m-u", BotChatRole.USER, "내 질문")
        val errorMsg = ProjectSessionMessage("m-e", BotChatRole.ASSISTANT, "오류 발생", isError = true)

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                androidx.compose.foundation.layout.Column {
                    SessionMessageRow(
                        message = assistantMsg,
                        onChoiceSubmit = null,
                        onFollowUpQuote = { quoted = appendQuotedReply("원래 글", it) },
                        onSideChatQuote = {},
                    )
                    SessionMessageRow(message = userMsg, onChoiceSubmit = null, onFollowUpQuote = {}, onSideChatQuote = {})
                    SessionMessageRow(message = errorMsg, onChoiceSubmit = null, onFollowUpQuote = {}, onSideChatQuote = {})
                }
            }
        }

        compose.onAllNodesWithTag("assistant-msg-more-m-u").assertCountEquals(0)
        compose.onAllNodesWithTag("assistant-msg-more-m-e").assertCountEquals(0)
        val moreBounds = compose.onNodeWithTag("assistant-msg-more-m-a").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue((moreBounds.bottom - moreBounds.top) >= 44.dp)

        compose.onNodeWithTag("assistant-msg-more-m-a").performClick()
        compose.onNodeWithText("이 답변으로 이어 묻기").assertIsDisplayed().performClick()
        assertEquals("원래 글\n\n> 핵심 답변 내용", quoted)
    }

    @Test
    fun runningParentPollDuringSideChatCreateAndFollowUpDoesNotStickAndShowsAnswer() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        try {
            runTest(dispatcher) {
                var childAnswered = false
                var createdCount = 0
                val clientMessageIds = mutableListOf<String?>()
                val parentRunning = ProjectSessionSummary("p-run", "proj-1", "원래 대화", "running")
                val childSummary = ProjectSessionSummary(
                    sessionId = "c-1",
                    projectId = "proj-1",
                    title = "겹친 질문",
                    status = "running",
                    parentSessionId = "p-run",
                    forkKind = "side_chat",
                )
                val repo = object : ProjectSessionRepository {
                    override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                        if (sessionId == "p-run") {
                            Result.success(ProjectSessionDetail(session = parentRunning))
                        } else {
                            val msgs = mutableListOf(ProjectSessionMessage("u-1", BotChatRole.USER, "질문"))
                            if (childAnswered) {
                                msgs += ProjectSessionMessage("a-1", BotChatRole.ASSISTANT, "긴 답변 완료")
                            }
                            Result.success(
                                ProjectSessionDetail(
                                    session = childSummary.copy(status = if (childAnswered) "idle" else "running"),
                                    messages = msgs.toImmutableList(),
                                ),
                            )
                        }

                    override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?) =
                        Result.success(sessionId)

                    override suspend fun sendMessage(
                        sessionId: String,
                        text: String,
                        selection: ChatModelOption?,
                        attachments: List<ChatAttachmentDraft>,
                        quoteRefs: List<QuoteRef>,
                        excludeMemoryIds: List<String>,
                        clientMessageId: String?,
                    ): Result<String> {
                        delay(2_500L)
                        clientMessageIds += clientMessageId
                        childAnswered = true
                        return Result.success(sessionId)
                    }

                    override suspend fun interruptSession(sessionId: String) = Result.success("ok")
                    override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String): Result<SubagentStopResult> =
                        Result.failure(UnsupportedOperationException())

                    override suspend fun createSideChat(parentSessionId: String, question: String): Result<ProjectSessionSummary> {
                        delay(2_500L)
                        createdCount += 1
                        return Result.success(childSummary)
                    }
                }

                val vm = ProjectSessionViewModel(repo, activePollIntervalMs = 500L)
                vm.openSession("p-run")
                try {
                    runCurrent()
                    vm.openSideChat()
                    vm.editSideChatDraft("질문")
                    vm.sendSideChatQuestion()
                    advanceTimeBy(3_000L)
                    runCurrent()

                    assertEquals(1, createdCount)
                    assertFalse(vm.state.value.sideChat.isSending)
                    assertEquals("c-1", vm.state.value.sideChat.activeChildSessionId)

                    vm.editSideChatDraft("이어 묻기")
                    vm.sendSideChatQuestion()
                    advanceTimeBy(4_000L)
                    runCurrent()

                    assertFalse(vm.state.value.sideChat.isSending)
                    assertEquals(1, clientMessageIds.size)
                    assertNotNull(clientMessageIds.single())
                    assertEquals("긴 답변 완료", vm.state.value.sideChat.messages.last().content)
                } finally {
                    vm.closeSession("p-run")
                    vm.resetConnection()
                }
            }
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun switchingSideChatDuringSendOrCreateDoesNotMixMessagesOrHijackSelection() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        try {
            runTest(dispatcher) {
                val repo = object : ProjectSessionRepository {
                    override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = when (sessionId) {
                        "p-1" -> Result.success(ProjectSessionDetail(session = ProjectSessionSummary("p-1", "proj", "부모", "idle")))
                        else -> Result.success(
                            ProjectSessionDetail(
                                session = ProjectSessionSummary(sessionId, "proj", sessionId, "idle", parentSessionId = "p-1", forkKind = "side_chat"),
                                messages = persistentListOf(ProjectSessionMessage("m-$sessionId", BotChatRole.ASSISTANT, "기존 $sessionId")),
                            ),
                        )
                    }

                    override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?) =
                        Result.success(sessionId)

                    override suspend fun sendMessage(
                        sessionId: String,
                        text: String,
                        selection: ChatModelOption?,
                        attachments: List<ChatAttachmentDraft>,
                        quoteRefs: List<QuoteRef>,
                        excludeMemoryIds: List<String>,
                        clientMessageId: String?,
                    ): Result<String> {
                        delay(500L)
                        return Result.success(sessionId)
                    }

                    override suspend fun interruptSession(sessionId: String) = Result.success("ok")
                    override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String): Result<SubagentStopResult> =
                        Result.failure(UnsupportedOperationException())

                    override suspend fun createSideChat(parentSessionId: String, question: String): Result<ProjectSessionSummary> {
                        delay(500L)
                        return Result.success(ProjectSessionSummary("c-new", "proj", "새 질문", "idle", parentSessionId = "p-1", forkKind = "side_chat"))
                    }
                }

                val vm = ProjectSessionViewModel(repo)
                vm.openSession("p-1")
                try {
                    runCurrent()
                    vm.syncSideChatHistory(
                        listOf(
                            ProjectSessionSummary("c1", "proj", "활성", "idle", parentSessionId = "p-1", forkKind = "side_chat"),
                            ProjectSessionSummary("c-arch", "proj", "보관", "archived", parentSessionId = "p-1", forkKind = "side_chat"),
                        ),
                    )
                    assertEquals(listOf("c1"), vm.state.value.sideChat.history.map { it.sessionId })

                    vm.openSideChat()
                    vm.selectSideChat("c1")
                    runCurrent()
                    vm.editSideChatDraft("c1에 보낸 글")
                    vm.sendSideChatQuestion()
                    runCurrent()
                    vm.selectSideChat("c2")
                    runCurrent()
                    advanceTimeBy(1_000L)
                    runCurrent()

                    assertEquals("c2", vm.state.value.sideChat.activeChildSessionId)
                    assertFalse(vm.state.value.sideChat.messages.any { it.content == "c1에 보낸 글" })

                    vm.startNewSideChatQuestion()
                    vm.editSideChatDraft("새 질문 내용")
                    vm.sendSideChatQuestion()
                    runCurrent()
                    vm.selectSideChat("c2")
                    runCurrent()
                    advanceTimeBy(1_000L)
                    runCurrent()

                    assertEquals("c2", vm.state.value.sideChat.activeChildSessionId)
                    assertTrue(vm.state.value.sideChat.history.any { it.sessionId == "c-new" })
                    assertFalse(vm.state.value.sideChat.messages.any { it.content == "새 질문 내용" })
                } finally {
                    vm.closeSession("p-1")
                    vm.resetConnection()
                }
            }
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun sideChatSheetShowsFullLongAnswerAndErrorLabel() {
        val tail = "끝까지 보이는 문장"
        val longAnswer = ("긴 답변 줄입니다.\n").repeat(20) + tail
        val messages = listOf(
            ProjectSessionMessage("u1", BotChatRole.USER, "질문 내용"),
            ProjectSessionMessage("a1", BotChatRole.ASSISTANT, longAnswer),
            ProjectSessionMessage("e1", BotChatRole.SYSTEM, "실패 사유입니다", isError = true),
        ).toImmutableList()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                SideChatSheetBody(
                    draft = "",
                    activeChildSessionId = "c1",
                    messages = messages,
                    history = persistentListOf(),
                    isSending = false,
                    errorMessage = null,
                    onEditDraft = {},
                    onSelectHistory = {},
                    onNewQuestion = {},
                )
            }
        }
        compose.onNodeWithText("오류").assertExists()
        compose.onNodeWithText(tail, substring = true).assertExists()
    }

    @Test
    fun closeAndReopenSameSessionResetsSideChatSendingAndResumesChildPolling() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        try {
            runTest(dispatcher) {
                val parent = ProjectSessionSummary("p1", "proj", "부모", "idle")
                var deliverAnswer = false
                val repo = object : ProjectSessionRepository {
                    override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                        if (sessionId == "c1") {
                            val msgs = if (deliverAnswer) {
                                persistentListOf(
                                    ProjectSessionMessage("u1", BotChatRole.USER, "재개 질문"),
                                    ProjectSessionMessage("a1", BotChatRole.ASSISTANT, "재개 후 도착한 답"),
                                )
                            } else {
                                persistentListOf(ProjectSessionMessage("u1", BotChatRole.USER, "재개 질문"))
                            }
                            Result.success(
                                ProjectSessionDetail(
                                    session = ProjectSessionSummary(
                                        "c1",
                                        "proj",
                                        "재개 질문",
                                        if (deliverAnswer) "idle" else "running",
                                        parentSessionId = "p1",
                                        forkKind = "side_chat",
                                    ),
                                    messages = msgs,
                                ),
                            )
                        } else {
                            Result.success(ProjectSessionDetail(session = parent, messages = persistentListOf()))
                        }

                    override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?) =
                        Result.success(sessionId)

                    override suspend fun sendMessage(
                        sessionId: String,
                        text: String,
                        selection: ChatModelOption?,
                        attachments: List<ChatAttachmentDraft>,
                        quoteRefs: List<QuoteRef>,
                        excludeMemoryIds: List<String>,
                        clientMessageId: String?,
                    ): Result<String> {
                        delay(5_000L)
                        return Result.success("accepted")
                    }

                    override suspend fun interruptSession(sessionId: String) = Result.success("ok")
                    override suspend fun stopSubagent(sessionId: String, itemId: String, controlId: String): Result<SubagentStopResult> =
                        Result.failure(UnsupportedOperationException())

                    override suspend fun createSideChat(parentSessionId: String, question: String): Result<ProjectSessionSummary> {
                        delay(5_000L)
                        return Result.success(
                            ProjectSessionSummary("c-delayed", "proj", question, "idle", parentSessionId = parentSessionId, forkKind = "side_chat"),
                        )
                    }
                }
                val vm = ProjectSessionViewModel(repo, activePollIntervalMs = 200L)
                vm.openSession("p1")
                try {
                    runCurrent()
                    vm.syncSideChatHistory(
                        listOf(
                            ProjectSessionSummary("c1", "proj", "재개 질문", "running", parentSessionId = "p1", forkKind = "side_chat"),
                        ),
                    )
                    vm.openSideChat()
                    vm.selectSideChat("c1")
                    runCurrent()
                    assertFalse(vm.state.value.sideChat.messages.any { it.content == "재개 후 도착한 답" })

                    vm.startNewSideChatQuestion()
                    vm.editSideChatDraft("보내다 나간 질문")
                    vm.sendSideChatQuestion()
                    runCurrent()
                    assertTrue(vm.state.value.sideChat.isSending)

                    vm.closeSession("p1")
                    assertFalse(vm.state.value.sideChat.isSending)

                    vm.selectSideChat("c1")
                    vm.closeSession("p1")
                    deliverAnswer = true
                    vm.openSession("p1")
                    runCurrent()
                    advanceTimeBy(300L)
                    runCurrent()
                    assertFalse(vm.state.value.sideChat.isSending)
                    assertTrue(vm.state.value.sideChat.messages.any { it.content == "재개 후 도착한 답" })
                } finally {
                    vm.closeSession("p1")
                    vm.resetConnection()
                }
            }
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h640dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun captureSideChatSheetAt320dpLightAndDark() {
        var darkTheme by mutableStateOf(false)
        var hostView: View? = null
        val outDir = File(System.getProperty("af.evidence.dir") ?: "build/reports/screenshots/side-chat")
        val history = listOf(
            ProjectSessionSummary("c1", "p1", "원인 질문", "idle", parentSessionId = "p1", forkKind = "side_chat"),
        ).toImmutableList()
        val messages = listOf(
            ProjectSessionMessage("u1", BotChatRole.USER, "이 테스트가 왜 실패하나요?"),
            ProjectSessionMessage("a1", BotChatRole.ASSISTANT, "읽기 전용 타임아웃 때문입니다."),
        ).toImmutableList()
        val controller = NaraSheetController()

        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                ProvideNaraSheetHost(controller) {
                    hostView = LocalView.current
                    Box(
                        modifier = Modifier
                            .background(AgentFlowTokens.colors.bg)
                            .padding(AgentFlowSpacing.s3u),
                    ) {
                        SideChatSheetBody(
                            draft = "재실행 조건은?",
                            activeChildSessionId = "c1",
                            messages = messages,
                            history = history,
                            isSending = false,
                            errorMessage = null,
                            onEditDraft = {},
                            onSelectHistory = {},
                            onNewQuestion = {},
                        )
                    }
                }
            }
        }
        savePng(renderView { hostView }, File(outDir, "side-chat-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        compose.waitForIdle()
        savePng(renderView { hostView }, File(outDir, "side-chat-dark-320.png"))
    }

    private fun renderView(provider: () -> View?): Bitmap {
        compose.waitForIdle()
        return compose.runOnIdle {
            val v = requireNotNull(provider())
            val width = v.width.takeIf { it > 0 } ?: v.measuredWidth
            val height = v.height.takeIf { it > 0 } ?: v.measuredHeight
            assertTrue(width > 0 && height > 0)
            val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            v.draw(Canvas(bitmap))
            bitmap
        }
    }

    private fun savePng(bitmap: Bitmap, outFile: File) {
        outFile.parentFile?.mkdirs()
        FileOutputStream(outFile).use { stream ->
            assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream))
        }
        assertTrue(outFile.exists() && outFile.length() > 0L)
    }
}
