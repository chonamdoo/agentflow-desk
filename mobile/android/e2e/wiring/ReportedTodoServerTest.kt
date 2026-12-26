package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.data.repository.SessionWorkItemsRepositoryImpl
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ReportedTodoServerTest : WiringServerCase() {
    private fun todoWrite(callId: String, vararg todos: Pair<String, String>): List<String> {
        val entries = todos.joinToString(",") { (text, status) -> """{"content":"$text","status":"$status"}""" }
        return listOf(
            "printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"$callId\",\"name\":\"TodoWrite\",\"input\":{\"todos\":[$entries]}}]}}'",
            "printf '%s\\n' '{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"$callId\",\"is_error\":false,\"content\":\"ok\"}]}}'",
        )
    }

    private fun gate(name: String) = "while [ ! -f \"\$root/$name\" ]; do sleep 0.05; done"

    private fun installTodoProvider() {
        File(root, "bin/claude").writeText(
            (
                listOf(
                    "#!/bin/sh",
                    "root=\${0%/bin/*}",
                    "IFS= read -r first || first=",
                    "case \"\$* \$first\" in *--no-session-persistence*) exit 0 ;; esac",
                ) +
                    todoWrite("tu-1", "조사하기" to "completed", "고치기" to "in_progress", "확인하기" to "pending") +
                    gate("second.gate") +
                    todoWrite("tu-2", "조사하기" to "completed", "고치기" to "completed", "확인하기" to "in_progress") +
                    gate("finish.gate") +
                    "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"done\",\"session_id\":\"cl-todo\"}'"
                ).joinToString("\n", postfix = "\n"),
        )
    }

    private inner class Phone {
        private val token = pairedToken(MobileScope.MOBILE_STANDARD)
        private val baseUrl = desks.first().baseUrl
        private val host = HostProfile(
            id = "live-2640",
            displayName = "Live Desk",
            baseUrl = baseUrl,
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val expiry = SessionExpiry()
        private val registry = ActiveHostRegistry().apply { update(baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        private val retrofit = NetworkModule.provideRetrofit(http, json)

        fun viewModel() = ProjectSessionViewModel(
            repository = ProjectSessionRepositoryImpl(hosts, NetworkModule.provideApiService(retrofit)),
            realtimeRepository = DeskRealtimeRepositoryImpl(hosts, DeskRealtimeClient(http), registry, expiry),
            workItemsRepository = SessionWorkItemsRepositoryImpl(hosts, NetworkModule.provideSessionWorkItemsApi(retrofit)),
            hostRepository = hosts,
            sessionExpiry = expiry,
            activePollIntervalMs = 600_000L,
            idlePollIntervalMs = 600_000L,
        )
    }

    @Test
    fun aRealTodoListShowsUpdatesStaysAfterReopeningAndOpensTheSessionsWorkItems() {
        installTodoProvider()
        val sessionId = createSession("할 일")
        val phone = Phone()
        var vm by mutableStateOf(phone.viewModel())
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    workItemsActions = vm.workItemsActions,
                )
            }
        }
        compose.runOnIdle { vm.openSession(sessionId) }
        await { vm.state.value.session != null }

        call("POST", "/api/sessions/$sessionId/messages", """{"text":"시작해 줘"}""")
        await { vm.state.value.reportedTodo?.completedCount == 1 }
        compose.onNodeWithText("할 일 1/3").performScrollTo().assertIsDisplayed()
        val itemId = vm.state.value.reportedTodo!!.itemId

        File(root, "second.gate").writeText("go")
        await { vm.state.value.reportedTodo?.completedCount == 2 }
        assertEquals(itemId, vm.state.value.reportedTodo!!.itemId)
        compose.onNodeWithText("할 일 2/3").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("reported_todo_row_2").assertTextContains("진행 중")

        File(root, "finish.gate").writeText("go")
        await { sqlite("SELECT status FROM turns WHERE session_id='$sessionId';") == "completed" }
        sqlite("UPDATE items SET data = json_set(data, '$.todos[2].status', 'waiting_on_review') WHERE session_id='$sessionId' AND kind='todo_list';")

        compose.runOnIdle {
            vm.closeSession(sessionId)
            vm = phone.viewModel().apply { openSession(sessionId) }
        }
        await { vm.state.value.reportedTodo?.todos?.lastOrNull()?.status == ReportedTodoStatus.UNKNOWN }
        compose.onNodeWithText("할 일 2/3").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("reported_todo_row_2").assertTextContains("미확인")

        compose.onNodeWithTag("reported_todo_open_list").performScrollTo().performClick()
        compose.onNodeWithTag("session_todo_add_btn").performScrollTo().performClick()
        compose.onNodeWithTag("session_todo_title_input").performScrollTo().performTextReplacement("휴대폰에서 더한 일")
        compose.onNodeWithTag("session_todo_save_btn").performScrollTo().performClick()
        await { vm.state.value.workItems.items.any { it.title == "휴대폰에서 더한 일" } }
        val id = vm.state.value.workItems.items.single { it.title == "휴대폰에서 더한 일" }.id
        await { compose.onAllNodesWithTag("session_todo_row_$id").fetchSemanticsNodes().size == 1 }
        compose.onNodeWithTag("session_todo_row_$id").performScrollTo().assertIsDisplayed()
        assertEquals("1", sqlite("SELECT COUNT(*) FROM session_work_items WHERE session_id='$sessionId';"))
    }

    @Test
    fun savingFromTodoSheetKeepsTheChecklistDraftIntact() {
        installTodoProvider()
        val sessionId = createSession("할 일 초안")
        val phone = Phone()
        val vm = phone.viewModel()
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    workItemsActions = vm.workItemsActions,
                )
            }
        }
        compose.runOnIdle { vm.openSession(sessionId) }
        await { vm.state.value.session != null }
        call("POST", "/api/sessions/$sessionId/messages", """{"text":"시작해 줘"}""")
        await { vm.state.value.reportedTodo?.completedCount == 1 }
        File(root, "second.gate").writeText("go")
        File(root, "finish.gate").writeText("go")
        await { sqlite("SELECT status FROM turns WHERE session_id='$sessionId';") == "completed" }

        compose.onNodeWithTag("work_items_open_add_btn").performScrollTo().performClick()
        compose.onNodeWithTag("work_items_title_input").performScrollTo().performTextReplacement("체크리스트 초안")

        compose.onNodeWithTag("reported_todo_open_list").performScrollTo().performClick()
        compose.onNodeWithTag("session_todo_add_btn").performScrollTo().performClick()
        compose.onNodeWithTag("session_todo_title_input").performScrollTo().performTextReplacement("시트에서 저장한 일")
        compose.onNodeWithTag("session_todo_save_btn").performScrollTo().performClick()
        await { vm.state.value.workItems.items.any { it.title == "시트에서 저장한 일" } }
        assertEquals("1", sqlite("SELECT COUNT(*) FROM session_work_items WHERE session_id='$sessionId';"))

        compose.onNodeWithTag("session_todo_close").performClick()
        compose.onNodeWithTag("work_items_title_input").performScrollTo().assertTextContains("체크리스트 초안")
    }
}
