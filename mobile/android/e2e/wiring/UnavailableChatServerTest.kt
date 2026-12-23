package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performTextReplacement
import androidx.lifecycle.Lifecycle
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.prefs.LastChat
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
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

    @Test
    fun aRealRefusalOfTheConversationShowsTheSameNotice() {
        val project = newProject("choir-notes")
        val session = newConversation(project, "연습 일정")
        val phone = Device(nodeToken(project), MobileScope.MOBILE_STANDARD.wire)
        val model = ProjectSessionViewModel(phone.sessions)
        compose.setContent {
            val state by model.state.collectAsState()
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = model::editInput,
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = model::refresh,
                    onBack = {},
                )
            }
        }
        compose.runOnIdle { model.openSession(session, projectName = "choir-notes") }
        awaitText("이 휴대폰에서 볼 수 없거나 없어진 대화예요.")
        compose.onNodeWithTag("conversation-unavailable").assertIsDisplayed()
        compose.onNodeWithText("다시 확인").assertIsDisplayed()
        compose.runOnIdle { model.closeSession(session) }
    }

    private fun nodeToken(projectId: String): String {
        val node = "node-android-unavailable"
        val issued = call(
            "POST",
            "/api/network/mobile-pair",
            """{"scope":"qa:node","nodeId":"$node","projectIds":["$projectId"],"platforms":["android"],"allowLoopback":true}""",
        )
        return call(
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"${issued.text("code")}","deviceName":"$node","scope":"qa:node"}""",
            token = null,
        ).text("sessionToken")
    }
}
