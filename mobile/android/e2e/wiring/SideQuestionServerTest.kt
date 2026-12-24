package com.agentflow.mobile.e2e

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.SideChatRepositoryImpl
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.LastChat
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SideQuestionServerTest : PhoneServerCase() {
    private val inSheet get() = hasAnyAncestor(hasTestTag("side-chat-sheet"))

    private fun askAside(question: String) {
        awaitText("모임 준비")
        await { compose.onAllNodesWithTag("composer-plus-button").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("composer-plus-button").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("composer-side-chat-option").pressInSheet()
        compose.waitForIdle()
        compose.onNode(hasSetTextAction() and inSheet).performTextInput(question)
        compose.onNode(hasTestTag("composer-primary-action") and inSheet).pressInSheet()
    }

    private fun SemanticsNodeInteraction.pressInSheet() {
        assertIsDisplayed().assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
    }

    @Test
    fun aRealSideQuestionIsAnsweredWithoutTouchingTheConversationAndRefusedForReadonly() {
        answerWith("마감일부터 계산해요.")
        val project = newProject("reading-club")
        val main = newConversation(project, "모임 준비")
        val token = pairedToken(MobileScope.MOBILE_READONLY)
        val host: HostProfile = Device(token, MobileScope.MOBILE_STANDARD.wire).host
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val refused = SideChatRepositoryImpl(
            InMemoryHostRepository(listOf(host), token),
            registry,
            NetworkModule.provideBotParityApi(NetworkModule.provideRetrofit(http, json)),
            SessionExpiry(),
            json,
        )
        assertTrue(runBlocking { refused.start(host, main, "언제부터 계산해?") }.isFailure)

        onPhone(LastChat(project, main)) {
            askAside("언제부터 계산해?")
            awaitText("마감일부터 계산해요.")
        }
        assertEquals(0, savedItems(main, "user_message").size + savedItems(main, "assistant_message").size)
    }

    @Test
    fun aRealSideQuestionAskedBackIsAnsweredFromThePhone() {
        val project = newProject("reading-club")
        val main = newConversation(project, "모임 준비")
        onPhone(LastChat(project, main)) {
            askAside("어디에 배포해?")
            await { compose.onAllNodesWithTag("session-question-option-req-1-q0_o1").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("session-question-option-req-1-q0_o1").performScrollTo().pressInSheet()
            compose.onNodeWithTag("session-question-submit-req-1").performScrollTo().pressInSheet()
            waitForFile("replies.log")
        }
        val delivered = File(root, "replies.log").readLines().single()
        assertTrue(delivered, "\"어디에 배포할까요?\":\"운영\"" in delivered)
    }
}
