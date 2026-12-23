package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.api.QueuedTurnNetworkModule
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.QueuedTurnRepositoryImpl
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.actionsUi
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.QueuedTurnViewModel
import java.io.File
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class QueuedOnArchiveServerTest : WiringServerCase() {
    private class Phone(
        val host: HostProfile,
        val scope: MobileScope,
        val conversation: ProjectSessionViewModel,
        val actions: QueuedTurnViewModel,
    )

    private var shown by mutableStateOf<Phone?>(null)

    private fun holdAnswers() = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "root=\${0%/bin/*}",
            "IFS= read -r first || first=",
            "case \"\$* \$first\" in *--no-session-persistence*) exit 0 ;; esac",
            "i=0; while [ ! -e \"\$root/go\" ] && [ \$i -lt 600 ]; do /bin/sleep 0.05; i=\$((i+1)); done",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"답했어요\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    private fun queue(sessionId: String) = call("GET", "/api/sessions/$sessionId/queue").getValue("messages").jsonArray
        .map { it.jsonObject }

    private fun tagged(prefix: String) = compose.onNode(
        SemanticsMatcher("tag starts with $prefix") {
            it.config.getOrNull(SemanticsProperties.TestTag)?.startsWith(prefix) == true
        },
    )

    private fun exists(prefix: String) = runCatching { tagged(prefix).assertExists() }.isSuccess

    private fun says(text: String) = compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    @Test
    fun aMessageKeptThroughArchivingIsShownAndTheServersRefusalIsExplained() {
        holdAnswers()
        val sessionId = createSession("보관한 대화")
        fun send(text: String) =
            call("POST", "/api/sessions/$sessionId/messages", """{"input":{"text":"$text"},"whenBusy":"queue"}""")
        send("첫 말")
        send("남은 말")
        assertEquals(1, queue(sessionId).size)
        call("POST", "/api/sessions/$sessionId/archive", "{}")
        File(root, "go").writeText("")
        call("POST", "/api/sessions/$sessionId/unarchive", "{}")

        compose.setContent {
            shown?.let { phone ->
                val state by phone.conversation.state.collectAsState()
                AgentFlowTheme {
                    ProjectSessionScreen(
                        state = state,
                        scope = phone.scope.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = phone.conversation::editInput,
                        onSendMessage = phone.conversation::sendMessage,
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        queuedTurns = phone.actions.actionsUi(phone.host, sessionId, phone.conversation::refresh),
                    )
                }
            }
        }

        open(sessionId, MobileScope.MOBILE_STANDARD, MobileScope.MOBILE_STANDARD)
        await { says("남은 말") && exists("queued-delete-") }

        tagged("queued-delete-").performScrollTo().performClick()
        await { says("이 말은 휴대폰에서 바꿀 수 없어요. 컴퓨터에서 해 주세요.") || queue(sessionId).isEmpty() }
        assertEquals(1, queue(sessionId).size)

        tagged("queued-send-").performScrollTo().performClick()
        await { shown!!.actions.state.value.pendingId == null && shown!!.actions.state.value.failure != null }
        assertEquals(1, queue(sessionId).size)

        open(sessionId, MobileScope.MOBILE_READONLY, MobileScope.MOBILE_READONLY)
        await { exists("queued-delete-") }
        tagged("queued-delete-").assertIsNotEnabled()
        tagged("queued-send-").assertIsNotEnabled()

        open(sessionId, MobileScope.MOBILE_READONLY, MobileScope.MOBILE_STANDARD)
        await { exists("queued-delete-") }
        tagged("queued-delete-").performScrollTo().performClick()
        await { shown!!.actions.state.value.failure != null }
        assertEquals(1, queue(sessionId).size)

        open(sessionId, null, MobileScope.MOBILE_STANDARD)
        await { exists("queued-delete-") }
        tagged("queued-delete-").performScrollTo().performClick()
        await { queue(sessionId).isEmpty() && !says("남은 말") }
        compose.onAllNodesWithText("남은 말").assertCountEquals(0)
    }

    private fun open(sessionId: String, paired: MobileScope?, shownAs: MobileScope) {
        val token = paired?.let(::pairedToken) ?: "af2559_android_live_token_0123456789abcdef0123456789"
        val device = Device(token, shownAs.wire)
        val registry = ActiveHostRegistry().apply { update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs) }
        val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        val repository = QueuedTurnRepositoryImpl(
            InMemoryHostRepository(listOf(device.host), token),
            registry,
            QueuedTurnNetworkModule.provideQueuedTurnApi(retrofit),
            SessionExpiry(),
            json,
        )
        val phone = Phone(device.host, shownAs, ProjectSessionViewModel(device.sessions), QueuedTurnViewModel(repository))
        compose.runOnIdle {
            shown = phone
            phone.conversation.openSession(sessionId)
        }
    }
}
