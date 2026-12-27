package com.agentflow.mobile.ui.screens

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.domain.repository.QueuedSummary
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ArchiveReadUnarchiveTest {
    @get:Rule
    val composeRule = createComposeRule()

    private fun savePng(hostView: View, fileName: String) {
        val dir = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val outDir = File(dir).apply { mkdirs() }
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

    private val archivedSessionOne = ProjectSessionSummary(
        sessionId = "s-1",
        projectId = "p-1",
        title = "첫 보관 대화",
        status = "idle",
        archivedAt = "2026-12-26T00:00:00.000Z",
    )

    private val archivedSessionTwo = ProjectSessionSummary(
        sessionId = "s-2",
        projectId = "p-1",
        title = "둘째 보관 대화",
        status = "completed",
        archivedAt = "2026-12-26T00:01:00.000Z",
    )

    @Test
    fun ownerArchiveRowsExposeOpenAndDirectUnarchiveWithoutConfirmation() {
        var openedId: String? = null
        var unarchivedId: String? = null
        composeRule.setContent {
            AgentFlowTheme {
                ArchiveListContent(
                    rows = listOf(archivedSessionOne, archivedSessionTwo),
                    loading = false,
                    error = null,
                    hasMore = false,
                    writable = true,
                    restoringId = null,
                    unarchiveNotice = null,
                    unarchiveError = null,
                    onOpen = { openedId = it.sessionId },
                    onUnarchive = { unarchivedId = it.sessionId },
                    onRetry = {},
                    onLoadMore = {},
                )
            }
        }
        composeRule.onNodeWithTag("archive-open-s-1").assertIsDisplayed().performClick()
        assertEquals("s-1", openedId)
        composeRule.onNodeWithTag("archive-unarchive-s-2").assertIsDisplayed().performClick()
        assertEquals("s-2", unarchivedId)
        composeRule.onNodeWithText("취소").assertDoesNotExist()
    }

    @Test
    fun readonlyArchiveRowsShowOpenOnlyAndHideUnarchive() {
        var openedId: String? = null
        composeRule.setContent {
            AgentFlowTheme {
                ArchiveListContent(
                    rows = listOf(archivedSessionOne),
                    loading = false,
                    error = null,
                    hasMore = false,
                    writable = false,
                    restoringId = null,
                    unarchiveNotice = null,
                    unarchiveError = null,
                    onOpen = { openedId = it.sessionId },
                    onUnarchive = {},
                    onRetry = {},
                    onLoadMore = {},
                )
            }
        }
        composeRule.onNodeWithTag("archive-open-s-1").assertIsDisplayed().performClick()
        assertEquals("s-1", openedId)
        composeRule.onNodeWithTag("archive-unarchive-s-1").assertDoesNotExist()
    }

    @Test
    fun failedUnarchiveKeepsRowAndShowsMismatchReason() {
        val mismatchReason = "작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요."
        composeRule.setContent {
            AgentFlowTheme {
                ArchiveListContent(
                    rows = listOf(archivedSessionOne),
                    loading = false,
                    error = null,
                    hasMore = false,
                    writable = true,
                    restoringId = null,
                    unarchiveNotice = null,
                    unarchiveError = "s-1" to mismatchReason,
                    onOpen = {},
                    onUnarchive = {},
                    onRetry = {},
                    onLoadMore = {},
                )
            }
        }
        composeRule.onNodeWithTag("archive-row-s-1").assertIsDisplayed()
        composeRule.onNodeWithTag("archive-unarchive-error-s-1").assertIsDisplayed()
        composeRule.onNodeWithText(mismatchReason).assertIsDisplayed()
    }

    @Test
    fun restoringDisablesUnarchiveButtonsWhileKeepingOpenEnabled() {
        composeRule.setContent {
            AgentFlowTheme {
                ArchiveListContent(
                    rows = listOf(archivedSessionOne, archivedSessionTwo),
                    loading = false,
                    error = null,
                    hasMore = false,
                    writable = true,
                    restoringId = "s-1",
                    unarchiveNotice = null,
                    unarchiveError = null,
                    onOpen = {},
                    onUnarchive = {},
                    onRetry = {},
                    onLoadMore = {},
                )
            }
        }
        composeRule.onNodeWithTag("archive-open-s-1").assertIsEnabled()
        composeRule.onNodeWithTag("archive-open-s-2").assertIsEnabled()
        composeRule.onNodeWithTag("archive-unarchive-s-1").assertIsNotEnabled()
        composeRule.onNodeWithTag("archive-unarchive-s-2").assertIsNotEnabled()
        composeRule.onNodeWithText("처리 중").assertIsDisplayed()
    }

    @Test
    fun archivedSessionShowsMessagesAndReadOnlyNoticeInsteadOfComposer() {
        val archivedNotice = "보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요."
        composeRule.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-1",
                        projectName = "샘플 프로젝트",
                        session = archivedSessionOne,
                        messages = persistentListOf(
                            ProjectSessionMessage(
                                messageId = "m-1",
                                role = BotChatRole.USER,
                                content = "지난 질문 내용",
                            ),
                            ProjectSessionMessage(
                                messageId = "m-2",
                                role = BotChatRole.ASSISTANT,
                                content = "지난 답변 내용",
                            ),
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
                    onBack = {},
                )
            }
        }
        composeRule.onNodeWithText("지난 질문 내용").assertIsDisplayed()
        composeRule.onNodeWithText("지난 답변 내용").assertIsDisplayed()
        composeRule.onNodeWithTag("project-session-archived-notice").assertIsDisplayed()
        composeRule.onNodeWithText(archivedNotice).assertIsDisplayed()
        composeRule.onNodeWithText("프로젝트 대화에 메시지 보내기").assertDoesNotExist()
    }

    @Test
    fun lockReasonPrioritizesArchivedBeforeReadOnlyAndActiveRemainsUnlocked() {
        assertEquals(
            ProjectSessionComposerLockReason.ARCHIVED,
            resolveProjectSessionComposerLockReason(
                scope = MobileScope.MOBILE_STANDARD.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                isArchived = true,
            ),
        )
        assertEquals(
            ProjectSessionComposerLockReason.ARCHIVED,
            resolveProjectSessionComposerLockReason(
                scope = MobileScope.MOBILE_READONLY.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                isArchived = true,
            ),
        )
        assertEquals(
            ProjectSessionComposerLockReason.OFFLINE,
            resolveProjectSessionComposerLockReason(
                scope = MobileScope.MOBILE_STANDARD.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                isOffline = true,
                isArchived = true,
            ),
        )
        assertNull(
            resolveProjectSessionComposerLockReason(
                scope = MobileScope.MOBILE_STANDARD.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                isArchived = false,
            ),
        )
        assertEquals(
            ProjectSessionComposerLockReason.SYNCING,
            resolveProjectSessionComposerLockReason(
                scope = MobileScope.MOBILE_STANDARD.wire,
                estopActive = false,
                hostMode = HostMode.NORMAL,
                sessionLoaded = false,
            ),
        )
    }

    @Test
    fun unloadedSessionHidesComposerWhileLoadingOrAfterError() {
        composeRule.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-missing",
                        projectName = "샘플 프로젝트",
                        session = null,
                        errorMessage = "불러오기 실패",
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
                )
            }
        }
        composeRule.onNodeWithText("대화 상태를 확인하고 있습니다…").assertIsDisplayed()
        composeRule.onNodeWithText("프로젝트 대화에 메시지 보내기").assertDoesNotExist()
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
    fun archiveListAndReadOnlySessionCaptureLightAndDarkAt320dp() {
        var darkMode by mutableStateOf(false)
        var showDetail by mutableStateOf(false)
        var hostView: View? = null
        composeRule.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = darkMode) {
                if (!showDetail) {
                    ArchiveListContent(
                        rows = listOf(archivedSessionOne, archivedSessionTwo),
                        loading = false,
                        error = null,
                        hasMore = false,
                        writable = true,
                        restoringId = null,
                        unarchiveNotice = null,
                        unarchiveError = "s-2" to "작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요.",
                        onOpen = {},
                        onUnarchive = {},
                        onRetry = {},
                        onLoadMore = {},
                    )
                } else {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = "s-1",
                            projectName = "샘플 프로젝트",
                            session = archivedSessionOne,
                            messages = persistentListOf(
                                ProjectSessionMessage("m-1", BotChatRole.USER, "보관된 질문"),
                                ProjectSessionMessage("m-2", BotChatRole.ASSISTANT, "보관된 답변"),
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
                        onBack = {},
                    )
                }
            }
        }
        composeRule.onNodeWithTag("archive-row-s-1").assertIsDisplayed()
        composeRule.runOnIdle { hostView?.let { savePng(it, "archive-list-light-320.png") } }
        composeRule.runOnIdle { darkMode = true }
        composeRule.waitForIdle()
        composeRule.runOnIdle { hostView?.let { savePng(it, "archive-list-dark-320.png") } }

        composeRule.runOnIdle {
            showDetail = true
            darkMode = false
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("project-session-archived-notice").assertIsDisplayed()
        composeRule.runOnIdle { hostView?.let { savePng(it, "archived-session-light-320.png") } }
        composeRule.runOnIdle { darkMode = true }
        composeRule.waitForIdle()
        composeRule.runOnIdle { hostView?.let { savePng(it, "archived-session-dark-320.png") } }
    }

    @Test
    fun unarchiveNoticeDistinguishesEmptyManualHeldMixedAndFailure() {
        assertEquals(
            "테스트 대화의 보관을 해제했어요.",
            unarchiveNoticeText("테스트", Result.success(QueuedSummary(total = 0, held = 0))),
        )
        assertEquals(
            "테스트 대화의 보관을 해제했어요. 기다리는 말 2개는 자동으로 보내지 않아요. 대화에서 하나씩 보내거나 취소할 수 있어요.",
            unarchiveNoticeText("테스트", Result.success(QueuedSummary(total = 2, held = 0))),
        )
        assertEquals(
            "테스트 대화의 보관을 해제했어요. 기다리는 말 2개는 휴대폰 권한이 바뀌어 멈춰 있어요. 컴퓨터에서 보내거나 지워 주세요.",
            unarchiveNoticeText("테스트", Result.success(QueuedSummary(total = 2, held = 2))),
        )
        assertEquals(
            "테스트 대화의 보관을 해제했어요. 기다리는 말 3개는 자동으로 보내지 않아요. 이 중 1개는 휴대폰 권한이 바뀌어 멈춰 있어 컴퓨터에서 보내거나 지워 주세요.",
            unarchiveNoticeText("테스트", Result.success(QueuedSummary(total = 3, held = 1))),
        )
        assertEquals(
            "테스트 대화의 보관을 해제했어요. 기다리는 말이 있는지 확인하지 못했어요.",
            unarchiveNoticeText("테스트", Result.failure(IllegalStateException("timeout"))),
        )
    }
}
