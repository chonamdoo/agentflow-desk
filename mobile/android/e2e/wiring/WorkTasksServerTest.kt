package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.prefs.LastChat
import kotlinx.serialization.json.jsonObject
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class WorkTasksServerTest : PhoneServerCase() {

    @Test
    fun aRealServerWithoutWorkTasksShowsNoneAndArchivesFromTheScreen() {
        val project = newProject("reading-club")
        val session = newConversation(project, "모임 준비", role = "pm")
        onPhone(LastChat(project, session)) {
            awaitText("모임 준비")
            await { compose.onAllNodesWithTag("composer-input").fetchSemanticsNodes().isNotEmpty() }
            listOf("work-tasks-strip", "work-tasks-failed").forEach { compose.onAllNodesWithTag(it).assertCountEquals(0) }
            compose.onNode(isSelectable() and hasText("프로젝트")).performClick()
            await { compose.onAllNodesWithTag("project-$project").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("project-$project").performClick()
            compose.onNodeWithText("이슈 · PR").performClick()
            compose.onNodeWithText("보관").performScrollTo().performClick()
            compose.onNode(hasText("보관") and hasAnyAncestor(isDialog())).performClick()
            await { call("GET", "/api/sessions/$session").getValue("session").jsonObject.text("status") == "archived" }
        }
    }
}
