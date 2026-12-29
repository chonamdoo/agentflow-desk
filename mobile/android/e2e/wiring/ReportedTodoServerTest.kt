package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.model.SessionWorkItemConflictException
import com.agentflow.mobile.core.model.SessionWorkItemForbiddenException
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.TransitionSessionWorkItemRequest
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
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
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

    private inner class Phone(
        token: String = pairedToken(MobileScope.MOBILE_STANDARD),
        clientScope: String = MobileScope.MOBILE_STANDARD.wire,
    ) {
        private val baseUrl = desks.first().baseUrl
        private val host = HostProfile(
            id = "live-2640",
            displayName = "Live Desk",
            baseUrl = baseUrl,
            scope = clientScope,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val expiry = SessionExpiry()
        private val registry = ActiveHostRegistry().apply { update(baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        private val retrofit = NetworkModule.provideRetrofit(http, json)

        fun workItemsRepo() = SessionWorkItemsRepositoryImpl(
            hosts,
            NetworkModule.provideSessionWorkItemsApi(retrofit),
            registry,
            expiry,
        )

        fun viewModel() = ProjectSessionViewModel(
            repository = ProjectSessionRepositoryImpl(hosts, NetworkModule.provideApiService(retrofit)),
            realtimeRepository = DeskRealtimeRepositoryImpl(hosts, DeskRealtimeClient(http), registry, expiry),
            workItemsRepository = workItemsRepo(),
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
        await { compose.onAllNodesWithTag("session_todo_title_input").fetchSemanticsNodes().isEmpty() }
        compose.onNode(hasText("할 일") and hasAnyAncestor(hasTestTag("session_todo_sheet"))).assertIsDisplayed()
        compose.onNode(hasText("0/1") and hasAnyAncestor(hasTestTag("session_todo_sheet"))).assertIsDisplayed()
        compose.onAllNodesWithText("할 일 0/1").assertCountEquals(0)
        compose.onNodeWithTag("session_todo_row_$id").performScrollTo().performClick()
        compose.onNodeWithTag("session_todo_evidence_$id").performScrollTo().performTextReplacement("검사 통과")
        compose.onNodeWithTag("session_todo_done_$id").performScrollTo().performClick()
        await { vm.state.value.workItems.items.firstOrNull { it.id == id }?.status == SessionWorkItemStatus.VERIFIED_DONE }
        await { compose.onAllNodesWithTag("session_todo_done_$id").fetchSemanticsNodes().isEmpty() }
        assertEquals(
            "verified_done:2",
            sqlite("SELECT status || ':' || revision FROM session_work_items WHERE session_id='$sessionId' AND id='$id';"),
        )
        compose.onNodeWithTag("session_todo_row_$id").performScrollTo().performClick()
        compose.onNodeWithTag("session_todo_reopen_$id").performScrollTo().performClick()
        await {
            vm.state.value.workItems.items.firstOrNull { it.id == id }
                ?.let { it.status == SessionWorkItemStatus.OPEN && it.revision == 3L } == true
        }
        assertEquals(
            "open:3:",
            sqlite("SELECT status || ':' || revision || ':' || coalesce(evidence_ref, '') FROM session_work_items WHERE session_id='$sessionId' AND id='$id';"),
        )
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

    @Test
    fun realServerFollowupsLoadAndInsertWithoutSending() {
        val workDir = File(root, "work-fu")
        workDir.mkdirs()
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"followups-live","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).get("project")!!.let { (it as kotlinx.serialization.json.JsonObject).text("id") }
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Followups live"}""",
        ).text("sessionId")
        val now = "2026-12-26T00:00:00Z"
        val followupJson = """{"id":"fu-live","kind":"followups","status":"completed","source":"utility","suggestions":[{"prompt":"다음 단계 실행","label":"다음 단계"},{"prompt":"테스트 확인"}]}""".replace("'", "''")
        sqlite(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at) VALUES ('$sessionId','t-fu','root','completed','$now','$now');" +
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('$sessionId','a-fu','root','t-fu',1,'assistant_message','completed','{\"id\":\"a-fu\",\"kind\":\"assistant_message\",\"text\":\"완료했습니다.\"}','$now','$now');" +
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('$sessionId','fu-live','root','t-fu',2,'followups','completed','$followupJson','$now','$now');",
        )
        val device = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val detail = kotlinx.coroutines.runBlocking { device.sessions.loadSession(sessionId).getOrThrow() }
        assertEquals("fu-live", detail.followups?.itemId)
        assertEquals(2, detail.followups?.suggestions?.size)

        val phone = Phone()
        val vm = phone.viewModel().apply { openSession(sessionId) }
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = state,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = vm::editInput,
                    onSendMessage = vm::sendMessage,
                    onLoadModels = vm::loadModels,
                    onSelectModel = vm::selectModel,
                    onRetry = vm::refresh,
                    onBack = {},
                    followupsEnabled = true,
                    followupsSendOnClick = false,
                    onSendFollowup = vm::sendFollowup,
                )
            }
        }
        await { vm.state.value.followups?.itemId == "fu-live" }
        compose.onNodeWithTag("composer-followup-bar").assertIsDisplayed()
        compose.onNodeWithText("다음 단계 실행").assertIsDisplayed()
        compose.onNodeWithTag("composer-followup-bar").performClick()
        assertEquals("다음 단계 실행", vm.state.value.inputText)
        assertEquals("1", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='$sessionId';"))
    }

    @Test
    fun initialUnpublishedTodoPlanAndWorkItemsKeepRunDoneSeparated() {
        val sessionId = createSession("초기 미발행")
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
        await { vm.state.value.session != null && vm.state.value.workItems.isLoadedOnce }

        assertEquals(null, vm.state.value.reportedTodo)
        assertEquals(null, vm.state.value.activeTodoPlan)
        compose.onAllNodesWithTag("reported_todo_card").assertCountEquals(0)
        compose.onAllNodesWithTag("active_todo_plan_cleared").assertCountEquals(0)

        compose.runOnIdle {
            vm.workItemsActions.onCreateItem("배포 점검", "담당자", "확인 후 종결")
        }
        await { vm.state.value.workItems.items.any { it.title == "배포 점검" } }

        val created = vm.state.value.workItems.items.single { it.title == "배포 점검" }
        assertEquals(false, vm.state.value.workItems.isRunDoneTruth)
        assertEquals(SessionWorkItemStatus.OPEN, created.status)
        assertEquals(
            "open:1",
            sqlite("SELECT status || ':' || revision FROM session_work_items WHERE session_id='$sessionId' AND id='${created.id}';"),
        )
        val ownerRepo = phone.workItemsRepo()
        val updated = runBlocking {
            ownerRepo.transitionWorkItem(
                sessionId = sessionId,
                itemId = created.id,
                request = TransitionSessionWorkItemRequest(
                    status = SessionWorkItemStatus.IN_PROGRESS,
                    expectedRevision = 1L,
                ),
            ).getOrThrow()
        }
        assertEquals(2L, updated.workItems.single { it.id == created.id }.revision)

        val staleErr = runBlocking {
            ownerRepo.transitionWorkItem(
                sessionId = sessionId,
                itemId = created.id,
                request = TransitionSessionWorkItemRequest(
                    status = SessionWorkItemStatus.BLOCKED,
                    expectedRevision = 1L,
                ),
            ).exceptionOrNull()
        }
        assertTrue(staleErr is SessionWorkItemConflictException)
        assertEquals("work_item_revision_conflict", (staleErr as SessionWorkItemConflictException).errorCode)

        val staleReadonlyRepo = Phone(
            token = pairedToken(MobileScope.MOBILE_READONLY),
            clientScope = MobileScope.MOBILE_STANDARD.wire,
        ).workItemsRepo()
        val readonlyErr = runBlocking {
            staleReadonlyRepo.transitionWorkItem(
                sessionId = sessionId,
                itemId = created.id,
                request = TransitionSessionWorkItemRequest(
                    status = SessionWorkItemStatus.BLOCKED,
                    expectedRevision = 2L,
                ),
            ).exceptionOrNull()
        }
        assertTrue(readonlyErr is SessionWorkItemForbiddenException)

        compose.onNodeWithText("완료 판정(run.done) · 보고 TODO · 봇 B2 체크리스트와 분리됨")
            .performScrollTo()
            .assertIsDisplayed()
        compose.onNodeWithTag("work_item_row_${created.id}").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithTag("reported_todo_card").assertCountEquals(0)
        compose.onAllNodesWithTag("active_todo_plan_cleared").assertCountEquals(0)
    }

    @Test
    fun aDraftSurvivesAServerOutageAndReconnect() {
        val sessionId = createSession("초안 보존")
        val vm = Phone().viewModel()
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = vm::editInput,
                    onSendMessage = vm::sendMessage,
                    onLoadModels = vm::loadModels,
                    onSelectModel = vm::selectModel,
                    onRetry = vm::refresh,
                    onBack = {},
                )
            }
        }
        compose.runOnIdle { vm.openSession(sessionId) }
        await { vm.state.value.session != null }
        compose.onNodeWithTag("composer-input").performTextInput("끊겨도 남을 글")

        desks.first().process.destroyForcibly().waitFor()
        compose.runOnIdle { vm.refresh() }
        await { vm.state.value.isConnectionLost && !vm.state.value.isReconnecting }
        compose.onNodeWithTag("conversation-disconnected-note").assertIsDisplayed()
        compose.onNodeWithTag("composer-input").assertIsDisplayed().assertTextContains("끊겨도 남을 글")

        restartDesk()
        compose.onNodeWithText("다시 연결").performClick()
        await { !vm.state.value.isConnectionLost && vm.state.value.session != null }
        compose.onNodeWithTag("conversation-disconnected-note").assertDoesNotExist()
        compose.onNodeWithTag("composer-input").assertIsDisplayed().assertTextContains("끊겨도 남을 글")
        assertEquals("0", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='$sessionId';"))
    }
}
