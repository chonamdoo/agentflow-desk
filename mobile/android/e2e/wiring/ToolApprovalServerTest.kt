package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.FollowSessionToolApprovals
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionToolApprovalsSection
import com.agentflow.mobile.ui.screens.lastQuestionId
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.SessionParityViewModel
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
class ToolApprovalServerTest : WiringServerCase() {
    private fun askToEditOnEveryTurn() = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "root=\${0%/bin/*}",
            "case \"\$*\" in *--no-session-persistence*) exit 0 ;; esac",
            "IFS= read -r first || first=",
            "printf '%s\\n' \"{\\\"type\\\":\\\"control_request\\\",\\\"request_id\\\":\\\"req-\$\$\\\",\\\"request\\\":{\\\"subtype\\\":\\\"can_use_tool\\\",\\\"tool_name\\\":\\\"Edit\\\",\\\"input\\\":{\\\"file_path\\\":\\\"notes.md\\\",\\\"old_string\\\":\\\"a\\\",\\\"new_string\\\":\\\"b\\\"}}}\"",
            "IFS= read -r reply",
            "printf '%s\\n' \"\$reply\" >> \"\$root/replies.log\"",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    @Test
    fun requestsThatArriveInAnOpenConversationAreShownDecidedAndExplained() {
        askToEditOnEveryTurn()
        val sessionId = createSession("고치기")
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val registry = ActiveHostRegistry().apply { update(phone.host.baseUrl, token, phone.host.id, phone.host.pairedAtEpochMs) }
        val realtime = DeskRealtimeRepositoryImpl(
            InMemoryHostRepository(listOf(phone.host), token),
            DeskRealtimeClient(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))),
            registry,
            SessionExpiry(),
        )
        val conversation = ProjectSessionViewModel(phone.sessions, realtime)
        val approvals = SessionParityViewModel(phone.parity)
        fun stored(status: String?): List<SessionToolApproval> =
            runBlocking { phone.parity.listToolApprovals(phone.host, sessionId, status).getOrThrow() }
        fun ask(text: String): SessionToolApproval {
            call("POST", "/api/sessions/$sessionId/messages", """{"text":"$text"}""")
            await { approvals.state.value.toolApprovals.isNotEmpty() }
            val waiting = approvals.state.value.toolApprovals.single()
            compose.onNodeWithTag("tool-approval-${waiting.approvalId}").assertIsDisplayed()
            return waiting
        }
        fun finished(count: Int) = await {
            File(root, "replies.log").let { it.exists() && it.readLines().size == count } &&
                runBlocking { phone.sessions.loadSession(sessionId).getOrThrow() }.session.isActiveTurn.not()
        }

        compose.setContent {
            val state by conversation.state.collectAsState()
            FollowSessionToolApprovals(phone.host, sessionId, state.lastQuestionId, conversation.toolApprovalChanges, approvals)
            val parity by approvals.state.collectAsState()
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
                    scope = phone.host.scope,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    parityState = parity,
                    toolApprovalsSlot = {
                        SessionToolApprovalsSection(
                            state = parity,
                            scope = phone.host.scope,
                            nowMs = System.currentTimeMillis(),
                            onRefresh = { error("The list must refresh by itself") },
                            onDecide = approvals::decideToolApproval,
                        )
                    },
                )
            }
        }
        conversation.openSession(sessionId)
        await { !approvals.state.value.loadingApprovals && conversation.state.value.session != null }
        assertTrue(approvals.state.value.toolApprovals.isEmpty())

        val first = ask("고쳐 줘")
        val globalPending = runBlocking { phone.parity.listAllToolApprovals(phone.host, "pending").getOrThrow() }
        assertTrue(globalPending.any { it.approvalId == first.approvalId && it.sessionId == sessionId })
        val refused = runBlocking {
            staleReadonly.parity.decideToolApproval(
                staleReadonly.host,
                sessionId,
                first.approvalId,
                "approve",
                first.actionHash,
                null,
                System.currentTimeMillis(),
            )
        }
        assertTrue(refused.isFailure)
        assertEquals(listOf(first.approvalId), stored("pending").map { it.approvalId })
        assertTrue(!File(root, "replies.log").exists())

        compose.onNodeWithText("승인").performClick()
        compose.onNodeWithText("승인 실행").performClick()
        finished(1)
        assertTrue("allow" in File(root, "replies.log").readLines().last())
        assertEquals("approve", stored(null).single { it.approvalId == first.approvalId }.decision)
        compose.onNodeWithText("도구 실행을 승인했습니다.").assertIsDisplayed()

        val second = ask("한 번 더 고쳐 줘")
        call(
            "POST",
            "/api/sessions/$sessionId/tool-approvals/${second.approvalId}/decision",
            """{"decision":"deny","actionHash":"${second.actionHash}"}""",
        )
        await { approvals.state.value.toolApprovals.isEmpty() }
        compose.onNodeWithText("다른 기기에서 Edit 실행을 거절했어요.").assertIsDisplayed()
        finished(2)
        assertTrue("deny" in File(root, "replies.log").readLines().last())

        val third = ask("또 고쳐 줘")
        runBlocking { phone.sessions.interruptSession(sessionId).getOrThrow() }
        await { approvals.state.value.toolApprovals.isEmpty() }
        assertEquals("expired", stored(null).single { it.approvalId == third.approvalId }.status)
        compose.onNodeWithText("작업이 멈춰 Edit 요청이 취소됐어요.").assertIsDisplayed()

        conversation.closeSession(sessionId)
    }
}
