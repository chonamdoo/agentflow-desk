package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.prefs.LastChat
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class QuoteAnswerServerTest : PhoneServerCase() {

    @Test
    fun aRealAnswerIsQuotedIntoTheNextQuestion() {
        answerWith("모집 기간을 넣었어요.")
        val project = newProject("reading-club")
        val session = newConversation(project, "모임 준비")
        call("POST", "/api/sessions/$session/messages", """{"text":"모집 글을 써 줘"}""")
        await { savedItems(session, "assistant_message").isNotEmpty() }
        onPhone(LastChat(project, session)) {
            awaitText("모집 기간을 넣었어요.")
            await { compose.onAllNodesWithContentDescription("더 보기").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithContentDescription("더 보기").performClick()
            compose.onNodeWithText("이 답변으로 이어 묻기").performClick()
            compose.waitForIdle()
            compose.onNodeWithTag("composer-input").assertTextContains("> 모집 기간을 넣었어요.", substring = true)
            compose.onNodeWithTag("composer-input").performTextInput("언제까지야?")
            compose.onNodeWithTag("composer-primary-action").performClick()
            await { savedItems(session, "user_message").size == 2 }
        }
        val asked = savedItems(session, "user_message").last().toString()
        assertTrue(asked, "> 모집 기간을 넣었어요." in asked && "언제까지야?" in asked)
    }
}
