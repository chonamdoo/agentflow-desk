package com.agentflow.mobile

import android.content.ClipData
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import android.view.WindowManager
import android.widget.Magnifier
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuData
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuItem
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuKeys
import androidx.compose.foundation.text.contextmenu.provider.LocalTextContextMenuToolbarProvider
import androidx.compose.foundation.text.contextmenu.provider.TextContextMenuDataProvider
import androidx.compose.foundation.text.contextmenu.provider.TextContextMenuProvider
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.Clipboard
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.NativeClipboard
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerActionSurface
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerMenuGroup
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerMenuItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraMessageActionCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraSelectionQuoteScope
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.components.nara.rememberNaraSelectionController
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
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.CapabilityEntryDto
import com.agentflow.mobile.data.mapper.SideChatCapabilityMapper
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
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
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
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements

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

    private fun openAnswerMenu(tag: String = "nara-assistant-msg", label: String = "답변 메뉴 열기") {
        val actions = compose.onNodeWithTag(tag).fetchSemanticsNode().config[SemanticsActions.CustomActions]
        val action = actions.firstOrNull { it.label == label }
        assertNotNull("Missing custom action '$label' on $tag", action)
        compose.runOnIdle {
            assertTrue(requireNotNull(action).action())
        }
        compose.waitForIdle()
    }

    @Test
    fun assistantUsesContextMenuWithoutInlineMoreAndUserHas48dpCopyIconOnly() {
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

        compose.onAllNodesWithTag("assistant-msg-more-m-a").assertCountEquals(0)
        compose.onAllNodesWithTag("assistant-msg-more-m-u").assertCountEquals(0)
        compose.onAllNodesWithTag("assistant-msg-more-m-e").assertCountEquals(0)
        compose.onAllNodesWithText("더 보기").assertCountEquals(0)
        compose.onAllNodesWithTag("sent-msg-copy-btn-m-a").assertCountEquals(0)
        compose.onAllNodesWithTag("sent-msg-copy-btn-m-e").assertCountEquals(0)
        val copyBounds = compose.onNodeWithTag("sent-msg-copy-btn-m-u").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue((copyBounds.right - copyBounds.left) >= 48.dp)
        assertTrue((copyBounds.bottom - copyBounds.top) >= 48.dp)

        openAnswerMenu("nara-assistant-msg")
        compose.onNodeWithText("이 답변으로 이어 묻기").assertIsDisplayed().performClick()
        assertEquals("원래 글\n\n> 핵심 답변 내용", quoted)
    }

    @Test
    fun sentMessageCopyExcludesAttachmentSummaryAndHidesForAttachmentOnly() {
        val copied = mutableListOf<String>()
        val msgWithAttachment = ProjectSessionMessage(
            messageId = "u-with-file",
            role = BotChatRole.USER,
            content = "첨부 메모\n\n첨부 파일: shot.png",
            hasAttachments = true,
            rawUserText = "첨부 메모",
        )
        val msgAttachmentOnly = ProjectSessionMessage(
            messageId = "u-file-only",
            role = BotChatRole.USER,
            content = "첨부 파일: shot.png",
            hasAttachments = true,
            rawUserText = null,
        )
        compose.setContent {
            val baseClipboard = LocalClipboard.current
            val recordingClipboard = remember(baseClipboard) {
                object : Clipboard {
                    override suspend fun getClipEntry(): ClipEntry? = baseClipboard.getClipEntry()
                    override suspend fun setClipEntry(clipEntry: ClipEntry?) {
                        clipEntry?.clipData?.getItemAt(0)?.text?.toString()?.let(copied::add)
                    }

                    override val nativeClipboard: NativeClipboard
                        get() = baseClipboard.nativeClipboard
                }
            }
            CompositionLocalProvider(LocalClipboard provides recordingClipboard) {
                AgentFlowTheme(darkTheme = false) {
                    androidx.compose.foundation.layout.Column {
                        SessionMessageRow(message = msgWithAttachment, onChoiceSubmit = null)
                        SessionMessageRow(message = msgAttachmentOnly, onChoiceSubmit = null)
                    }
                }
            }
        }

        compose.onAllNodesWithTag("sent-msg-copy-btn-u-file-only").assertCountEquals(0)
        compose.onNodeWithTag("sent-msg-copy-btn-u-with-file").assertIsDisplayed().performClick()
        compose.waitForIdle()
        assertEquals(listOf("첨부 메모"), copied)
    }

    @Test
    fun selectionContextMenuCapturesAsyncClipWithoutOverwritingClipboardAndSnapshotsForMenu() {
        val copiedToReal = mutableListOf<String>()
        val toasts = mutableListOf<Pair<Boolean, String>>()
        val quoted = mutableListOf<String>()
        val sideQuoted = mutableListOf<String>()
        var toolbarProvider: TextContextMenuProvider? = null
        var innerClipboard: Clipboard? = null
        var scopeRef: CoroutineScope? = null
        var clipGate: CompletableDeferred<Unit>? = null
        val closedSessions = mutableListOf<Unit>()
        var controllerRef: com.agentflow.mobile.core.designsystem.components.nara.NaraSelectionController? = null

        compose.setContent {
            val baseClipboard = LocalClipboard.current
            val recordingClipboard = remember(baseClipboard) {
                object : Clipboard {
                    override suspend fun getClipEntry(): ClipEntry? = baseClipboard.getClipEntry()
                    override suspend fun setClipEntry(clipEntry: ClipEntry?) {
                        clipEntry?.clipData?.getItemAt(0)?.text?.toString()?.let(copiedToReal::add)
                    }

                    override val nativeClipboard: NativeClipboard
                        get() = baseClipboard.nativeClipboard
                }
            }
            val selectionController = rememberNaraSelectionController()
            controllerRef = selectionController
            val scope = rememberCoroutineScope()
            scopeRef = scope
            CompositionLocalProvider(LocalClipboard provides recordingClipboard) {
                AgentFlowTheme(darkTheme = false) {
                    val groups = listOf(
                        NaraAnswerMenuGroup(
                            title = "복사하기",
                            items = listOf(
                                NaraAnswerMenuItem(
                                    id = "msg-sel",
                                    label = "선택 영역 복사",
                                    enabled = selectionController.hasActiveSelection,
                                    onClick = {
                                        selectionController.copySelectedText()
                                        selectionController.hide()
                                    },
                                ),
                            ),
                        ),
                    )
                    NaraAnswerActionSurface(
                        messageId = "sel-1",
                        groups = groups,
                        selectionActive = selectionController.hasActiveSelection,
                        onMenuOpened = { selectionController.snapshotSelection() },
                        onMenuClosed = { selectionController.clearMenuSnapshot() },
                        modifier = Modifier.testTag("nara-assistant-msg"),
                    ) {
                        NaraSelectionQuoteScope(
                            controller = selectionController,
                            onQuoteSelected = { text -> quoted += text },
                            onSideChatSelected = { text -> sideQuoted += text },
                            onCopyResult = { ok, msg -> toasts += ok to msg },
                        ) {
                            toolbarProvider = LocalTextContextMenuToolbarProvider.current
                            innerClipboard = LocalClipboard.current
                            Text("선택 가능한 답변 본문")
                        }
                    }
                }
            }
        }

        val semanticsConfig = compose.onNodeWithTag("nara-assistant-msg").fetchSemanticsNode().config
        assertFalse(SemanticsActions.OnClick in semanticsConfig)
        assertTrue(SemanticsActions.OnLongClick in semanticsConfig)
        assertTrue(SemanticsActions.CustomActions in semanticsConfig)

        fun buildDataProvider(): TextContextMenuDataProvider = object : TextContextMenuDataProvider {
            override fun position(destinationCoordinates: LayoutCoordinates): Offset = Offset(20f, 40f)
            override fun contentBounds(destinationCoordinates: LayoutCoordinates): Rect = Rect(10f, 20f, 180f, 60f)
            override fun data(): TextContextMenuData = TextContextMenuData(
                listOf(
                    TextContextMenuItem(
                        key = TextContextMenuKeys.CopyKey,
                        label = "복사",
                        leadingIcon = 0,
                        onClick = {
                            val gate = clipGate
                            val targetClipboard = requireNotNull(innerClipboard)
                            requireNotNull(scopeRef).launch {
                                gate?.await()
                                targetClipboard.setClipEntry(ClipEntry(ClipData.newPlainText("sel", "선택 구절")))
                            }
                            closedSessions += Unit
                            close()
                        },
                    ),
                    TextContextMenuItem(
                        key = TextContextMenuKeys.SelectAllKey,
                        label = "전체 선택",
                        leadingIcon = 0,
                        onClick = {},
                    ),
                ),
            )
        }

        val provider = requireNotNull(toolbarProvider)
        val controller = requireNotNull(controllerRef)

        clipGate = CompletableDeferred()
        compose.runOnIdle {
            requireNotNull(scopeRef).launch { provider.showTextContextMenu(buildDataProvider()) }
        }
        compose.onNodeWithTag("nara-selection-popover").assertIsDisplayed()
        compose.onNodeWithTag("nara-sel-quote").assertIsDisplayed().performClick()
        compose.waitForIdle()
        assertFalse(controller.isShown)
        assertEquals(1, closedSessions.size)
        assertTrue(quoted.isEmpty())
        compose.runOnIdle { requireNotNull(clipGate).complete(Unit) }
        compose.waitForIdle()
        assertEquals(listOf("선택 구절"), quoted)
        assertTrue(copiedToReal.isEmpty())
        assertTrue(toasts.isEmpty())

        clipGate = CompletableDeferred()
        compose.runOnIdle {
            requireNotNull(scopeRef).launch { provider.showTextContextMenu(buildDataProvider()) }
        }
        compose.onNodeWithTag("nara-sel-side-chat").assertIsDisplayed().performClick()
        compose.waitForIdle()
        assertFalse(controller.isShown)
        compose.runOnIdle { requireNotNull(clipGate).complete(Unit) }
        compose.waitForIdle()
        assertEquals(listOf("선택 구절"), sideQuoted)
        assertTrue(copiedToReal.isEmpty())
        assertTrue(toasts.isEmpty())

        clipGate = CompletableDeferred()
        compose.runOnIdle {
            requireNotNull(scopeRef).launch { provider.showTextContextMenu(buildDataProvider()) }
        }
        compose.waitForIdle()
        openAnswerMenu("nara-assistant-msg")
        compose.onNodeWithTag("answer-menu-item-msg-sel").assertIsDisplayed().assertIsEnabled()
        compose.runOnIdle { requireNotNull(clipGate).complete(Unit) }
        compose.waitForIdle()
        compose.onNodeWithTag("answer-menu-item-msg-sel").assertIsEnabled().performClick()
        compose.waitForIdle()
        assertEquals(listOf("선택 구절"), copiedToReal)
        assertEquals(listOf(true to NaraMessageActionCopy.COPY_SUCCESS), toasts)
    }

    @Implements(Magnifier::class)
    class SafeMagnifierShadow {
        @Implementation
        fun show(sourcePosX: Float, sourcePosY: Float) = Unit

        @Implementation
        fun show(
            sourcePosX: Float,
            sourcePosY: Float,
            magnifierCenterX: Float,
            magnifierCenterY: Float,
        ) = Unit

        @Implementation
        fun dismiss() = Unit

        @Implementation
        fun update() = Unit
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @Config(shadows = [SafeMagnifierShadow::class])
    fun touchLongPressOpensFullAnswerMenuAndLongPressDragKeepsSelectionPopover() {
        val fullAnswer = "첫번째 두번째 세번째 네번째 다섯번째"
        val quoted = mutableListOf<String>()
        val copiedToReal = mutableListOf<String>()

        compose.setContent {
            val baseClipboard = LocalClipboard.current
            val recordingClipboard = remember(baseClipboard) {
                object : Clipboard {
                    override suspend fun getClipEntry(): ClipEntry? = baseClipboard.getClipEntry()
                    override suspend fun setClipEntry(clipEntry: ClipEntry?) {
                        clipEntry?.clipData?.getItemAt(0)?.text?.toString()?.let(copiedToReal::add)
                    }

                    override val nativeClipboard: NativeClipboard
                        get() = baseClipboard.nativeClipboard
                }
            }
            val selectionController = rememberNaraSelectionController()
            CompositionLocalProvider(LocalClipboard provides recordingClipboard) {
                AgentFlowTheme(darkTheme = false) {
                    val groups = listOf(
                        NaraAnswerMenuGroup(
                            title = "이어서 하기",
                            items = listOf(
                                NaraAnswerMenuItem(
                                    id = "msg-quote",
                                    label = "이 답변으로 이어 묻기",
                                    onClick = {
                                        if (selectionController.hasActiveSelection) {
                                            selectionController.captureSelectedText { selected ->
                                                selectionController.hide()
                                                quoted += selected
                                            }
                                        } else {
                                            quoted += fullAnswer
                                        }
                                    },
                                ),
                            ),
                        ),
                        NaraAnswerMenuGroup(
                            title = "복사하기",
                            items = listOf(
                                NaraAnswerMenuItem(
                                    id = "msg-sel",
                                    label = "선택 영역 복사",
                                    enabled = selectionController.hasActiveSelection,
                                    onClick = {
                                        selectionController.copySelectedText()
                                        selectionController.hide()
                                    },
                                ),
                            ),
                        ),
                    )
                    NaraAnswerActionSurface(
                        messageId = "touch-sel-1",
                        groups = groups,
                        selectionActive = selectionController.hasActiveSelection,
                        onMenuOpened = { selectionController.snapshotSelection() },
                        onMenuClosed = { selectionController.clearMenuSnapshot() },
                        modifier = Modifier.testTag("nara-assistant-msg"),
                    ) {
                        NaraSelectionQuoteScope(
                            controller = selectionController,
                            onQuoteSelected = { text -> quoted += text },
                            onSideChatSelected = null,
                            onCopyResult = { _, _ -> },
                        ) {
                            Text(
                                text = fullAnswer,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(16.dp)
                                    .testTag("sel-touch-text"),
                            )
                        }
                    }
                }
            }
        }

        compose.onNodeWithTag("sel-touch-text").performTouchInput {
            val start = Offset(width * 0.15f, height * 0.5f)
            down(start)
            advanceEventTime(viewConfiguration.longPressTimeoutMillis + 100L)
            up()
        }
        compose.waitForIdle()
        compose.onNodeWithTag("answer-context-menu").assertIsDisplayed()
        compose.onAllNodesWithTag("nara-selection-popover").assertCountEquals(0)
        compose.onNodeWithTag("answer-menu-item-msg-sel").assertIsNotEnabled()
        compose.onNodeWithTag("answer-menu-item-msg-quote").performClick()
        compose.waitForIdle()
        assertEquals(listOf(fullAnswer), quoted)
        assertTrue(copiedToReal.isEmpty())

        compose.onNodeWithTag("sel-touch-text").performTouchInput {
            val start = Offset(width * 0.08f, height * 0.5f)
            val end = Offset(width * 0.5f, height * 0.5f)
            down(start)
            advanceEventTime(viewConfiguration.longPressTimeoutMillis + 100L)
            for (step in 1..6) {
                moveTo(start + (end - start) * (step / 6f), delayMillis = 30L)
            }
            advanceEventTime(60L)
            up()
        }
        compose.waitForIdle()
        compose.onAllNodesWithTag("answer-context-menu").assertCountEquals(0)
        compose.onNodeWithTag("nara-selection-popover").assertIsDisplayed()
        compose.onNodeWithTag("nara-sel-quote").assertIsDisplayed().performClick()
        compose.waitForIdle()
        assertEquals(2, quoted.size)
        val draggedQuote = quoted.last()
        assertTrue(draggedQuote.isNotBlank())
        assertTrue(draggedQuote.length < fullAnswer.length)
        assertTrue(fullAnswer.contains(draggedQuote))
        assertTrue(copiedToReal.isEmpty())
    }

    @Test
    fun selectionPopoverTracksContentBoundsAndIgnoresStaleSessionClose() {
        var toolbarProvider: TextContextMenuProvider? = null
        var scopeRef: CoroutineScope? = null
        var controllerRef: com.agentflow.mobile.core.designsystem.components.nara.NaraSelectionController? = null
        var bounds by mutableStateOf(Rect(10f, 400f, 180f, 440f))
        val sessionAClosed = CompletableDeferred<Unit>()

        compose.setContent {
            val selectionController = rememberNaraSelectionController()
            controllerRef = selectionController
            val scope = rememberCoroutineScope()
            scopeRef = scope
            AgentFlowTheme(darkTheme = false) {
                NaraSelectionQuoteScope(
                    controller = selectionController,
                    onQuoteSelected = {},
                    onSideChatSelected = null,
                    onCopyResult = { _, _ -> },
                ) {
                    toolbarProvider = LocalTextContextMenuToolbarProvider.current
                    Text("스크롤 위치 추적 본문")
                }
            }
        }

        fun buildProvider(onCopy: () -> Unit): TextContextMenuDataProvider = object : TextContextMenuDataProvider {
            override fun position(destinationCoordinates: LayoutCoordinates): Offset = bounds.topLeft
            override fun contentBounds(destinationCoordinates: LayoutCoordinates): Rect = bounds
            override fun data(): TextContextMenuData = TextContextMenuData(
                listOf(
                    TextContextMenuItem(
                        key = TextContextMenuKeys.CopyKey,
                        label = "복사",
                        leadingIcon = 0,
                        onClick = { onCopy() },
                    ),
                ),
            )
        }

        val provider = requireNotNull(toolbarProvider)
        val controller = requireNotNull(controllerRef)
        val scope = requireNotNull(scopeRef)

        val jobA = scope.launch {
            try {
                provider.showTextContextMenu(buildProvider {})
            } finally {
                sessionAClosed.complete(Unit)
            }
        }
        compose.waitForIdle()
        fun selectionPopoverWindowY(): Int {
            val node = compose.onNodeWithTag("nara-selection-popover").fetchSemanticsNode()
            val view = requireNotNull(node.root as? View) {
                "Expected View root for selection popover popup"
            }
            val params = requireNotNull(view.rootView.layoutParams as? WindowManager.LayoutParams) {
                "Expected WindowManager.LayoutParams on selection popover popup root"
            }
            return params.y
        }

        compose.onNodeWithTag("nara-selection-popover").assertIsDisplayed()
        val initialTopY = selectionPopoverWindowY()

        compose.runOnIdle { bounds = Rect(10f, 600f, 180f, 640f) }
        compose.waitForIdle()
        val movedTopY = selectionPopoverWindowY()
        assertTrue("Expected popup window y ($movedTopY) > initial ($initialTopY)", movedTopY > initialTopY)
        assertEquals(200, movedTopY - initialTopY)

        val jobB = scope.launch {
            provider.showTextContextMenu(buildProvider {})
        }
        compose.waitForIdle()
        assertTrue(sessionAClosed.isCompleted)
        assertTrue(jobA.isCompleted)
        assertTrue(controller.isShown)
        compose.onNodeWithTag("nara-selection-popover").assertIsDisplayed()

        compose.runOnIdle { controller.hide() }
        compose.waitForIdle()
        assertFalse(controller.isShown)
        assertTrue(jobB.isCompleted)
    }

    @Test
    fun sideChatSheetDisablesSendWhenCapabilityOrSideChatChangesWhileOpen() {
        var sideChatAvailable by mutableStateOf(true)
        var isSideChat by mutableStateOf(false)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                com.agentflow.mobile.ui.screens.ProjectSessionScreen(
                    state = com.agentflow.mobile.viewmodel.ProjectSessionUiState(
                        sessionId = "s-main",
                        projectName = "proj",
                        session = ProjectSessionSummary(
                            sessionId = "s-main",
                            projectId = "p-1",
                            title = "메인 대화",
                            status = "idle",
                            role = "agent",
                            forkKind = if (isSideChat) "side_chat" else null,
                        ),
                        sideChat = com.agentflow.mobile.viewmodel.SideChatUiState(
                            isOpen = true,
                            draft = "추가 질문",
                        ),
                    ),
                    scope = com.agentflow.mobile.core.model.MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = com.agentflow.mobile.core.model.HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    sideChatAvailable = sideChatAvailable,
                    providerSupportsReadOnly = true,
                    onOpenSideChat = {},
                )
            }
        }

        compose.onNodeWithText("보내기").assertIsDisplayed().assertIsEnabled()

        compose.runOnIdle { sideChatAvailable = false }
        compose.waitForIdle()
        compose.onNodeWithText("보내기").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithText("side_chat", substring = true).assertIsDisplayed()

        compose.runOnIdle {
            sideChatAvailable = true
            isSideChat = true
        }
        compose.waitForIdle()
        compose.onNodeWithText("보내기").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithText("이미 곁가지 대화에서는 다시 곁가지 질문을 시작할 수 없어요.").assertIsDisplayed()
    }

    @Test
    fun unifiedAssistantMenuIsSingleEntryFailClosedForSideChatAndRefreshesCompactionSheetOnSave() {
        var sideChatAvailable by mutableStateOf(false)
        var providerSupportsReadOnly by mutableStateOf(true)
        var isSideChat by mutableStateOf(false)
        var openedSideChatPrefill: String? = null
        var toldPm: String? = null
        var exportedCount = 0

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                com.agentflow.mobile.ui.screens.ProjectSessionScreen(
                    state = com.agentflow.mobile.viewmodel.ProjectSessionUiState(
                        sessionId = "s-main",
                        projectName = "proj",
                        session = ProjectSessionSummary(
                            sessionId = "s-main",
                            projectId = "p-1",
                            title = "메인 대화",
                            status = "idle",
                            role = "agent",
                            forkKind = if (isSideChat) "side_chat" else null,
                        ),
                        messages = persistentListOf(
                            ProjectSessionMessage("m-1", BotChatRole.ASSISTANT, "통합 메뉴 답변"),
                        ),
                    ),
                    scope = com.agentflow.mobile.core.model.MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = com.agentflow.mobile.core.model.HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    sideChatAvailable = sideChatAvailable,
                    providerSupportsReadOnly = providerSupportsReadOnly,
                    onOpenSideChat = { openedSideChatPrefill = it },
                    onTellPm = { _, _, text -> toldPm = text },
                    onExportSessionJson = { onExported ->
                        exportedCount += 1
                        kotlinx.coroutines.runBlocking { onExported("{}") }
                    },
                )
            }
        }

        compose.onAllNodesWithTag("answer-menu-m-1").assertCountEquals(0)
        compose.onAllNodesWithTag("assistant-msg-more-m-1").assertCountEquals(0)
        openAnswerMenu("nara-assistant-msg")
        compose.onAllNodesWithText("사이드 채팅에서 질문").assertCountEquals(0)
        compose.onAllNodesWithText("봇 ID 복사").assertCountEquals(0)
        compose.onNodeWithText("PM에게 전달").assertIsDisplayed()
        compose.onNodeWithText("대화 전체 · JSON").assertIsDisplayed().performClick()
        assertEquals(1, exportedCount)

        compose.runOnIdle {
            sideChatAvailable = true
            providerSupportsReadOnly = false
        }
        openAnswerMenu("nara-assistant-msg")
        compose.onAllNodesWithText("사이드 채팅에서 질문").assertCountEquals(0)
        compose.onNodeWithText("PM에게 전달").performClick()
        assertEquals("통합 메뉴 답변", toldPm)

        compose.runOnIdle {
            providerSupportsReadOnly = true
            isSideChat = true
        }
        openAnswerMenu("nara-assistant-msg")
        compose.onAllNodesWithText("사이드 채팅에서 질문").assertCountEquals(0)
        compose.onNodeWithText("답변 복사").performClick()

        compose.runOnIdle { isSideChat = false }
        openAnswerMenu("nara-assistant-msg")
        compose.onNodeWithText("사이드 채팅에서 질문").assertIsDisplayed().performClick()
        assertEquals("> 통합 메뉴 답변", openedSideChatPrefill)
    }

    @Test
    fun composerContextSheetImmediatelyRefreshesAfterCompactionPolicySave() {
        var reads = 0
        var policyRevision by mutableStateOf(0L)
        var currentCompaction by mutableStateOf(
            com.agentflow.mobile.core.model.SessionCompactionInfo(
                owner = "provider",
                source = "provider",
                thresholdPercent = 80,
            ),
        )
        val source = com.agentflow.mobile.ui.components.ComposerUsageSource(
            hostId = "h1",
            baseUrl = "https://host.ts.net",
            pairedAt = 1L,
            read = {
                reads += 1
                Result.success(
                    com.agentflow.mobile.core.model.ComposerUsage(
                        percent = 42.0,
                        used = 42_000L,
                        remaining = 58_000L,
                        capacity = 100_000L,
                        model = "test-model",
                        compaction = currentCompaction,
                    ),
                )
            },
        )
        val controller = NaraSheetController()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller) {
                    androidx.compose.runtime.CompositionLocalProvider(
                        com.agentflow.mobile.ui.components.LocalCompactionPolicyAction provides
                            com.agentflow.mobile.ui.components.CompactionPolicyUiAction(
                                canEdit = true,
                                blockedReason = null,
                                isSaving = false,
                                noticeMessage = null,
                                errorMessage = null,
                                revision = policyRevision,
                                onSave = { _, _ ->
                                    currentCompaction = com.agentflow.mobile.core.model.SessionCompactionInfo(
                                        owner = "session",
                                        source = "session_override",
                                        thresholdPercent = 65,
                                    )
                                    policyRevision += 1L
                                },
                            ),
                    ) {
                        com.agentflow.mobile.ui.components.ComposerContextButton(
                            source = source,
                            id = "s-comp",
                            busy = false,
                        )
                    }
                }
            }
        }

        compose.waitForIdle()
        compose.onNodeWithTag("composer-usage").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("자동 압축 임계치  80%").assertIsDisplayed()
        compose.onNodeWithText("적용 출처  프로바이더 기본 (상속)").assertIsDisplayed()

        val readsBeforeSave = reads
        compose.onNodeWithTag("compaction-policy-save-button")
            .performScrollTo()
            .performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals(1L, policyRevision)
        assertTrue(reads > readsBeforeSave)
        compose.onNodeWithText("조기 압축 주체  이 세션").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("자동 압축 임계치  65%").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("적용 출처  이 세션 직접 지정").performScrollTo().assertIsDisplayed()

        val readsBeforeClose = reads
        controller.closeSheet()
        compose.waitForIdle()
        assertEquals(readsBeforeClose, reads)

        policyRevision += 1L
        compose.waitForIdle()
        assertEquals(readsBeforeClose + 1, reads)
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

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h640dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun projectSessionSideChatEntryFollowsCapabilitySchemaAt320dpLightAndDark() {
        var capabilities by mutableStateOf<CapabilitiesSnapshotDto?>(null)
        var darkTheme by mutableStateOf(false)
        var hostView: View? = null
        val outDir = File(System.getProperty("af.evidence.dir") ?: "build/reports/screenshots/side-chat")
        fun snapshot(schema: Int, state: String) = CapabilitiesSnapshotDto(
            schema = schema,
            items = mapOf(SideChatCapabilityMapper.CAPABILITY to CapabilityEntryDto(state = state)),
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                hostView = LocalView.current
                com.agentflow.mobile.ui.screens.ProjectSessionScreen(
                    state = com.agentflow.mobile.viewmodel.ProjectSessionUiState(
                        sessionId = "s-main",
                        projectName = "proj",
                        session = ProjectSessionSummary(
                            sessionId = "s-main",
                            projectId = "p-1",
                            title = "메인 대화",
                            status = "idle",
                            role = "agent",
                        ),
                        messages = persistentListOf(
                            ProjectSessionMessage("m-1", BotChatRole.ASSISTANT, "스키마 확인 답변"),
                        ),
                    ),
                    scope = com.agentflow.mobile.core.model.MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = com.agentflow.mobile.core.model.HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    sideChatAvailable = SideChatCapabilityMapper.isAvailable(capabilities),
                    providerSupportsReadOnly = true,
                    onOpenSideChat = {},
                )
            }
        }

        listOf(null, snapshot(0, "available"), snapshot(2, "available"), snapshot(1, "unavailable")).forEach { closed ->
            compose.runOnIdle { capabilities = closed }
            openAnswerMenu("nara-assistant-msg")
            compose.onAllNodesWithText("사이드 채팅에서 질문").assertCountEquals(0)
            compose.onNodeWithText("답변 복사").performClick()
        }

        compose.runOnIdle { capabilities = snapshot(1, "available") }
        openAnswerMenu("nara-assistant-msg")
        compose.onNodeWithText("사이드 채팅에서 질문").assertIsDisplayed()
        compose.onNodeWithText("답변 복사").performClick()

        savePng(renderView { hostView }, File(outDir, "project-session-side-chat-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        compose.waitForIdle()
        savePng(renderView { hostView }, File(outDir, "project-session-side-chat-dark-320.png"))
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
