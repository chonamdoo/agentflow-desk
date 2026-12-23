package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.prefs.LastChat
import java.io.File
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ConversationGroupsServerTest : PhoneServerCase() {

    @Test
    fun aRealConversationWaitingForAnAnswerIsListedFirstAndOpens() {
        val project = newProject("reading-club")
        val quiet = newConversation(project, "모임 준비")
        val asking = newConversation(project, "회귀 점검")
        call("POST", "/api/sessions/$asking/messages", """{"text":"배포해 줘"}""")
        await { call("GET", "/api/snapshot")["inbox"].toString().contains(asking) }
        onPhone(LastChat(project, quiet)) {
            awaitText("모임 준비")
            compose.onNode(isSelectable() and hasText("프로젝트")).performClick()
            val row = hasTestTag("conversation-row-$asking") and hasAnyAncestor(hasTestTag("conversation-group-needs_you"))
            await { compose.onAllNodes(row).fetchSemanticsNodes().isNotEmpty() }
            compose.onAllNodesWithTag("conversation-row-$quiet").assertCountEquals(0)
            compose.onNode(row).performClick()
            awaitText("어디에 배포할까요?")
        }
    }

    @Test
    fun aRealConversationWaitingForAToolApprovalNeedsYou() {
        askToEditOnEveryTurn()
        val project = newProject("choir-notes")
        val quiet = newConversation(project, "연습 일정")
        val editing = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"agent","autonomy":"supervised","projectId":"$project","title":"악보 고치기"}""",
        ).text("sessionId")
        call("POST", "/api/sessions/$editing/messages", """{"text":"고쳐 줘"}""")
        await { call("GET", "/api/tool-approvals?status=pending").toString().contains(editing) }
        onPhone(LastChat(project, quiet)) {
            awaitText("연습 일정")
            compose.onNode(isSelectable() and hasText("프로젝트")).performClick()
            val row = hasTestTag("conversation-row-$editing") and hasAnyAncestor(hasTestTag("conversation-group-needs_you"))
            await { compose.onAllNodes(row and hasText("Edit (", substring = true)).fetchSemanticsNodes().isNotEmpty() }
        }
    }

    private fun askToEditOnEveryTurn() = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "case \"\$*\" in *--no-session-persistence*) exit 0 ;; esac",
            "IFS= read -r first || first=",
            "printf '%s\\n' \"{\\\"type\\\":\\\"control_request\\\",\\\"request_id\\\":\\\"req-\$\$\\\",\\\"request\\\":{\\\"subtype\\\":\\\"can_use_tool\\\",\\\"tool_name\\\":\\\"Edit\\\",\\\"input\\\":{\\\"file_path\\\":\\\"notes.md\\\",\\\"old_string\\\":\\\"a\\\",\\\"new_string\\\":\\\"b\\\"}}}\"",
            "IFS= read -r reply",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )
}
