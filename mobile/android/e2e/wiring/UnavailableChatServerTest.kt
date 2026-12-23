package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performTextReplacement
import androidx.lifecycle.Lifecycle
import com.agentflow.mobile.prefs.LastChat
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class UnavailableChatServerTest : PhoneServerCase() {

    @Test
    fun aConversationRemovedFromTheRealServerKeepsTheDraftAndSaysWhy() {
        val project = newProject("reading-club")
        val session = newConversation(project, "모임 준비")
        onPhoneApp(LastChat(project, session)) { app, _ ->
            awaitText("모임 준비")
            await { compose.onAllNodesWithTag("composer-input").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("composer-input").performTextReplacement("쓰던 글")
            sqlite("DELETE FROM sessions WHERE id = '$session';")
            app.moveToState(Lifecycle.State.CREATED)
            app.moveToState(Lifecycle.State.RESUMED)
            awaitText("이 휴대폰에서 볼 수 없거나 없어진 대화예요.")
            compose.onNodeWithTag("composer-input").assertTextContains("쓰던 글")
            compose.onNodeWithText("모임 준비", substring = true).assertIsDisplayed()
        }
    }
}
