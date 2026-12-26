package com.agentflow.mobile.ui.screens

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
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ArchiveReadUnarchiveTest {
    @get:Rule
    val composeRule = createComposeRule()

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
    }
}
