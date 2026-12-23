package com.agentflow.mobile

import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.ToolApprovalWait
import com.agentflow.mobile.ui.screens.ConversationGroup
import com.agentflow.mobile.ui.screens.ConversationRow
import com.agentflow.mobile.ui.screens.conversationGroupItems
import com.agentflow.mobile.ui.screens.conversationGroups
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
class ConversationGroupsTest {
    @get:Rule
    val compose = createComposeRule()

    private fun session(id: String, status: String, at: Long = 0L) =
        ProjectSessionSummary(sessionId = id, projectId = "p", title = "대화 $id", status = status, updatedAtEpochMs = at)

    private fun project(vararg sessions: ProjectSessionSummary) = RegisteredProject("p", "reading-club", sessions = persistentListOf(*sessions))

    private fun request(sessionId: String?, title: String, at: Long, needsYou: Boolean = true) = NotificationEntry(
        id = "$sessionId-$at",
        title = title,
        kindTag = "질문",
        createdAtEpochMs = at,
        isOpen = true,
        isError = false,
        cardState = CardState.NEEDS_YOU,
        sessionId = sessionId,
        needsYou = needsYou,
    )

    private fun ids(groups: Map<ConversationGroup, List<ConversationRow>>) =
        groups.mapValues { (_, rows) -> rows.map { it.session.sessionId to it.note } }

    @Test
    fun onlyConversationsThatNeedAnAnswerOrAreRunningAreGrouped() {
        val groups = conversationGroups(
            listOf(
                project(
                    session("idle", "idle"),
                    session("run-old", "running", 1),
                    session("run-new", "queued", 2),
                    session("ask", "running", 3),
                    session("wait", "waiting_approval", 4),
                    session("gone", "archived", 5),
                ),
            ),
            listOf(
                request("ask", "예전 질문", 1),
                request("ask", "어디에 배포할까요?", 9),
                request("run-old", "알림", 8, needsYou = false),
                request("gone", "보관된 대화 질문", 9),
                request(null, "대화 없는 요청", 9),
            ),
        )
        assertEquals(
            mapOf(
                ConversationGroup.NEEDS_YOU to listOf("wait" to "확인 필요", "ask" to "어디에 배포할까요?"),
                ConversationGroup.RUNNING to listOf("run-new" to "실행 중", "run-old" to "실행 중"),
            ),
            ids(groups),
        )
        assertEquals(listOf(ConversationGroup.NEEDS_YOU, ConversationGroup.RUNNING), groups.keys.toList())
    }

    @Test
    fun aConversationWaitingForAToolApprovalNeedsYouInsteadOfRunning() {
        val groups = conversationGroups(
            listOf(project(session("edit", "running", 2), session("both", "running", 1))),
            listOf(request("both", "어디에 배포할까요?", 5)),
            approvals = listOf(
                ToolApprovalWait("edit", "Edit (보통 위험)", 3),
                ToolApprovalWait("both", "Bash (높은 위험)", 9),
            ),
        )
        assertEquals(
            mapOf(ConversationGroup.NEEDS_YOU to listOf("edit" to "Edit (보통 위험)", "both" to "Bash (높은 위험)")),
            ids(groups),
        )
    }

    @Test
    fun theSearchTextFiltersGroupsByProjectAndConversationName() {
        val projects = listOf(project(session("a", "running"), session("b", "running")))
        assertEquals(1, conversationGroups(projects, emptyList(), " 대화 a ").getValue(ConversationGroup.RUNNING).size)
        assertEquals(2, conversationGroups(projects, emptyList(), "READING").getValue(ConversationGroup.RUNNING).size)
        assertEquals(emptyMap<ConversationGroup, Any>(), conversationGroups(projects, emptyList(), "없는 이름"))
    }

    @Test
    fun aRowOpensItsConversationAndLongGroupsExpand() {
        val opened = mutableListOf<String>()
        val groups = conversationGroups(
            listOf(project(*Array(7) { session("s$it", "running", 10L - it) })),
            listOf(request("s0", "이 변경을 적용할까요?", 1)),
        )
        compose.setContent {
            AgentFlowTheme { LazyColumn { conversationGroupItems(groups) { opened += it.session.sessionId } } }
        }
        compose.onNodeWithText("확인 필요 1").assertIsDisplayed()
        compose.onNodeWithText("진행 중 6").assertIsDisplayed()
        compose.onNode(hasText("대화 s0") and hasText("reading-club · 이 변경을 적용할까요?")).assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithTag("conversation-row-s6").assertDoesNotExist()
        compose.onNodeWithText("1개 더 보기").performClick()
        compose.onNodeWithTag("conversation-row-s6").performClick()
        assertEquals(listOf("s0", "s6"), opened)
    }
}
