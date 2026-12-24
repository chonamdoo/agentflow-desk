package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import com.agentflow.mobile.core.designsystem.components.AgentFlowStartArrangement
import com.agentflow.mobile.core.designsystem.theme.AgentFlowStartMetrics
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverProvider
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiForbiddenKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiSelectOption
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.HomeProjectRequestInput
import com.agentflow.mobile.core.model.HomeProjectRequestResult
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeChatMessage
import com.agentflow.mobile.domain.mvi.HomeChatRole
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.StarterDraftApplyMode
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.HomeInstructionReceipt
import com.agentflow.mobile.domain.repository.NewChatAccount
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.QuickInstructionRepository
import com.agentflow.mobile.domain.repository.RecentSessionLogin
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import com.agentflow.mobile.ui.screens.resolveHomeComposerPermissionMode
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.BriefingViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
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
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class HomeProjectStarterDPhaseATest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun sampleHost(scope: String = MobileScope.MOBILE_STANDARD.wire) = HostProfile(
        id = "host-1",
        displayName = "Test Desk",
        baseUrl = "http://127.0.0.1:41234",
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        scope = scope,
    )

    private fun sampleSnapshot(projects: List<RegisteredProject> = emptyList()) = DeskSnapshot(
        serverVersion = "0.7.12",
        generatedAt = "2026-12-14T00:00:00Z",
        estop = EstopState(active = false),
        bots = emptyList(),
        approvals = emptyList(),
        rooms = emptyList(),
        boardCards = emptyList(),
        notifications = emptyList(),
        evidence = emptyList(),
        projects = persistentListOf(*projects.toTypedArray()),
        orchestratorSessionId = "sess-orch-1",
    )

    private fun sampleAttachment(id: String = "att-1", name: String = "draft-note.txt") = ChatAttachmentDraft(
        id = id,
        name = name,
        mimeType = "text/plain",
        dataBase64 = "bm90ZQ==",
        sizeBytes = 4L,
    )

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun recentLoginNoticeOnlyOpensTheMatchingSessionAndResetsOnChanges() {
        var host by mutableStateOf(sampleHost())
        var summary by mutableStateOf(ProjectSessionSummary("recent", "p1", "작업 1", "idle", updatedAtEpochMs = 1L))
        var tick by mutableStateOf(1L)
        var reads = 0
        var sends = 0
        var opened: Triple<String, String, String>? = null
        val name = "아주 긴 프로젝트 이름 ".repeat(14).trim()
        val expired = "로그인 만료로 중단 · 이전 대화 열기"
        val required = "로그인 필요 · 이전 대화 열기"
        val pending = CompletableDeferred<RecentSessionLogin?>()
        composeRule.setContent {
            val projects = listOf(RegisteredProject("p1", name, sessions = persistentListOf(summary)))
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = HomeUiState(activeHost = host, snapshot = sampleSnapshot(projects)),
                        state = BriefingUiState(sessionId = "home"),
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = tick,
                        onEdit = {},
                        onSend = { sends++ },
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        projects = projects,
                        onRecentSessionLogin = { profile, session ->
                            reads++
                            when {
                                profile.id != "host-1" -> null
                                session.sessionId == "pending" -> pending.await()
                                session.sessionId == "other" -> RecentSessionLogin.REQUIRED
                                session.updatedAtEpochMs == 1L -> RecentSessionLogin.EXPIRED
                                else -> null
                            }
                        },
                        onOpenProjectSession = { id, name, sid -> opened = Triple(id, name, sid) },
                    )
                }
            }
        }
        composeRule.onNodeWithText(expired).performScrollTo().assertIsDisplayed()
        tick++
        summary = summary.copy(title = "바뀐 제목")
        composeRule.onNodeWithText("바뀐 제목").assertIsDisplayed()
        val projectBounds = composeRule.onNodeWithText(name, useUnmergedTree = true).assertIsDisplayed().getUnclippedBoundsInRoot()
        val label = composeRule.onNodeWithText(expired, useUnmergedTree = true).assertIsDisplayed()
        val bounds = label.getUnclippedBoundsInRoot()
        assertTrue(bounds.top >= projectBounds.bottom)
        assertTrue(bounds.left >= 0.dp && bounds.right <= 360.dp)
        assertTrue(bounds.top >= 0.dp && bounds.bottom <= 740.dp)
        val layouts = mutableListOf<TextLayoutResult>()
        label.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        assertFalse("login label was clipped at $bounds", layouts.single().hasVisualOverflow)
        composeRule.waitForIdle()
        assertEquals(1, reads)
        assertEquals(null, opened)
        composeRule.onNodeWithTag("home-recent-session-row").performClick()
        assertEquals(Triple("p1", name, "recent"), opened)
        summary = summary.copy(updatedAtEpochMs = 2L)
        composeRule.onAllNodesWithText(expired).assertCountEquals(0)
        summary = summary.copy(sessionId = "pending")
        composeRule.waitForIdle()
        summary = summary.copy(sessionId = "other")
        composeRule.onNodeWithText(required).performScrollTo().assertIsDisplayed()
        pending.complete(RecentSessionLogin.EXPIRED)
        composeRule.onAllNodesWithText(expired).assertCountEquals(0)
        host = host.copy(id = "host-2")
        composeRule.onAllNodesWithText(required).assertCountEquals(0)
        summary = summary.copy(status = "running")
        composeRule.waitForIdle()
        assertEquals(5, reads)
        assertEquals(0, sends)
    }

    @Test
    fun homeStartShowsNeutralThreeRowSingleColumnListAndSeparatesLoadingState() {
        var homeState by mutableStateOf(HomeUiState(activeHost = sampleHost(), snapshot = null))
        var darkTheme by mutableStateOf(true)
        val projects = listOf(
            RegisteredProject(projectId = "p-1", name = "Alpha"),
            RegisteredProject(projectId = "p-2", name = "Beta"),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = homeState,
                        state = BriefingUiState(sessionId = "sess-orch-1"),
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onEdit = {},
                        onSend = {},
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        projects = projects,
                    )
                }
            }
        }

        composeRule.onNodeWithTag("home-loading-state").assertIsDisplayed()
        composeRule.onAllNodesWithTag("home-starter-list").assertCountEquals(0)

        homeState = HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot(projects))
        composeRule.waitForIdle()

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("home-loading-state").assertCountEquals(0)
            val welcome = composeRule.onNodeWithTag("home-welcome-header").getUnclippedBoundsInRoot()
            val title = composeRule.onNodeWithText("무엇을 도와드릴까요?").assertIsDisplayed().getUnclippedBoundsInRoot()
            val titleTop = AgentFlowStartMetrics.logo + AgentFlowStartMetrics.logoGap
            assertEquals(titleTop.value, (title.top - welcome.top).value, 0.5f)
            val directory = composeRule.onNodeWithText("내 봇과 그룹").assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue(directory.top >= title.bottom + AgentFlowStartMetrics.directoryGap - 0.5.dp)
            composeRule.onAllNodesWithTag("home-starter-hint").assertCountEquals(0)

            val row1 = composeRule.onNodeWithTag("home-starter-row-polish-writing").assertIsDisplayed().getUnclippedBoundsInRoot()
            val row2 = composeRule.onNodeWithTag("home-starter-row-organize-todos").assertIsDisplayed().getUnclippedBoundsInRoot()
            val row3 = composeRule.onNodeWithTag("home-starter-row-continue-project").assertIsDisplayed().getUnclippedBoundsInRoot()

            assertEquals(8f, (row2.top - row1.bottom).value, 0.5f)
            assertEquals(8f, (row3.top - row2.bottom).value, 0.5f)
            assertTrue(row1.right.value <= 360.5f)
            assertTrue(row2.right.value <= 360.5f)
            assertTrue(row3.right.value <= 360.5f)
            assertEquals(58f, (row1.bottom - row1.top).value, 0.5f)
            assertEquals(12f, row1.left.value, 0.5f)
            val plus = composeRule.onNodeWithTag("composer-plus-button", useUnmergedTree = true).getUnclippedBoundsInRoot()
            assertEquals(22f, plus.left.value, 0.5f)
            assertTrue((row2.bottom - row2.top).value >= 48f)
            assertTrue((row3.bottom - row3.top).value >= 48f)
        }
    }

    @Test
    fun homeStarterAnchorUsesTheWholeWindowAndPreservesReadingOrderWhenShort() {
        fun measure(width: Int, height: Int, header: Int, navigation: Int, welcome: Int, cards: Int): Float {
            val layout = AgentFlowStartArrangement(width, header.dp, WindowInsets(top = 48, bottom = navigation * 2))
            val origin = 24 + header + 8
            val available = (height - origin - navigation - 210 - 12) * 2
            val positions = IntArray(2)
            with(layout) { with(Density(2f)) { arrange(available, intArrayOf(welcome, cards), positions) } }
            assertTrue(positions[0] >= 0)
            assertEquals(welcome + 24, positions[1] - positions[0])
            return origin + positions[1] / 2f
        }
        assertEquals(278.11f, measure(360, 740, 62, 48, 318, 380), 0.25f)
        assertEquals(331.08f, measure(390, 844, 74, 48, 322, 380), 0.25f)
        assertEquals(332.22f, measure(720, 960, 74, 60, 335, 620), 0.25f)
        assertEquals(331.08f, measure(390, 844, 74, 24, 322, 380), 0.25f)
        assertEquals(265f, measure(360, 620, 62, 48, 318, 380), 0.25f)
    }

    @Test
    @Config(qualifiers = "sw720dp-w720dp-h960dp-xhdpi")
    fun tabletStartersStackLabelsAndShareWideComposerInsets() {
        with(Density(2f)) {
            assertEquals(70f, AgentFlowStartMetrics.headingLine(720, this).toPx(), 0.01f)
        }
        var dark by mutableStateOf(false)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = dark) {
                BriefingScreen(
                    home = HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot()),
                    state = BriefingUiState(sessionId = "sess-orch-1"),
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = false,
                    nowMs = 1_765_000_000_000L,
                    onEdit = {},
                    onSend = {},
                    onRetry = {},
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenPairing = {},
                    onOpenApprovals = {},
                    activeScope = MobileScope.MOBILE_STANDARD.wire,
                )
            }
        }
        for (isDark in listOf(false, true)) {
            dark = isDark
            composeRule.waitForIdle()
            val first = composeRule.onNodeWithTag("home-starter-row-polish-writing").assertIsDisplayed().getUnclippedBoundsInRoot()
            val next = composeRule.onNodeWithTag("home-starter-row-organize-todos").assertIsDisplayed().getUnclippedBoundsInRoot()
            val label = composeRule.onNodeWithText("글 다듬기", useUnmergedTree = true).getUnclippedBoundsInRoot()
            val plus = composeRule.onNodeWithTag("composer-plus-button", useUnmergedTree = true).getUnclippedBoundsInRoot()
            val send = composeRule.onNodeWithTag("composer-primary-action", useUnmergedTree = true).getUnclippedBoundsInRoot()
            assertEquals(16f, first.left.value, 0.5f)
            assertEquals(688f, (first.right - first.left).value, 0.5f)
            assertEquals(98f, (first.bottom - first.top).value, 0.5f)
            assertEquals(8f, (next.top - first.bottom).value, 0.5f)
            assertTrue(label.top - first.top >= 60.dp)
            assertEquals(28f, plus.left.value, 0.5f)
            assertEquals(692f, send.right.value, 0.5f)
        }
    }

    @Test
    fun starterTapInsertsIntoComposerWithZeroSendsAndPlacesCursorAtEnd() {
        var state by mutableStateOf(BriefingUiState(sessionId = "sess-orch-1"))
        var sendCount = 0

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot()),
                        state = state,
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onEdit = { state = BriefingReducer.edit(state, it) },
                        onSend = { sendCount += 1 },
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        onApplyStarter = { prompt, mode ->
                            state = BriefingReducer.applyStarter(state, prompt, mode)
                        },
                        onUndoStarter = { state = BriefingReducer.undoStarter(state) },
                        onDismissUndo = { state = BriefingReducer.dismissUndo(state) },
                    )
                }
            }
        }

        composeRule.onNodeWithTag("home-starter-row-polish-writing").performClick()
        composeRule.waitForIdle()

        assertEquals(0, sendCount)
        assertTrue(state.input.isNotBlank())
        assertFalse(state.isSending)
        val selection = composeRule.onNodeWithTag("composer-input")
            .fetchSemanticsNode()
            .config[SemanticsProperties.TextSelectionRange]
        assertEquals(TextRange(state.input.length), selection)
        composeRule.onNodeWithTag("home-starter-undo-banner").assertIsDisplayed()
    }

    @Test
    fun continueProjectStarterOpensSearchableRealProjectPickerWithoutSending() {
        val projects = listOf(
            RegisteredProject(projectId = "p-1", name = "동네 산책 에세이"),
            RegisteredProject(projectId = "p-2", name = "payment-api"),
        )
        var state by mutableStateOf(BriefingUiState(sessionId = "sess-orch-1"))
        var sendCount = 0

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot(projects)),
                        state = state,
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onEdit = { state = BriefingReducer.edit(state, it) },
                        onSend = { sendCount += 1 },
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        projects = projects,
                        onSelectProjectTarget = { id -> state = BriefingReducer.selectProjectTarget(state, id) },
                    )
                }
            }
        }

        composeRule.onNodeWithTag("home-starter-row-continue-project").performClick()
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("project-target-query").assertIsDisplayed().performTextReplacement("payment")
        composeRule.onNodeWithText("검색 결과 1개").assertIsDisplayed()
        composeRule.onNodeWithText("payment-api").assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()

        assertEquals(0, sendCount)
        assertEquals("p-2", state.selectedProjectId)
        composeRule.onNodeWithTag("home-starter-row-neutral-first-line").assertIsDisplayed()
    }

    @Test
    fun projectSelectedUsesNeutralFallbackWithoutClassifyingByProjectName() {
        val writingNamed = RegisteredProject(projectId = "p-w", name = "동네 산책 에세이")
        val eventNamed = RegisteredProject(projectId = "p-e", name = "봄밤 낭독회")
        val codeNamed = RegisteredProject(projectId = "p-c", name = "payment-api")

        val writingItems = HomeBriefingHelpers.homeStartItems(writingNamed)
        val eventItems = HomeBriefingHelpers.homeStartItems(eventNamed)
        val codeItems = HomeBriefingHelpers.homeStartItems(codeNamed)

        assertEquals(writingItems, eventItems)
        assertEquals(eventItems, codeItems)
        assertEquals(3, codeItems.size)
    }

    @Test
    fun draftAndAttachmentProtectionDialogSupportsCancelAppendOverwriteAndUndoWithCursorAtEnd() {
        val attachment = sampleAttachment()
        val initialDraft = "  앞공백 메모\n둘째 줄  "
        var state by mutableStateOf(
            BriefingReducer.addAttachment(
                BriefingReducer.edit(BriefingUiState(sessionId = "sess-orch-1"), initialDraft),
                attachment,
            ),
        )
        var sendCount = 0

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot()),
                        state = state,
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onEdit = { state = BriefingReducer.edit(state, it) },
                        onSend = { sendCount += 1 },
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        onRemoveAttachment = { id -> state = BriefingReducer.removeAttachment(state, id) },
                        onApplyStarter = { prompt, mode -> state = BriefingReducer.applyStarter(state, prompt, mode) },
                        onUndoStarter = { state = BriefingReducer.undoStarter(state) },
                        onDismissUndo = { state = BriefingReducer.dismissUndo(state) },
                    )
                }
            }
        }

        composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("starter-conflict-dialog").assertIsDisplayed()
        composeRule.onNodeWithTag("starter-conflict-draft-preview").assertIsDisplayed()
        composeRule.onNodeWithText("첨부 파일 1개 유지됨").assertIsDisplayed()

        composeRule.onNodeWithTag("starter-conflict-cancel").performScrollTo().performClick()
        composeRule.waitForIdle()
        assertEquals(initialDraft, state.input)
        assertEquals(listOf(attachment), state.attachments)
        assertEquals(0, sendCount)

        composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("starter-conflict-append").performScrollTo().performClick()
        composeRule.waitForIdle()

        val expectedPrompt = "아래 메모를 읽는 사람이 이해하기 쉽게 자연스럽게 다듬어 주세요."
        val expectedAppended = "$initialDraft\n$expectedPrompt"
        assertEquals(expectedAppended, state.input)
        assertEquals(listOf(attachment), state.attachments)
        val appendSelection = composeRule.onNodeWithTag("composer-input")
            .fetchSemanticsNode()
            .config[SemanticsProperties.TextSelectionRange]
        assertEquals(TextRange(expectedAppended.length), appendSelection)

        composeRule.onNodeWithTag("home-starter-undo-button").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        assertEquals(initialDraft, state.input)
        assertEquals(listOf(attachment), state.attachments)

        composeRule.onNodeWithTag("home-starter-row-organize-todos").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("starter-conflict-overwrite").performScrollTo().performClick()
        composeRule.waitForIdle()

        val expectedTodoPrompt = "해야 할 일을 우선순위와 순서대로 정리해 주세요."
        assertEquals(expectedTodoPrompt, state.input)
        assertEquals(listOf(attachment), state.attachments)
        val overwriteSelection = composeRule.onNodeWithTag("composer-input")
            .fetchSemanticsNode()
            .config[SemanticsProperties.TextSelectionRange]
        assertEquals(TextRange(expectedTodoPrompt.length), overwriteSelection)

        composeRule.onNodeWithTag("home-starter-undo-button").performClick()
        composeRule.waitForIdle()
        assertEquals(initialDraft, state.input)
        assertEquals(listOf(attachment), state.attachments)
        assertEquals(0, sendCount)
    }

    @Test
    fun touchTargetsAndFontScale150StayAtLeast48dpWithoutHorizontalOverflow() {
        val attachment = sampleAttachment()
        val state = BriefingReducer.addAttachment(
            BriefingReducer.edit(BriefingUiState(sessionId = "sess-orch-1"), "보낼 내용"),
            attachment,
        )
        composeRule.setContent {
            val baseDensity = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(baseDensity.density, fontScale = 1.5f)) {
                AgentFlowTheme(darkTheme = false) {
                    Box(Modifier.width(360.dp).height(740.dp)) {
                        BriefingScreen(
                            home = HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot()),
                            state = state,
                            unreadCount = 0,
                            pendingConfirmCount = 0,
                            estopActive = false,
                            nowMs = 1_765_000_000_000L,
                            onEdit = {},
                            onSend = {},
                            onRetry = {},
                            onOpenSettings = {},
                            onOpenNotifications = {},
                            onOpenHalt = {},
                            onOpenPairing = {},
                            onOpenApprovals = {},
                            activeScope = MobileScope.MOBILE_STANDARD.wire,
                            onRemoveAttachment = {},
                        )
                    }
                }
            }
        }

        val drawerBounds = composeRule.onNodeWithTag("home-drawer-button").getUnclippedBoundsInRoot()
        assertTrue((drawerBounds.right - drawerBounds.left).value >= 48f)
        assertTrue((drawerBounds.bottom - drawerBounds.top).value >= 48f)

        val statusBounds = composeRule.onNodeWithTag("home-status-pill").getUnclippedBoundsInRoot()
        assertTrue((statusBounds.bottom - statusBounds.top).value >= 48f)
        assertTrue(statusBounds.right.value <= 360.5f)

        val plusBounds = composeRule.onNodeWithContentDescription("입력 도구").getUnclippedBoundsInRoot()
        assertTrue((plusBounds.right - plusBounds.left).value >= 48f)
        assertTrue((plusBounds.bottom - plusBounds.top).value >= 48f)

        val sendBounds = composeRule.onNodeWithContentDescription("보내기").getUnclippedBoundsInRoot()
        assertTrue((sendBounds.right - sendBounds.left).value >= 48f)
        assertTrue((sendBounds.bottom - sendBounds.top).value >= 48f)
        assertTrue(sendBounds.right.value <= 360.5f)

        val removeBounds = composeRule.onNodeWithContentDescription("첨부 삭제").getUnclippedBoundsInRoot()
        assertTrue((removeBounds.right - removeBounds.left).value >= 48f)
        assertTrue((removeBounds.bottom - removeBounds.top).value >= 48f)

        val starterBounds = composeRule.onNodeWithTag("home-starter-row-polish-writing")
            .performScrollTo()
            .getUnclippedBoundsInRoot()
        assertTrue((starterBounds.bottom - starterBounds.top).value >= 48f)
        assertTrue(starterBounds.right.value <= 360.5f)
    }

    @Test
    fun homeConversationStreamRendersRealGenUiFrameAndDisablesReplayOnHistoricalMessages() {
        val historicalBlock = GenUiGateResult.Allowed(
            id = "blk-old",
            botDisplayName = "홈 에이전트",
            kind = GenUiAllowedKind.SELECT_LIST,
            title = "이전 선택",
            payload = GenUiPayload(
                options = persistentListOf(GenUiSelectOption(id = "old-1", title = "과거 안")),
            ),
        )
        val degradedBlock = GenUiGateResult.DegradedToProse(
            id = "blk-deg",
            botDisplayName = "홈 에이전트",
            requestedType = "Tabs",
            forbiddenKind = null,
            reasonKo = "허용되지 않은 형식",
            plainText = "일반 글로 표시한 결과",
        )
        val latestBlock = GenUiGateResult.Allowed(
            id = "blk-new",
            botDisplayName = "홈 에이전트",
            kind = GenUiAllowedKind.SELECT_LIST,
            title = "최신 선택",
            payload = GenUiPayload(
                options = persistentListOf(GenUiSelectOption(id = "new-1", title = "최신 안")),
            ),
        )
        val submittedChoices = mutableListOf<String>()
        val state = BriefingUiState(
            sessionId = "sess-orch-1",
            messages = listOf(
                HomeChatMessage(
                    id = "m-1",
                    role = HomeChatRole.ASSISTANT,
                    text = "이전 안내",
                    genuiBlocks = persistentListOf(historicalBlock, degradedBlock),
                ),
                HomeChatMessage(
                    id = "m-2",
                    role = HomeChatRole.ASSISTANT,
                    text = "최신 안내",
                    genuiBlocks = persistentListOf(latestBlock),
                ),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).height(1100.dp)) {
                    BriefingScreen(
                        home = HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot()),
                        state = state,
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onEdit = {},
                        onSend = {},
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        onChoiceSelected = { submittedChoices += it },
                    )
                }
            }
        }

        assertTrue(submittedChoices.isEmpty())
        composeRule.onNodeWithText("일반 글로 표시한 결과").assertIsDisplayed()
        composeRule.onNode(hasText("최신 안") and hasClickAction()).assertIsDisplayed().performClick()
        composeRule.onAllNodesWithText("선택")[1].assertIsEnabled().performClick()
        assertEquals(listOf("최신 안"), submittedChoices)
        composeRule.onAllNodesWithText("선택")[0].assertIsNotEnabled()
    }

    @Test
    fun composerPermissionModesArePreserved() {
        assertEquals(null, resolveHomeComposerPermissionMode(writable = true, selectedProject = null))
        assertEquals(
            null,
            resolveHomeComposerPermissionMode(
                writable = true,
                selectedProject = RegisteredProject("p1", "A", autonomy = "unknown"),
            ),
        )
        assertEquals(
            "읽기 전용",
            resolveHomeComposerPermissionMode(writable = false, selectedProject = null)?.label,
        )
        assertEquals(
            "읽기 전용",
            resolveHomeComposerPermissionMode(
                writable = true,
                selectedProject = RegisteredProject("p1", "A", autonomy = "read_only"),
            )?.label,
        )
        assertEquals(
            "승인 후 실행",
            resolveHomeComposerPermissionMode(
                writable = true,
                selectedProject = RegisteredProject("p1", "A", autonomy = "supervised"),
            )?.label,
        )
        assertEquals(
            "자동",
            resolveHomeComposerPermissionMode(
                writable = true,
                selectedProject = RegisteredProject("p1", "A", autonomy = "auto"),
            )?.label,
        )
        assertEquals(
            "A는 작업공간 자동 수정(auto) 정책이라 별도 승인 없이 파일이 바뀔 수 있습니다.",
            resolveHomeComposerPermissionMode(
                writable = true,
                selectedProject = RegisteredProject("p1", "A", autonomy = "auto"),
            )?.detail,
        )
        assertEquals(
            "전체 허용",
            resolveHomeComposerPermissionMode(
                writable = true,
                selectedProject = RegisteredProject("p1", "A", autonomy = "full"),
            )?.label,
        )
    }

    @Test
    fun homeConnectionFailureHidesTransportDetailsButPreservesActionableMessages() {
        assertEquals(
            "호스트에 연결할 수 없습니다. 데스크톱 상태를 확인한 뒤 다시 시도해 주세요.",
            HomeBriefingHelpers.formatUserFacingError("unexpected end of stream on http://127.0.0.1:19253/api/sessions"),
        )
        assertEquals("프로젝트를 선택해 주세요", HomeBriefingHelpers.formatUserFacingError("프로젝트를 선택해 주세요"))
    }

    @Test
    fun theFirstProjectMessageCarriesAttachmentsAndTheAccountPickedForNewChats() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val opened = mutableListOf<String>()
            val requested = mutableListOf<String>()
            val quickRepo = object : TestQuickInstructionRepository {
                override suspend fun send(
                    sessionId: String?,
                    text: String,
                    selection: ChatModelOption?,
                ): Result<HomeInstructionReceipt> = error("unexpected send")

                override suspend fun resolveSession(): Result<ProjectSessionSummary> =
                    Result.success(ProjectSessionSummary("sess-home", "", "전체", "idle"))

                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                    Result.success(ProjectSessionDetail(ProjectSessionSummary(sessionId, "", "전체", "idle")))

                override suspend fun startProjectChat(
                    projectId: String,
                    text: String,
                    attachments: List<ChatAttachmentDraft>,
                    account: NewChatAccount?,
                    onCreated: () -> Unit,
                ): Result<String> {
                    opened += "$projectId|$text|${attachments.joinToString { it.name }}|${account?.provider}|${account?.accountId}"
                    return Result.success("pm-$projectId")
                }

                override suspend fun sendHomeProjectRequest(input: HomeProjectRequestInput): Result<HomeProjectRequestResult> {
                    requested += "${input.targetProjectId}|${input.content}"
                    return Result.success(HomeProjectRequestResult.Delivered("b", "h", input.targetProjectId.orEmpty(), "pm-old"))
                }
            }
            val pm = ProjectSessionSummary("pm-old", "with-pm", "담당", "idle", role = "pm")
            val projects = listOf(
                RegisteredProject("fresh", "새 프로젝트", defaultProvider = "claude"),
                RegisteredProject("with-pm", "하던 프로젝트", defaultProvider = "claude", sessions = persistentListOf(pm)),
            )
            val accounts = mapOf(AccountFailoverProvider.CLAUDE to "acc-2")
            val vm = BriefingViewModel(quickRepo)
            fun say(project: String, text: String, vararg files: String) {
                vm.selectProjectTarget(project)
                vm.edit(text)
                files.forEach { vm.addAttachment(sampleAttachment(it, it)) }
                vm.send(null, projects, accounts)
                runCurrent()
                assertEquals("", vm.state.value.input)
                assertTrue(vm.state.value.attachments.isEmpty())
            }

            say("fresh", "계정만")
            assertEquals("pm-fresh", (vm.state.value.projectRequestState as HomeProjectRequestUiState.Delivered).sessionId)
            say("with-pm", "사진도", "a.png")
            say("fresh", "", "b.png")
            assertEquals(
                listOf("fresh|계정만||claude|acc-2", "with-pm|사진도|a.png|null|null", "fresh||b.png|claude|acc-2"),
                opened,
            )
            assertTrue(requested.isEmpty())

            say("with-pm", "글만")
            assertEquals(listOf("with-pm|글만"), requested)
            assertEquals(3, opened.size)
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun aProjectWithAProviderTheAppDoesNotKnowIsStartedWithoutAnAccount() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val opened = mutableListOf<String>()
            val requested = mutableListOf<String>()
            val quickRepo = object : TestQuickInstructionRepository {
                override suspend fun send(
                    sessionId: String?,
                    text: String,
                    selection: ChatModelOption?,
                ): Result<HomeInstructionReceipt> = error("unexpected send")

                override suspend fun resolveSession(): Result<ProjectSessionSummary> =
                    Result.success(ProjectSessionSummary("sess-home", "", "전체", "idle"))

                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                    Result.success(ProjectSessionDetail(ProjectSessionSummary(sessionId, "", "전체", "idle")))

                override suspend fun startProjectChat(
                    projectId: String,
                    text: String,
                    attachments: List<ChatAttachmentDraft>,
                    account: NewChatAccount?,
                    onCreated: () -> Unit,
                ): Result<String> {
                    opened += "$projectId|$text|${attachments.joinToString { it.name }}|$account"
                    return Result.success("pm-$projectId")
                }

                override suspend fun sendHomeProjectRequest(input: HomeProjectRequestInput): Result<HomeProjectRequestResult> {
                    requested += "${input.targetProjectId}|${input.content}"
                    return Result.success(HomeProjectRequestResult.Delivered("b", "h", input.targetProjectId.orEmpty(), "pm-new"))
                }
            }
            val projects = listOf(RegisteredProject("local", "내 컴퓨터 모델", defaultProvider = "brand-new-local"))
            val accounts = mapOf(AccountFailoverProvider.CLAUDE to "acc-2")
            val vm = BriefingViewModel(quickRepo)
            vm.selectProjectTarget("local")
            vm.edit("글만")
            vm.send(null, projects, accounts)
            runCurrent()
            assertEquals(listOf("local|글만"), requested)
            vm.selectProjectTarget("local")
            vm.addAttachment(sampleAttachment("c.png", "c.png"))
            vm.send(null, projects, accounts)
            runCurrent()
            assertEquals(listOf("local||c.png|null"), opened)
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun viewModelsIsolateDraftsAndAttachmentsAcrossHomeProjectsAndSessions() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val sentCalls = mutableListOf<String>()
            val quickRepo = object : TestQuickInstructionRepository {
                override suspend fun resolveSession(): Result<ProjectSessionSummary> =
                    Result.success(ProjectSessionSummary("sess-home", "", "홈", "idle"))

                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                    Result.success(ProjectSessionDetail(ProjectSessionSummary(sessionId, "", "홈", "idle")))

                override suspend fun send(
                    sessionId: String?,
                    text: String,
                    selection: ChatModelOption?,
                ): Result<HomeInstructionReceipt> {
                    sentCalls += text
                    return Result.success(HomeInstructionReceipt("running", "sess-home"))
                }

                override suspend fun startProjectChat(
                    projectId: String,
                    text: String,
                    attachments: List<ChatAttachmentDraft>,
                    account: NewChatAccount?,
                    onCreated: () -> Unit,
                ): Result<String> = Result.failure(IllegalStateException("프로젝트 대화를 열지 못했습니다"))
            }
            val briefingVm = BriefingViewModel(quickRepo)
            briefingVm.edit("홈 초안")
            briefingVm.addAttachment(sampleAttachment("att-h", "h.txt"))
            briefingVm.selectProjectTarget("proj-1")
            assertEquals("", briefingVm.state.value.input)
            assertTrue(briefingVm.state.value.attachments.isEmpty())

            briefingVm.edit("프로젝트1 초안")
            briefingVm.addAttachment(sampleAttachment("att-p1", "p1.txt"))
            briefingVm.send("sess-home", listOf(RegisteredProject("proj-1", "Proj 1")))
            runCurrent()
            assertTrue(sentCalls.isEmpty())
            assertTrue(briefingVm.state.value.projectRequestState is HomeProjectRequestUiState.Error)
            assertEquals("프로젝트1 초안", briefingVm.state.value.input)
            assertEquals(1, briefingVm.state.value.attachments.size)

            briefingVm.selectProjectTarget(null)
            assertEquals("홈 초안", briefingVm.state.value.input)
            assertEquals("att-h", briefingVm.state.value.attachments.single().id)

            val sessionRepo = object : TestProjectSessionRepository {
                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                    Result.success(ProjectSessionDetail(ProjectSessionSummary(sessionId, "p1", sessionId, "idle")))

                override suspend fun sendMessage(
                    sessionId: String,
                    text: String,
                    selection: ChatModelOption?,
                ): Result<String> = Result.success("running")
            }
            val sessionVm = ProjectSessionViewModel(sessionRepo)
            sessionVm.openSession("sess-a", "Proj A")
            runCurrent()
            sessionVm.editInput("세션 A 초안")
            sessionVm.addAttachment(sampleAttachment("att-a", "a.txt"))

            sessionVm.openSession("sess-b", "Proj B")
            runCurrent()
            assertEquals("", sessionVm.state.value.inputText)
            assertTrue(sessionVm.state.value.attachments.isEmpty())
            sessionVm.editInput("세션 B 초안")

            sessionVm.openSession("sess-a", "Proj A")
            runCurrent()
            assertEquals("세션 A 초안", sessionVm.state.value.inputText)
            assertEquals("att-a", sessionVm.state.value.attachments.single().id)
            sessionVm.closeSession()
            runCurrent()

            val botVm = BotLiveViewModel(
                observeBotLiveRun = ObserveBotLiveRunUseCase(
                    object : BotStreamRepository {
                        override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = emptyFlow()
                    },
                ),
                genUi = object : GenUiRepository {
                    override suspend fun submit(botId: String, blockId: String, values: Map<String, String>) =
                        Result.failure<GenUiSubmission>(UnsupportedOperationException())
                },
                botChat = object : TestBotChatRepository {
                    override suspend fun loadMessages(botId: String, conversationId: String?) =
                        Result.success(BotChatThread())

                    override suspend fun sendMessage(
                        botId: String,
                        prompt: String,
                        conversationId: String?,
                        selection: ChatModelOption?,
                    ): Result<BotChatSendResult> =
                        Result.success(BotChatSendResult(conversationId = conversationId ?: "conv-1"))
                },
                botBrowser = UnusedBotBrowserRepository,
                botOperations = UnusedBotOperationsRepository,
                deskRealtime = UnusedDeskRealtimeRepository,
            )
            val botA = BotSummary(
                botId = "bot-a",
                slug = "bot-a",
                displayName = "Bot A",
                role = "helper",
                cardState = CardState.IDLE,
                characterState = BotCharacterState.IDLE,
                hueSlot = AgentHueSlot.SLOT_1,
                policyEpoch = 1,
                activeRunId = null,
                stateRaw = "idle",
            )
            val botB = botA.copy(botId = "bot-b", slug = "bot-b", displayName = "Bot B")

            botVm.attach(botA)
            runCurrent()
            botVm.editChatInput("봇 A 초안")
            botVm.addChatAttachment(sampleAttachment("att-ba", "ba.txt"))

            botVm.attach(botB)
            runCurrent()
            assertEquals("", botVm.composerState.value.input)
            assertTrue(botVm.composerState.value.attachments.isEmpty())
            botVm.editChatInput("봇 B 초안")

            botVm.attach(botA)
            runCurrent()
            assertEquals("봇 A 초안", botVm.composerState.value.input)
            assertEquals("att-ba", botVm.composerState.value.attachments.single().id)
            botVm.setVisible(botA.botId, false)
            runCurrent()
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun starterInsertThenMiddleTypingInsertsInMiddleAndKeepsCursorInMiddle() {
        var state by mutableStateOf(BriefingUiState(sessionId = "sess-orch-1"))
        var darkTheme by mutableStateOf(true)
        var sendCount = 0

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot()),
                        state = state,
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onEdit = { state = BriefingReducer.edit(state, it) },
                        onSend = { sendCount += 1 },
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        onApplyStarter = { prompt, mode ->
                            state = BriefingReducer.applyStarter(state, prompt, mode)
                        },
                        onUndoStarter = { state = BriefingReducer.undoStarter(state) },
                        onDismissUndo = { state = BriefingReducer.dismissUndo(state) },
                    )
                }
            }
        }

        composeRule.onNodeWithTag("home-starter-row-polish-writing").performClick()
        composeRule.waitForIdle()

        val inserted = state.input
        val inputNode = composeRule.onNodeWithTag("composer-input")
        assertEquals(
            TextRange(inserted.length),
            inputNode.fetchSemanticsNode().config[SemanticsProperties.TextSelectionRange],
        )

        val middleIndex = 4
        inputNode.performClick()
        composeRule.waitForIdle()
        inputNode.performSemanticsAction(SemanticsActions.SetSelection) { it(middleIndex, middleIndex, false) }
        composeRule.waitForIdle()
        assertEquals(
            TextRange(middleIndex),
            inputNode.fetchSemanticsNode().config[SemanticsProperties.TextSelectionRange],
        )

        val addedFirst = "추가"
        inputNode.performTextInput(addedFirst)
        composeRule.waitForIdle()

        val afterFirst = inserted.substring(0, middleIndex) + addedFirst + inserted.substring(middleIndex)
        assertEquals(afterFirst, state.input)
        assertEquals(
            TextRange(middleIndex + addedFirst.length),
            inputNode.fetchSemanticsNode().config[SemanticsProperties.TextSelectionRange],
        )

        darkTheme = false
        composeRule.waitForIdle()
        assertEquals(
            TextRange(middleIndex + addedFirst.length),
            inputNode.fetchSemanticsNode().config[SemanticsProperties.TextSelectionRange],
        )

        val addedSecond = "편집"
        inputNode.performTextInput(addedSecond)
        composeRule.waitForIdle()

        val expectedText = inserted.substring(0, middleIndex) + addedFirst + addedSecond + inserted.substring(middleIndex)
        assertEquals(expectedText, state.input)
        assertEquals(
            TextRange(middleIndex + addedFirst.length + addedSecond.length),
            inputNode.fetchSemanticsNode().config[SemanticsProperties.TextSelectionRange],
        )
        assertEquals(0, sendCount)
    }

    @Test
    fun hostChangeAndAuthExpiryPurgeViewModelDraftsAndUndo() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val quickRepo = object : TestQuickInstructionRepository {
                override suspend fun resolveSession(): Result<ProjectSessionSummary> =
                    Result.success(ProjectSessionSummary("sess-home", "", "홈", "idle"))

                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                    Result.success(ProjectSessionDetail(ProjectSessionSummary(sessionId, "", "홈", "idle")))

                override suspend fun send(
                    sessionId: String?,
                    text: String,
                    selection: ChatModelOption?,
                ): Result<HomeInstructionReceipt> = Result.success(HomeInstructionReceipt("running", "sess-home"))
            }
            val briefingVm = BriefingViewModel(quickRepo)
            briefingVm.edit("호스트1 홈 초안")
            briefingVm.addAttachment(sampleAttachment("att-h1", "h1.txt"))
            briefingVm.applyStarter("예시", StarterDraftApplyMode.OVERWRITE)
            briefingVm.selectProjectTarget("proj-1")
            briefingVm.edit("호스트1 프로젝트 초안")

            briefingVm.resetConnection()
            assertEquals("", briefingVm.state.value.input)
            assertTrue(briefingVm.state.value.attachments.isEmpty())
            assertTrue(briefingVm.state.value.draftsByTarget.isEmpty())
            assertTrue(briefingVm.state.value.undoByTarget.isEmpty())
            assertEquals(null, briefingVm.state.value.selectedProjectId)

            val sessionRepo = object : TestProjectSessionRepository {
                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                    Result.success(ProjectSessionDetail(ProjectSessionSummary(sessionId, "p1", sessionId, "idle")))

                override suspend fun sendMessage(
                    sessionId: String,
                    text: String,
                    selection: ChatModelOption?,
                ): Result<String> = Result.success("running")
            }
            val sessionVm = ProjectSessionViewModel(sessionRepo)
            sessionVm.openSession("sess-a", "Proj A")
            runCurrent()
            sessionVm.editInput("호스트1 세션 초안")
            sessionVm.addAttachment(sampleAttachment("att-s1", "s1.txt"))
            sessionVm.resetConnection()
            assertEquals("", sessionVm.state.value.inputText)
            assertTrue(sessionVm.state.value.attachments.isEmpty())
            sessionVm.openSession("sess-a", "Proj A")
            runCurrent()
            assertEquals("", sessionVm.state.value.inputText)
            assertTrue(sessionVm.state.value.attachments.isEmpty())
            sessionVm.closeSession()
            runCurrent()

            val botVm = BotLiveViewModel(
                observeBotLiveRun = ObserveBotLiveRunUseCase(
                    object : BotStreamRepository {
                        override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = emptyFlow()
                    },
                ),
                genUi = object : GenUiRepository {
                    override suspend fun submit(botId: String, blockId: String, values: Map<String, String>) =
                        Result.failure<GenUiSubmission>(UnsupportedOperationException())
                },
                botChat = object : TestBotChatRepository {
                    override suspend fun loadMessages(botId: String, conversationId: String?) =
                        Result.success(BotChatThread())

                    override suspend fun sendMessage(
                        botId: String,
                        prompt: String,
                        conversationId: String?,
                        selection: ChatModelOption?,
                    ): Result<BotChatSendResult> =
                        Result.success(BotChatSendResult(conversationId = conversationId ?: "conv-1"))
                },
                botBrowser = UnusedBotBrowserRepository,
                botOperations = UnusedBotOperationsRepository,
                deskRealtime = UnusedDeskRealtimeRepository,
            )
            val botA = BotSummary(
                botId = "bot-a",
                slug = "bot-a",
                displayName = "Bot A",
                role = "helper",
                cardState = CardState.IDLE,
                characterState = BotCharacterState.IDLE,
                hueSlot = AgentHueSlot.SLOT_1,
                policyEpoch = 1,
                activeRunId = null,
                stateRaw = "idle",
            )
            botVm.attach(botA)
            runCurrent()
            botVm.editChatInput("호스트1 봇 초안")
            botVm.addChatAttachment(sampleAttachment("att-b1", "b1.txt"))
            botVm.stageHandoffDraft("bot-a", "핸드오프")
            botVm.resetConnection()
            assertEquals("", botVm.composerState.value.input)
            assertTrue(botVm.composerState.value.attachments.isEmpty())
            botVm.attach(botA)
            runCurrent()
            assertEquals("", botVm.composerState.value.input)
            assertTrue(botVm.composerState.value.attachments.isEmpty())
            botVm.setVisible(botA.botId, false)
            runCurrent()
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun hostChangeAuthExpiryProjectChangeAndSendingDismissConflictDialog() {
        var homeState by mutableStateOf(HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot()))
        var uiState by mutableStateOf(BriefingReducer.edit(BriefingUiState(sessionId = "sess-orch-1"), "기존 초안"))
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = homeState,
                        state = uiState,
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onEdit = { uiState = BriefingReducer.edit(uiState, it) },
                        onSend = {},
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }

        composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("starter-conflict-dialog").assertIsDisplayed()

        homeState = HomeUiState(
            activeHost = sampleHost().copy(id = "host-2", baseUrl = "http://127.0.0.1:49999"),
            snapshot = sampleSnapshot(),
        )
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag("starter-conflict-dialog").assertCountEquals(0)

        composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("starter-conflict-dialog").assertIsDisplayed()

        homeState = homeState.copy(authExpired = true)
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag("starter-conflict-dialog").assertCountEquals(0)

        homeState = homeState.copy(authExpired = false)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("starter-conflict-dialog").assertIsDisplayed()

        uiState = uiState.copy(selectedProjectId = "p-1")
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag("starter-conflict-dialog").assertCountEquals(0)

        uiState = uiState.copy(selectedProjectId = null)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("starter-conflict-dialog").assertIsDisplayed()

        uiState = uiState.copy(isSending = true)
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag("starter-conflict-dialog").assertCountEquals(0)
    }

    @Test
    fun projectSessionInactiveDraftReconciliationPreservesNewAttachmentsAndEdits() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val pendingResults = ArrayDeque<CompletableDeferred<Result<String>>>()
            val sessionRepo = object : TestProjectSessionRepository {
                override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
                    Result.success(ProjectSessionDetail(ProjectSessionSummary(sessionId, "p1", sessionId, "idle")))

                override suspend fun sendMessage(
                    sessionId: String,
                    text: String,
                    selection: ChatModelOption?,
                ): Result<String> = pendingResults.removeFirst().await()

                override suspend fun sendMessage(
                    sessionId: String,
                    text: String,
                    selection: ChatModelOption?,
                    attachments: List<ChatAttachmentDraft>,
                ): Result<String> = pendingResults.removeFirst().await()
            }
            val sessionVm = ProjectSessionViewModel(sessionRepo)
            val attSent = sampleAttachment("att-sent", "sent.txt")
            val attAddedWhilePending = sampleAttachment("att-new", "unsent.png")

            sessionVm.openSession("sess-a", "Proj A")
            runCurrent()
            sessionVm.editInput("보내는 메시지")
            sessionVm.addAttachment(attSent)

            val firstDeferred = CompletableDeferred<Result<String>>()
            pendingResults.addLast(firstDeferred)
            sessionVm.sendMessage()
            runCurrent()

            sessionVm.addAttachment(attAddedWhilePending)
            sessionVm.openSession("sess-b", "Proj B")
            runCurrent()

            firstDeferred.complete(Result.success("running"))
            runCurrent()

            sessionVm.openSession("sess-a", "Proj A")
            runCurrent()
            assertEquals("", sessionVm.state.value.inputText)
            assertEquals(listOf(attAddedWhilePending), sessionVm.state.value.attachments)

            sessionVm.editInput("두 번째 전송")
            val secondDeferred = CompletableDeferred<Result<String>>()
            pendingResults.addLast(secondDeferred)
            sessionVm.sendMessage()
            runCurrent()

            sessionVm.editInput("전송 중 새로 작성한 초안")
            sessionVm.openSession("sess-b", "Proj B")
            runCurrent()

            secondDeferred.complete(Result.success("running"))
            runCurrent()

            sessionVm.openSession("sess-a", "Proj A")
            runCurrent()
            assertEquals("전송 중 새로 작성한 초안", sessionVm.state.value.inputText)
            assertTrue(sessionVm.state.value.attachments.isEmpty())

            sessionVm.editInput("")
            val attOnlySent = sampleAttachment("att-only-sent", "only-sent.png")
            val attOnlyAdded = sampleAttachment("att-only-new", "only-new.png")
            sessionVm.addAttachment(attOnlySent)
            val thirdDeferred = CompletableDeferred<Result<String>>()
            pendingResults.addLast(thirdDeferred)
            sessionVm.sendMessage()
            runCurrent()

            sessionVm.addAttachment(attOnlyAdded)
            sessionVm.openSession("sess-b", "Proj B")
            runCurrent()

            thirdDeferred.complete(Result.success("running"))
            runCurrent()

            sessionVm.openSession("sess-a", "Proj A")
            runCurrent()
            assertEquals("", sessionVm.state.value.inputText)
            assertEquals(listOf(attOnlyAdded), sessionVm.state.value.attachments)

            sessionVm.closeSession()
            runCurrent()
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun attachmentOnlyConflictHidesAppendAndPostAssistantFollowUpUsesConflictDialog() {
        val attachment = sampleAttachment("att-only", "photo.png")
        var state by mutableStateOf(
            BriefingReducer.addAttachment(
                BriefingUiState(
                    sessionId = "sess-orch-1",
                    messages = listOf(
                        HomeChatMessage(
                            id = "m-assistant",
                            role = HomeChatRole.ASSISTANT,
                            text = "요약을 마쳤어요.",
                        ),
                    ),
                ),
                attachment,
            ),
        )
        var sendCount = 0

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot()),
                        state = state,
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onEdit = { state = BriefingReducer.edit(state, it) },
                        onSend = { sendCount += 1 },
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        onApplyStarter = { prompt, mode -> state = BriefingReducer.applyStarter(state, prompt, mode) },
                        onUndoStarter = { state = BriefingReducer.undoStarter(state) },
                        onDismissUndo = { state = BriefingReducer.dismissUndo(state) },
                    )
                }
            }
        }

        composeRule.onNodeWithText("다음에 할 일 정리하기").assertIsDisplayed().performClick()
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("starter-conflict-dialog").assertIsDisplayed()
        composeRule.onAllNodesWithTag("starter-conflict-append").assertCountEquals(0)
        composeRule.onAllNodesWithText("이어 붙이기").assertCountEquals(0)
        composeRule.onNodeWithTag("starter-conflict-overwrite").performScrollTo().assertIsDisplayed().performClick()
        composeRule.waitForIdle()

        assertEquals("다음에 할 일을 정리해 주세요.", state.input)
        assertEquals(listOf(attachment), state.attachments)
        assertEquals(0, sendCount)
    }

    @Test
    fun fontScale150WithUndoBannerAndCompactViewportReachesAllThreeStarterRows() {
        var viewportHeightDp by mutableStateOf(740)
        val state = BriefingReducer.applyStarter(
            state = BriefingUiState(sessionId = "sess-orch-1"),
            prompt = "아래 메모를 읽는 사람이 이해하기 쉽게 자연스럽게 다듬어 주세요.",
            mode = StarterDraftApplyMode.INSERT,
        )

        composeRule.setContent {
            val baseDensity = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(baseDensity.density, fontScale = 1.5f)) {
                AgentFlowTheme(darkTheme = true) {
                    Box(Modifier.width(360.dp).height(viewportHeightDp.dp)) {
                        BriefingScreen(
                            home = HomeUiState(activeHost = sampleHost(), snapshot = sampleSnapshot()),
                            state = state,
                            unreadCount = 0,
                            pendingConfirmCount = 0,
                            estopActive = false,
                            nowMs = 1_765_000_000_000L,
                            onEdit = {},
                            onSend = {},
                            onRetry = {},
                            onOpenSettings = {},
                            onOpenNotifications = {},
                            onOpenHalt = {},
                            onOpenPairing = {},
                            onOpenApprovals = {},
                            activeScope = MobileScope.MOBILE_STANDARD.wire,
                        )
                    }
                }
            }
        }

        val prompt = composeRule.onNodeWithText("무엇을 도와드릴까요?").getUnclippedBoundsInRoot()
        val directory = composeRule.onNodeWithText("내 봇과 그룹").getUnclippedBoundsInRoot()
        assertTrue(directory.top >= prompt.bottom + AgentFlowStartMetrics.directoryGap - 0.5.dp)
        for (heightDp in listOf(740, 480, 312, 740)) {
            viewportHeightDp = heightDp
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("home-starter-undo-banner").assertIsDisplayed()
            composeRule.onNodeWithTag("home-starter-undo-button").assertIsDisplayed()
            composeRule.onNodeWithTag("composer-input").assertIsDisplayed()
            val viewport = composeRule.onNodeWithTag("home-idle-scroll").fetchSemanticsNode()
            assertTrue(viewport.boundsInRoot.height >= with(composeRule.density) { 48.dp.toPx() })
            for (tag in listOf(
                "home-starter-row-polish-writing",
                "home-starter-row-organize-todos",
                "home-starter-row-continue-project",
            )) {
                val bounds = composeRule.onNodeWithTag(tag)
                    .performScrollTo()
                    .assertIsDisplayed()
                    .getUnclippedBoundsInRoot()
                assertTrue((bounds.bottom - bounds.top).value >= 48f)
                assertTrue(bounds.right.value <= 360.5f)
            }
        }
    }
}
