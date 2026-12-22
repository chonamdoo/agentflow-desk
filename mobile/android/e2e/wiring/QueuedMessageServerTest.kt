package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.File
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class QueuedMessageServerTest : WiringServerCase() {
    private var shown by mutableStateOf<Pair<ProjectSessionViewModel, MobileScope>?>(null)

    private fun holdAnswers() = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "root=\${0%/bin/*}",
            "IFS= read -r first || first=",
            "case \"\$* \$first\" in *--no-session-persistence*) exit 0 ;; esac",
            "i=0; while [ ! -e \"\$root/go\" ] && [ \$i -lt 600 ]; do /bin/sleep 0.05; i=\$((i+1)); done",
            "printf '{\"type\":\"assistant\",\"message\":{\"id\":\"msg-%s\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"답했어요\"}]}}\\n' \"\$\$\"",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"답했어요\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    private fun detail(sessionId: String): JsonObject = call("GET", "/api/sessions/$sessionId")

    private fun savedMessages(sessionId: String) = detail(sessionId).getValue("items").jsonArray
        .map { it.jsonObject.getValue("item").jsonObject }.filter { it.text("kind") == "user_message" }

    private fun saysText(text: String) = compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun open(sessionId: String, scope: MobileScope) {
        val vm = ProjectSessionViewModel(Device(pairedToken(scope), scope.wire).sessions)
        compose.runOnIdle {
            shown = vm to scope
            vm.openSession(sessionId)
        }
        await { vm.state.value.messages.isNotEmpty() || vm.state.value.session?.isActiveTurn == false }
    }

    private fun showConversation() = compose.setContent {
        shown?.let { (vm, scope) ->
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
                    scope = scope.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = vm::editInput,
                    onSendMessage = vm::sendMessage,
                    onInterrupt = { vm.interruptTurn() },
                    onReturnToDraft = vm::returnToDraft,
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
    }

    private fun say(text: String) {
        compose.onNodeWithTag("composer-input").performTextReplacement(text)
        compose.onNodeWithTag("composer-primary-action").performClick()
        await { saysText(text) && shown!!.first.state.value.inputText.isEmpty() }
    }

    private fun queueTwo(): String {
        holdAnswers()
        val sessionId = createSession("줄 선 말")
        showConversation()
        open(sessionId, MobileScope.MOBILE_STANDARD)
        say("첫 말")
        await { shown!!.first.state.value.session?.isActiveTurn == true }
        say("둘째 말")
        await { saysText("답변이 끝나면 이어서 볼게요") }
        return sessionId
    }

    @Test
    fun aQueuedMessageIsMarkedAfterReopeningAndBecomesOrdinaryWhenAnswered() {
        val sessionId = queueTwo()
        open(sessionId, MobileScope.MOBILE_READONLY)
        await { saysText("둘째 말") }
        compose.onAllNodesWithText("답변이 끝나면 이어서 볼게요").assertCountEquals(1)

        File(root, "go").writeText("")
        await { detail(sessionId).getValue("session").jsonObject.text("status") == "idle" }
        open(sessionId, MobileScope.MOBILE_STANDARD)
        await { saysText("둘째 말") }
        compose.onAllNodesWithText("답변이 끝나면 이어서 볼게요").assertCountEquals(0)
        compose.onAllNodesWithText("답했어요").assertCountEquals(2)
    }

    @Test
    fun aMessageDroppedByStoppingReturnsToTheComposerWithoutSending() {
        val sessionId = queueTwo()
        compose.onNodeWithTag("composer-primary-action").performClick()
        compose.onNodeWithText("이 대화 작업 중단").performClick()
        await { saysText("보내지 않은 말이에요.") }
        compose.onAllNodesWithText("답변이 끝나면 이어서 볼게요").assertCountEquals(0)

        val before = savedMessages(sessionId)
        compose.onNodeWithTag("composer-input").performTextReplacement("쓰던 글")
        compose.onNodeWithText("입력창에 넣기").performScrollTo().performClick()
        compose.onNodeWithTag("composer-input").assertTextContains("쓰던 글\n둘째 말")
        assertEquals(before, savedMessages(sessionId))

        open(sessionId, MobileScope.MOBILE_READONLY)
        await { saysText("보내지 않은 말이에요.") }
        compose.onAllNodesWithText("입력창에 넣기").assertCountEquals(0)
    }
}
