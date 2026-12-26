package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SubagentItem
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.domain.subagent.SubagentUiState
import com.agentflow.mobile.ui.screens.NaraConversationCardDeck
import com.agentflow.mobile.ui.screens.NaraDeckEntry
import com.agentflow.mobile.ui.screens.NaraInboxSiftPolicy
import com.agentflow.mobile.ui.screens.NaraPendingQueueBubble
import com.agentflow.mobile.ui.screens.NaraQueuedMessageItem
import com.agentflow.mobile.ui.screens.NaraStoppedWorkCopy
import com.agentflow.mobile.ui.screens.NaraTurnFileBundle
import com.agentflow.mobile.ui.screens.NaraTurnFileItem
import com.agentflow.mobile.ui.screens.NotificationsScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionTodoSheet
import com.agentflow.mobile.ui.screens.isExecutableFileName
import com.agentflow.mobile.ui.screens.isInaccessibleSessionError
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionWorkItemsActions
import com.agentflow.mobile.viewmodel.SessionWorkItemsUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class NaraChatInboxTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun siftPolicyProtectsAllSevenKindsAndShowsGuardNoteInNotificationsScreen() {
        val protectedKinds = listOf(
            "approval",
            "question",
            "triage",
            "spec_approval",
            "pr_review",
            "conflict",
            "setup_change",
        )
        protectedKinds.forEach { kind ->
            assertTrue("expected protected kind: $kind", NaraInboxSiftPolicy.isProtectedKind("  ${kind.uppercase()} "))
        }
        assertFalse(NaraInboxSiftPolicy.isProtectedKind("info"))
        assertFalse(NaraInboxSiftPolicy.isProtectedKind("custom_notice"))

        val entries = listOf(
            NotificationEntry(
                id = "n1",
                title = "배포 승인",
                kindTag = "approval",
                createdAtEpochMs = 1_000L,
                isOpen = true,
                isError = false,
                cardState = CardState.NEEDS_YOU,
            ),
            NotificationEntry(
                id = "n2",
                title = "일반 알림",
                kindTag = "info",
                createdAtEpochMs = 2_000L,
                isOpen = true,
                isError = false,
                cardState = CardState.IDLE,
            ),
        )
        val partition = NaraInboxSiftPolicy.partition(entries)
        assertEquals(listOf("n1"), partition.protected.map { it.id })
        assertEquals(listOf("n2"), partition.siftable.map { it.id })

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NotificationsScreen(
                    entries = entries,
                    connected = true,
                    filter = NotificationFilter.ALL,
                    lastReadEpochMs = 0L,
                    nowMs = 3_000L,
                    onSelectFilter = {},
                    onMarkAllRead = {},
                    routeFor = { null },
                    onOpenRoute = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithTag("nara-sift-protected-note").assertIsDisplayed()
        compose.onNodeWithText("보호 항목 1건은 한 번에 닫지 않아요").assertIsDisplayed()
    }

    @Test
    fun cardDeckCollapsesExpandsRespectsOfflineAndBlockingAsk() {
        val entries = listOf(
            NaraDeckEntry(id = "turn", title = "답을 만드는 중", detail = "진행 중"),
            NaraDeckEntry(id = "todo", title = "할 일 1/3", detail = "정리"),
            NaraDeckEntry(id = "host", title = "메모리 부족", detail = "90%", isCritical = true),
        )
        var offline by mutableStateOf(false)
        var hasBlockingAsk by mutableStateOf(false)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraConversationCardDeck(
                    entries = entries,
                    offline = offline,
                    hasBlockingAsk = hasBlockingAsk,
                    deckKey = "s-deck",
                )
            }
        }
        compose.onNodeWithText("외 2").assertIsDisplayed()
        compose.onNodeWithTag("nara-card-deck-toggle").performClick()
        compose.onNodeWithText("지금 3").assertIsDisplayed()
        compose.onNodeWithText("접기").performClick()
        compose.onNodeWithText("외 2").assertIsDisplayed()

        compose.runOnIdle { hasBlockingAsk = true }
        compose.onNodeWithText("메모리 부족").assertIsDisplayed()
        compose.onAllNodesWithTag("nara-card-deck-item-todo").assertCountEquals(0)

        compose.runOnIdle { offline = true }
        compose.onAllNodesWithTag("nara-card-deck").assertCountEquals(0)
    }

    @Test
    fun pendingQueueBubbleTriggersSendNowHoldCancelAndLocksOffline() {
        val actions = mutableListOf<String>()
        var offline by mutableStateOf(false)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraPendingQueueBubble(
                    items = listOf(
                        NaraQueuedMessageItem("q1", "먼저 보낸 말"),
                        NaraQueuedMessageItem("q2", "새로 보낸 말"),
                    ),
                    offline = offline,
                    onSendNow = { actions += "send:$it" },
                    onKeepAfterTurn = { actions += "hold:$it" },
                    onCancel = { actions += "cancel:$it" },
                )
            }
        }
        compose.onNodeWithText("기다리는 말 1").assertIsDisplayed()
        compose.onNodeWithText(NaraStoppedWorkCopy.SEND_NOW_WARNING).assertIsDisplayed()
        compose.onNodeWithTag("nara-queue-send-now").performClick()
        compose.onNodeWithTag("nara-queue-after-turn").performClick()
        compose.onNodeWithTag("nara-queue-cancel").performClick()
        assertEquals(listOf("send:q2", "hold:q2", "cancel:q2"), actions)

        compose.runOnIdle { offline = true }
        compose.onNodeWithTag("nara-queue-send-now").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-after-turn").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-cancel").assertIsNotEnabled()
    }

    @Test
    fun executableFileBundleRequiresSafetyAlertBeforeViewingContent() {
        assertTrue(isExecutableFileName("deploy.sh"))
        assertTrue(isExecutableFileName("Tool.APP"))
        assertTrue(isExecutableFileName("run.command"))
        assertFalse(isExecutableFileName("notes.md"))

        val opened = mutableListOf<String>()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost {
                    NaraTurnFileBundle(
                        files = listOf(
                            NaraTurnFileItem("setup.sh", "2 KB"),
                            NaraTurnFileItem("report.md", "4 KB"),
                        ),
                        onViewContent = { opened += it.name },
                    )
                }
            }
        }
        compose.onNodeWithText("파일 2개 만듦").assertIsDisplayed()
        compose.onNodeWithText("setup.sh").performClick()
        assertTrue(opened.isEmpty())
        compose.onNodeWithText("이 파일은 여기서 실행하지 않아요").assertIsDisplayed()
        compose.onNodeWithText("내용 보기").performClick()
        assertEquals(listOf("setup.sh"), opened)

        compose.onNodeWithText("report.md").performClick()
        assertEquals(listOf("setup.sh", "report.md"), opened)
    }

    @Test
    fun projectSessionShowsUnifiedInaccessibleNoteAndSubagentStopUnknownCopy() {
        assertTrue(isInaccessibleSessionError("HTTP 404 session_not_found"))
        assertTrue(isInaccessibleSessionError("403 project_forbidden"))
        assertFalse(isInaccessibleSessionError("timeout while streaming"))

        var backClicks = 0
        val subagent = SubagentItem(
            itemId = "sub-1",
            sessionId = "s-1",
            childThreadId = "child-1",
            title = "코드 정리",
            status = SubagentStatus.IN_PROGRESS,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-1",
                        projectName = "Nara",
                        session = ProjectSessionSummary(
                            sessionId = "s-1",
                            projectId = "p-1",
                            title = "대화 1",
                            provider = "claude",
                            model = "sonnet",
                            status = "running",
                        ),
                        errorMessage = "HTTP 404 session_not_found",
                        subagents = SubagentUiState(
                            items = persistentListOf(subagent),
                            stopUnknownItemIds = persistentSetOf("sub-1"),
                        ),
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = { backClicks += 1 },
                )
            }
        }
        compose.onNodeWithTag("nara-inaccessible-session-note").assertIsDisplayed()
        compose.onNodeWithText(NaraStoppedWorkCopy.INACCESSIBLE_TITLE).assertIsDisplayed()
        compose.onNodeWithTag("nara-input-meta").assertIsDisplayed()
        compose.onNodeWithText("목록으로").performClick()
        assertEquals(1, backClicks)
        compose.onNodeWithText(NaraStoppedWorkCopy.STOP_UNKNOWN).performScrollTo().assertIsDisplayed()
    }

    @Test
    fun sessionTodoSheetRespectsActiveNaraSheetSlotGuard() {
        val controller = NaraSheetController()
        controller.openSheet("existing-sheet")
        var dismissed = false
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller) {
                    SessionTodoSheet(
                        sessionId = "s-1",
                        state = SessionWorkItemsUiState(),
                        canEdit = false,
                        lockReason = null,
                        isArchived = false,
                        actions = SessionWorkItemsActions(),
                        onDismiss = { dismissed = true },
                    )
                }
            }
        }
        compose.onAllNodesWithTag("session_todo_sheet").assertCountEquals(0)
        assertTrue(dismissed)
        assertEquals("existing-sheet", controller.activeSheetId)
    }
}
