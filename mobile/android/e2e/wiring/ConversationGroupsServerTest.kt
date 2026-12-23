package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.prefs.LastChat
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
}
