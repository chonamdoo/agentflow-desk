package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionQuestionOption
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.NotificationsScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.canResolveInboxEntry
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
class NotificationsResolveAndPinsTest {
    @get:Rule
    val compose = createComposeRule()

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
    fun resolveAndDismissButtonsHiddenForQuestionApprovalConflictAndAfEntries() {
        val entries = listOf(
            NotificationEntry(
                id = "ib-info",
                title = "완료 안내 알림",
                kindTag = "안내",
                createdAtEpochMs = 4_500L,
                isOpen = true,
                isError = false,
                cardState = CardState.IDLE,
                rawKind = "info",
            ),
            NotificationEntry(
                id = "ib-question",
                title = "배포 환경 질문",
                kindTag = "질문",
                createdAtEpochMs = 4_000L,
                isOpen = true,
                isError = false,
                cardState = CardState.NEEDS_YOU,
                rawKind = "question",
            ),
            NotificationEntry(
                id = "ib-approval",
                title = "외부 전송 승인",
                kindTag = "승인",
                createdAtEpochMs = 3_500L,
                isOpen = true,
                isError = false,
                cardState = CardState.NEEDS_YOU,
                rawKind = "approval",
            ),
            NotificationEntry(
                id = "ib-conflict",
                title = "작업 충돌 확인",
                kindTag = "충돌",
                createdAtEpochMs = 3_000L,
                isOpen = true,
                isError = false,
                cardState = CardState.NEEDS_YOU,
                rawKind = "conflict",
            ),
            NotificationEntry(
                id = "af:proj:card:attach_failed",
                title = "실행 연결 실패",
                kindTag = "연결 실패",
                createdAtEpochMs = 2_500L,
                isOpen = true,
                isError = true,
                cardState = CardState.BLOCKED,
                rawKind = "attach_failed",
            ),
            NotificationEntry(
                id = "ib-closed",
                title = "이미 닫힌 알림",
                kindTag = "안내",
                createdAtEpochMs = 1_000L,
                isOpen = false,
                isError = false,
                cardState = CardState.IDLE,
                rawKind = "info",
            ),
        )

        assertTrue(canResolveInboxEntry(entries[0]))
        assertFalse(canResolveInboxEntry(entries[1]))
        assertFalse(canResolveInboxEntry(entries[2]))
        assertFalse(canResolveInboxEntry(entries[3]))
        assertFalse(canResolveInboxEntry(entries[4]))
        assertFalse(canResolveInboxEntry(entries[5]))
        assertFalse(
            canResolveInboxEntry(
                NotificationEntry(
                    id = "wreq-mail",
                    title = "홍보 메일 발송 승인",
                    kindTag = "승인",
                    createdAtEpochMs = 1L,
                    isOpen = true,
                    isError = false,
                    cardState = CardState.NEEDS_YOU,
                    sessionId = "session-mail",
                    rawKind = "approval",
                    projectId = "project-1",
                    requestId = "wreq-mail",
                ),
            ),
        )

        val calls = mutableListOf<Pair<String, String>>()
        var darkTheme by mutableStateOf(false)
        var hostView: View? = null
        compose.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = darkTheme) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    NotificationsScreen(
                        entries = entries,
                        connected = true,
                        filter = NotificationFilter.ALL,
                        lastReadEpochMs = 0L,
                        nowMs = 5_000L,
                        onSelectFilter = {},
                        onMarkAllRead = {},
                        routeFor = { null },
                        onOpenRoute = {},
                        onBack = {},
                        writable = true,
                        onResolve = { id, status -> calls += id to status },
                    )
                }
            }
        }
        compose.waitForIdle()
        compose.onNodeWithText("완료 안내 알림").assertIsDisplayed()
        compose.onNodeWithText("배포 환경 질문").assertIsDisplayed()
        listOf("ib-question", "ib-approval", "ib-conflict", "af:proj:card:attach_failed", "ib-closed").forEach { id ->
            compose.onAllNodesWithTag("inbox-dismiss-$id").assertCountEquals(0)
            compose.onAllNodesWithTag("inbox-resolve-$id").assertCountEquals(0)
        }
        savePng(requireNotNull(hostView), "notifications-light-320.png")

        compose.runOnIdle { darkTheme = true }
        compose.waitForIdle()
        savePng(requireNotNull(hostView), "notifications-dark-320.png")

        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("inbox-dismiss-ib-info"))
        compose.onNodeWithTag("inbox-dismiss-ib-info").performClick()
        compose.onNodeWithTag("inbox-resolve-ib-info").performClick()
        assertEquals(
            listOf("ib-info" to "dismissed", "ib-info" to "resolved"),
            calls,
        )
    }

    @Test
    fun prunePinnedSessionsPreservesArchivedAndDropsDeleted() {
        val prefs = DevicePrefs(RuntimeEnvironment.getApplication())
        val hostId = "host-pin-test"
        prefs.setPinnedSessions(hostId, setOf("s-active", "s-archived-at", "s-archived-status", "s-deleted"))
        val knownIds = DeskMappers.mapKnownSessionIds(
            listOf(
                SessionDto(id = "s-active", projectId = "p1", status = "idle"),
                SessionDto(id = "s-archived-at", projectId = "p1", archivedAt = "2026-12-26T00:00:00Z"),
                SessionDto(id = "s-archived-status", projectId = "p1", status = "archived"),
            ),
        )
        prefs.prunePinnedSessions(hostId, knownIds)
        assertEquals(
            setOf("s-active", "s-archived-at", "s-archived-status"),
            prefs.pinnedSessions(hostId),
        )
    }

    @Test
    fun protectedKindsFromSiftPolicyCannotBeResolvedOrDismissed() {
        val protectedKinds = listOf("setup_change", "pr_review", "spec_approval", "triage")
        val entries = protectedKinds.mapIndexed { idx, kind ->
            NotificationEntry(
                id = "ib-protected-$kind",
                title = "보호 알림 $kind",
                kindTag = kind,
                createdAtEpochMs = 1_000L + idx,
                isOpen = true,
                isError = false,
                cardState = CardState.NEEDS_YOU,
                rawKind = kind,
            )
        }
        entries.forEach { entry ->
            assertFalse(entry.rawKind, canResolveInboxEntry(entry))
        }
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    NotificationsScreen(
                        entries = entries,
                        connected = true,
                        filter = NotificationFilter.ALL,
                        lastReadEpochMs = 0L,
                        nowMs = 5_000L,
                        onSelectFilter = {},
                        onMarkAllRead = {},
                        routeFor = { null },
                        onOpenRoute = {},
                        onBack = {},
                        writable = true,
                        onResolve = { _, _ -> },
                    )
                }
            }
        }
        entries.forEach { entry ->
            compose.onAllNodesWithTag("inbox-dismiss-${entry.id}").assertCountEquals(0)
            compose.onAllNodesWithTag("inbox-resolve-${entry.id}").assertCountEquals(0)
        }
    }

    @Test
    fun deletedSessionBlocksComposerQuestionsAndHidesLoadErrorCard() {
        val question = SessionUserQuestion(
            requestId = "r-del",
            status = "in_progress",
            questions = persistentListOf(
                SessionQuestion(
                    id = "q0",
                    question = "계속할까요?",
                    options = persistentListOf(SessionQuestionOption("o1", "예")),
                    multiSelect = false,
                    allowFreeText = false,
                ),
            ),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = "s-del",
                            session = ProjectSessionSummary(
                                sessionId = "s-del",
                                projectId = "p1",
                                title = "삭제된 대화",
                                status = "idle",
                            ),
                            messages = persistentListOf(
                                ProjectSessionMessage(
                                    messageId = "m-q",
                                    role = BotChatRole.ASSISTANT,
                                    content = "계속할까요?",
                                    userQuestion = question,
                                ),
                            ),
                            errorMessage = "대화 없음",
                            isDeleted = true,
                        ),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        onAnswerQuestion = { _, _ -> },
                    )
                }
            }
        }
        compose.onNodeWithTag("session-deleted-notice").assertIsDisplayed()
        compose.onNodeWithText("대화를 불러오지 못했어요").assertDoesNotExist()
        compose.onNodeWithText("프로젝트 대화에 메시지 보내기").assertDoesNotExist()
        compose.onNodeWithText("다른 기기에서 삭제된 대화라 답할 수 없어요.").assertExists()
        compose.onNodeWithTag("session-question-submit-r-del").assertIsNotEnabled()
    }
}
