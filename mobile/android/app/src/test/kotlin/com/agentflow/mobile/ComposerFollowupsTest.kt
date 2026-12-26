package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.FollowupList
import com.agentflow.mobile.core.model.FollowupSuggestion
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiSelectOption
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionQuestionOption
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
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
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h720dp-xhdpi")
class ComposerFollowupsTest {
    @get:Rule
    val compose = createComposeRule()

    private val suggestions = listOf(
        FollowupSuggestion(prompt = "회귀 테스트를 돌려줘", label = "회귀 테스트 실행"),
        FollowupSuggestion(prompt = "변경 요약해줘"),
        FollowupSuggestion(prompt = "PR 본문 초안을 써줘"),
    )

    private class FakeRealtimeRepo : DeskRealtimeRepository {
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        override fun observeEvents(): Flow<DeskRealtimeEvent> = events
    }

    private class FakeSessionRepo : TestProjectSessionRepository {
        var followups: FollowupList? = null
        var pendingLoad: CompletableDeferred<Result<ProjectSessionDetail>>? = null
        val sentMessages = mutableListOf<String>()
        var pendingSend: CompletableDeferred<Result<String>>? = null

        private fun detail(sessionId: String) = ProjectSessionDetail(
            session = ProjectSessionSummary(sessionId = sessionId, projectId = "proj-1", title = "추천 대화", status = "idle"),
            messages = persistentListOf(
                ProjectSessionMessage(messageId = "a-1", role = BotChatRole.ASSISTANT, content = "작업을 마쳤습니다."),
            ),
            followups = followups,
        )

        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
            pendingLoad?.also { pendingLoad = null }?.await() ?: Result.success(detail(sessionId))

        override suspend fun loadModels(sessionId: String) = Result.success(emptyList<ChatModelOption>())
        override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> {
            sentMessages += text
            return pendingSend?.also { pendingSend = null }?.await() ?: Result.success("ok")
        }

        override suspend fun sendMessage(
            sessionId: String,
            text: String,
            selection: ChatModelOption?,
            attachments: List<ChatAttachmentDraft>,
        ): Result<String> {
            sentMessages += text
            return pendingSend?.also { pendingSend = null }?.await() ?: Result.success("ok")
        }

        override suspend fun interruptSession(sessionId: String) = Result.success("ok")
    }

    @Test
    fun insertButtonFillsDraftWithoutSendingAndTouchTargetsAreAtLeast48dp() {
        var text by mutableStateOf("")
        var sendCount = 0
        var followupSendCount = 0

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                UnifiedChatComposer(
                    value = text,
                    placeholder = "메시지 보내기",
                    canSend = text.isNotBlank(),
                    isSending = false,
                    onEdit = { text = it },
                    onSend = { sendCount++ },
                    followupSuggestions = suggestions,
                    followupItemId = "fu-1",
                    followupsSendOnClick = false,
                    onSendFollowup = { followupSendCount++ },
                )
            }
        }

        compose.onNodeWithTag("composer-followup-hint").assertIsDisplayed()
        compose.onNodeWithText("회귀 테스트 실행").assertIsDisplayed()
        val cycleBounds = compose.onNodeWithTag("composer-followup-cycle").assertIsDisplayed().getUnclippedBoundsInRoot()
        val insertBounds = compose.onNodeWithTag("composer-followup-insert").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("cycle height ${cycleBounds.bottom - cycleBounds.top} < 48.dp", (cycleBounds.bottom - cycleBounds.top) >= 48.dp)
        assertTrue("insert height ${insertBounds.bottom - insertBounds.top} < 48.dp", (insertBounds.bottom - insertBounds.top) >= 48.dp)
        val insertDesc = compose.onNodeWithTag("composer-followup-insert")
            .fetchSemanticsNode().config[SemanticsProperties.ContentDescription].joinToString()
        assertTrue(insertDesc.contains("회귀 테스트를 돌려줘"))

        compose.onNodeWithTag("composer-followup-cycle").performClick()
        compose.onNodeWithText("2/3").assertIsDisplayed()
        compose.onNodeWithText("변경 요약해줘").assertIsDisplayed()

        compose.onNodeWithTag("composer-followup-insert").performClick()
        assertEquals("변경 요약해줘", text)
        assertEquals(0, sendCount)
        assertEquals(0, followupSendCount)
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)
    }

    @OptIn(ExperimentalTestApi::class)
    @Test
    fun keyboardTabAlwaysInsertsEvenWhenSendOnClickEnabledAndMovesFocusWhenDraftNonEmpty() {
        var text by mutableStateOf("")
        val directSent = mutableListOf<String>()

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column {
                    UnifiedChatComposer(
                        value = text,
                        placeholder = "메시지 보내기",
                        canSend = text.isNotBlank(),
                        isSending = false,
                        onEdit = { text = it },
                        onSend = {},
                        followupSuggestions = suggestions,
                        followupItemId = "fu-2",
                        followupsSendOnClick = true,
                        onSendFollowup = { directSent += it },
                    )
                    Box(
                        modifier = Modifier
                            .size(48.dp)
                            .focusable(),
                    )
                }
            }
        }

        compose.onNodeWithTag("composer-input").performClick()
        compose.onNodeWithTag("composer-input").performKeyInput { pressKey(Key.Enter) }
        assertTrue(directSent.isEmpty())
        assertEquals("", text)

        compose.onNodeWithTag("composer-input").performKeyInput { pressKey(Key.DirectionDown) }
        compose.waitForIdle()
        compose.onNodeWithText("2/3").assertIsDisplayed()

        compose.onNodeWithTag("composer-input").performKeyInput { pressKey(Key.Tab) }
        compose.waitForIdle()
        assertEquals("변경 요약해줘", text)
        assertTrue(directSent.isEmpty())
        compose.onNodeWithTag("composer-input").assertIsFocused()

        compose.onNodeWithTag("composer-input").performKeyInput { pressKey(Key.Tab) }
        compose.waitForIdle()
        assertEquals("변경 요약해줘", text)
        compose.onNodeWithTag("composer-input").assertIsNotFocused()

        compose.runOnIdle { text = "" }
        compose.waitForIdle()
        compose.onNodeWithTag("composer-followup-insert").performClick()
        assertEquals(listOf("변경 요약해줘"), directSent)
    }

    @OptIn(ExperimentalTestApi::class)
    @Test
    fun hiddenWhenRunningDraftNonEmptyEmptySuggestionsOrDismissedByEscape() {
        var text by mutableStateOf("")
        var running by mutableStateOf(false)
        var items by mutableStateOf(suggestions)

        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                UnifiedChatComposer(
                    value = text,
                    placeholder = "메시지 보내기",
                    canSend = text.isNotBlank(),
                    isSending = false,
                    isRunning = running,
                    onEdit = { text = it },
                    onSend = {},
                    followupSuggestions = items,
                    followupItemId = "fu-3",
                )
            }
        }

        compose.onNodeWithTag("composer-followup-bar").assertIsDisplayed()
        compose.runOnIdle { running = true }
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)
        compose.runOnIdle { running = false; text = "직접 입력" }
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)
        compose.runOnIdle { text = ""; items = emptyList() }
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)
        compose.runOnIdle { items = suggestions }
        compose.onNodeWithTag("composer-followup-bar").assertIsDisplayed()
        compose.onNodeWithTag("composer-input").performClick()
        compose.onNodeWithTag("composer-input").performKeyInput { pressKey(Key.Escape) }
        compose.waitForIdle()
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)
    }

    @Test
    fun screenGuardsHideFollowupsForDisabledArchivedQuestionAndDecisionCardsOnly() {
        val baseFollowups = FollowupList(
            itemId = "fu-guard",
            source = "utility",
            suggestions = suggestions.toImmutableList(),
        )
        val plainAssistant = ProjectSessionMessage(
            messageId = "a-plain",
            role = BotChatRole.ASSISTANT,
            content = "결과를 정리했습니다.",
        )
        val tableCard = GenUiGateResult.Allowed(
            id = "g-table",
            botDisplayName = "Nara",
            kind = GenUiAllowedKind.DATA_TABLE,
            title = "표",
            payload = GenUiPayload(
                tableHeaders = persistentListOf("항목"),
                tableRows = persistentListOf(persistentListOf("값")),
            ),
        )
        val choiceCard = GenUiGateResult.Allowed(
            id = "g-choice",
            botDisplayName = "Nara",
            kind = GenUiAllowedKind.SELECT_LIST,
            title = "선택",
            payload = GenUiPayload(
                options = persistentListOf(GenUiSelectOption(id = "o1", title = "옵션")),
            ),
        )
        val pendingQuestion = SessionUserQuestion(
            requestId = "q-1",
            status = "in_progress",
            questions = persistentListOf(
                SessionQuestion(
                    id = "q1",
                    question = "계속할까요?",
                    options = persistentListOf(SessionQuestionOption(id = "yes", label = "예")),
                ),
            ),
        )
        val baseSession = ProjectSessionSummary(sessionId = "s-guard", projectId = "proj-1", title = "가드 대화", status = "idle")

        var enabled by mutableStateOf(true)
        var screenState by mutableStateOf(
            ProjectSessionUiState(
                sessionId = "s-guard",
                session = baseSession,
                messages = persistentListOf(plainAssistant.copy(genuiBlocks = persistentListOf(tableCard))),
                followups = baseFollowups,
            ),
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = screenState,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    followupsEnabled = enabled,
                )
            }
        }

        compose.onNodeWithTag("composer-followup-bar").assertIsDisplayed()

        compose.runOnIdle { enabled = false }
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)

        compose.runOnIdle {
            enabled = true
            screenState = screenState.copy(session = baseSession.copy(status = "archived"))
        }
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)

        compose.runOnIdle {
            screenState = screenState.copy(
                session = baseSession,
                messages = persistentListOf(plainAssistant.copy(userQuestion = pendingQuestion)),
            )
        }
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)

        compose.runOnIdle {
            screenState = screenState.copy(
                messages = persistentListOf(plainAssistant.copy(genuiBlocks = persistentListOf(choiceCard))),
            )
        }
        compose.onAllNodesWithTag("composer-followup-bar").assertCountEquals(0)

        compose.runOnIdle {
            screenState = screenState.copy(
                messages = persistentListOf(plainAssistant.copy(genuiBlocks = persistentListOf(choiceCard.copy(status = "submitted")))),
            )
        }
        compose.onNodeWithTag("composer-followup-bar").assertIsDisplayed()
    }

    @Test
    fun realtimeFollowupsSurviveStaleRefreshAndSendClearsImmediately() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        try {
            runTest(dispatcher) {
                val initial = FollowupList(itemId = "fu-init", source = "utility", suggestions = suggestions.take(1).toImmutableList())
                val live = FollowupList(itemId = "fu-live", source = "agent", suggestions = suggestions.toImmutableList())
                val repo = FakeSessionRepo().apply { followups = initial }
                val realtime = FakeRealtimeRepo()
                val vm = ProjectSessionViewModel(repository = repo, realtimeRepository = realtime, idlePollIntervalMs = 60_000L)

                try {
                    vm.openSession("s-live", "Project")
                    runCurrent()
                    assertEquals("fu-init", vm.state.value.followups?.itemId)

                    val refreshDeferred = CompletableDeferred<Result<ProjectSessionDetail>>()
                    repo.pendingLoad = refreshDeferred
                    vm.refresh()
                    runCurrent()

                    realtime.events.emit(
                        DeskRealtimeEvent.SessionFollowupsUpdated(
                            sessionId = "s-live",
                            followups = live,
                            timestampEpochMs = 1L,
                        ),
                    )
                    runCurrent()
                    assertEquals("fu-live", vm.state.value.followups?.itemId)

                    refreshDeferred.complete(
                        Result.success(
                            ProjectSessionDetail(
                                session = ProjectSessionSummary(sessionId = "s-live", projectId = "proj-1", title = "추천 대화", status = "idle"),
                                followups = initial,
                            ),
                        ),
                    )
                    runCurrent()
                    assertEquals("fu-live", vm.state.value.followups?.itemId)

                    val sendDeferred = CompletableDeferred<Result<String>>()
                    repo.pendingSend = sendDeferred
                    vm.sendFollowup("회귀 테스트를 돌려줘")
                    runCurrent()
                    assertNull(vm.state.value.followups)
                    assertEquals(listOf("회귀 테스트를 돌려줘"), repo.sentMessages)
                    sendDeferred.complete(Result.success("ok"))
                    runCurrent()
                } finally {
                    vm.closeSession("s-live")
                    vm.resetConnection()
                }
            }
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun regularSendClearsFollowupsBeforeNetworkCompletes() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        try {
            runTest(dispatcher) {
                val initial = FollowupList(itemId = "fu-1", source = "utility", suggestions = suggestions.toImmutableList())
                val repo = FakeSessionRepo().apply { followups = initial }
                val vm = ProjectSessionViewModel(repository = repo, idlePollIntervalMs = 60_000L)

                try {
                    vm.openSession("s-send", "Project")
                    runCurrent()
                    assertEquals("fu-1", vm.state.value.followups?.itemId)

                    val sendDeferred = CompletableDeferred<Result<String>>()
                    repo.pendingSend = sendDeferred
                    vm.editInput("직접 질문")
                    vm.sendMessage()
                    runCurrent()
                    assertNull(vm.state.value.followups)
                    sendDeferred.complete(Result.success("ok"))
                    runCurrent()
                } finally {
                    vm.closeSession("s-send")
                    vm.resetConnection()
                }
            }
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h720dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun captureFollowupsAt320dpLightAndDark() {
        var darkTheme by mutableStateOf(false)
        var hostView: View? = null
        val outDir = File("build/reports/screenshots/composer-followups")
        val state = ProjectSessionUiState(
            sessionId = "s-cap",
            session = ProjectSessionSummary(sessionId = "s-cap", projectId = "proj-1", title = "호스트 상태 점검", status = "idle"),
            messages = persistentListOf(
                ProjectSessionMessage(messageId = "u-1", role = BotChatRole.USER, content = "변경 사항을 확인해 줘"),
                ProjectSessionMessage(messageId = "a-1", role = BotChatRole.ASSISTANT, content = "단위 테스트와 빌드 검사를 모두 마쳤습니다."),
            ),
            followups = FollowupList(itemId = "fu-cap", source = "utility", suggestions = suggestions.toImmutableList()),
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                hostView = LocalView.current
                Box(modifier = Modifier.background(AgentFlowTokens.colors.bg)) {
                    ProjectSessionScreen(
                        state = state,
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        followupsEnabled = true,
                    )
                }
            }
        }
        savePng(renderView { hostView }, File(outDir, "followups-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        compose.waitForIdle()
        savePng(renderView { hostView }, File(outDir, "followups-dark-320.png"))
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
        bitmap.recycle()
    }
}
