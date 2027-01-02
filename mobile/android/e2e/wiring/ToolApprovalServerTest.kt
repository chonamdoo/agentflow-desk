package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.sendsNothing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PlanApprovalGuard
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.model.serverErrorReasonKo
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.data.repository.ApprovalRepositoryImpl
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import com.agentflow.mobile.ui.screens.ApprovalScreen
import com.agentflow.mobile.ui.screens.FollowSessionToolApprovals
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionToolApprovalsSection
import com.agentflow.mobile.ui.screens.lastQuestionId
import com.agentflow.mobile.viewmodel.InboxViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import java.io.ByteArrayOutputStream
import java.io.File
import java.time.Instant
import java.util.Base64
import java.util.zip.CRC32
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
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
                            onRefresh = { approvals.refreshToolApprovals() },
                            onDecide = { approval, decision ->
                                approvals.decideToolApproval(approval, decision)
                            },
                        )
                    },
                )
            }
        }
        conversation.openSession(sessionId)
        await { !approvals.state.value.loadingApprovals && conversation.state.value.session != null }
        assertTrue(approvals.state.value.toolApprovals.isEmpty())

        val first = ask("고쳐 줘")
        assertNull(first.securityWarning)
        compose.onAllNodesWithTag("tool-approval-security-warning").assertCountEquals(0)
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

        val nowIso = Instant.now().toString()
        val expIso = Instant.now().plusSeconds(3600).toString()
        val rawWarning = "<b>민감 경고</b> [링크](https://evil.example) 외부 명령 실행"
        val warnedPlanId = "ta-b6-plan-warn-1"
        val planTurnId = "turn-b6-plan-1"
        val planActionHash = "a".repeat(64)
        val escapedWarning = rawWarning.replace("'", "''")
        sqlite(
            "INSERT INTO threads (session_id, id, created_at) VALUES ('$sessionId', 'root', '$nowIso') ON CONFLICT DO NOTHING; " +
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES ('$sessionId', '$planTurnId', 'root', 'running', '$nowIso', 'user'); " +
                "INSERT INTO session_tool_approvals (approval_id, session_id, turn_id, provider, request_id, tool_name, tool_input_json, risk_level, action_hash, status, created_at, expires_at, security_warning) " +
                "VALUES ('$warnedPlanId', '$sessionId', '$planTurnId', 'claude', 'req-b6-plan-1', 'ExitPlanMode', '{}', 'medium', '$planActionHash', 'pending', '$nowIso', '$expIso', '$escapedWarning');",
        )
        val warnedSessionList = stored("pending")
        val warnedApproval = warnedSessionList.single { it.approvalId == warnedPlanId }
        assertEquals(rawWarning, warnedApproval.securityWarning)
        val warnedGlobalList = runBlocking { phone.parity.listAllToolApprovals(phone.host, "pending").getOrThrow() }
        assertEquals(rawWarning, warnedGlobalList.single { it.approvalId == warnedPlanId }.securityWarning)

        val reqEvents = DeskRealtimeEventParser.parseFrame(
            """{"type":"session.tool_approval.requested","payload":{"sessionId":"$sessionId","approvalId":"$warnedPlanId","securityWarning":"$rawWarning"}}""",
        )
        val reqEvent = reqEvents.single() as DeskRealtimeEvent.SessionToolApprovalsChanged
        assertEquals(rawWarning, reqEvent.securityWarning)
        assertEquals(warnedPlanId, reqEvent.approvalId)
        val resEvents = DeskRealtimeEventParser.parseFrame(
            """{"type":"session.tool_approval.resolved","payload":{"sessionId":"$sessionId","approvalId":"$warnedPlanId","securityWarning":"$rawWarning"}}""",
        )
        assertEquals(rawWarning, (resEvents.single() as DeskRealtimeEvent.SessionToolApprovalsChanged).securityWarning)
        val needsEvents = DeskRealtimeEventParser.parseFrame(
            """{"type":"session.needs_input","payload":{"sessionId":"$sessionId","approvalId":"$warnedPlanId","securityWarning":"$rawWarning"}}""",
        )
        assertEquals(rawWarning, (needsEvents.single() as DeskRealtimeEvent.SessionLifecycleChanged).securityWarning)

        approvals.refreshToolApprovals()
        await { approvals.state.value.toolApprovals.any { it.approvalId == warnedPlanId } }
        compose.onNodeWithTag("tool-approval-$warnedPlanId").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("tool-approval-security-warning").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText(rawWarning).performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("tool-approval-empty-plan-guard-$warnedPlanId").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("승인").assertIsNotEnabled()
        compose.onNodeWithText("거절").assertIsEnabled()

        val clientBlockedApprove = runBlocking {
            phone.parity.decideToolApproval(
                host = phone.host,
                sessionId = sessionId,
                approvalId = warnedPlanId,
                decision = "approve",
                actionHash = warnedApproval.actionHash,
                reason = null,
                nowEpochMs = System.currentTimeMillis(),
            )
        }
        assertTrue(clientBlockedApprove.isFailure)
        assertEquals(
            "empty_plan_approval",
            (clientBlockedApprove.exceptionOrNull() as? ParityFailureException)?.code,
        )
        assertEquals(
            PlanApprovalGuard.EMPTY_PLAN_BLOCKED_REASON_KO,
            clientBlockedApprove.exceptionOrNull()?.message,
        )

        val directEmptyPlanReq = Request.Builder()
            .url("${phone.host.baseUrl.trimEnd('/')}/api/sessions/$sessionId/tool-approvals/$warnedPlanId/decision")
            .header("Authorization", "Bearer $token")
            .post(
                """{"decision":"approve","actionHash":"$planActionHash"}"""
                    .toRequestBody("application/json".toMediaType()),
            )
            .build()
        OkHttpClient().newCall(directEmptyPlanReq).execute().use { response ->
            val raw = response.body?.string().orEmpty()
            assertEquals(raw, 400, response.code)
            val body = json.parseToJsonElement(raw).jsonObject
            assertEquals("empty_plan_approval", body.getValue("error").jsonObject.text("code"))
        }

        assertEquals(
            PlanApprovalGuard.EMPTY_PLAN_BLOCKED_REASON_KO,
            serverErrorReasonKo("empty_plan_approval"),
        )
        assertEquals(
            PlanApprovalGuard.EMPTY_PLAN_BLOCKED_REASON_KO,
            serverErrorMessageKo("empty_plan_approval", "Cannot approve an empty plan."),
        )

        sqlite(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) " +
                "VALUES ('$sessionId', 'plan-item-b6-1', 'root', '$planTurnId', 99, 'plan', 'completed', '{\"id\":\"plan-item-b6-1\",\"kind\":\"plan\",\"text\":\"1. 변경 파일 점검 후 반영\"}', '$nowIso', '$nowIso'); " +
                "UPDATE sessions SET updated_at = '$expIso' WHERE id = '$sessionId';",
        )
        assertTrue(PlanApprovalGuard.isEmptyPlanApprovalBlocked(warnedApproval))
        OkHttpClient().newCall(directEmptyPlanReq).execute().use { response ->
            val raw = response.body?.string().orEmpty()
            assertEquals(raw, 400, response.code)
            val body = json.parseToJsonElement(raw).jsonObject
            assertEquals("empty_plan_approval", body.getValue("error").jsonObject.text("code"))
        }

        val deniedResult = runBlocking {
            phone.parity.decideToolApproval(
                host = phone.host,
                sessionId = sessionId,
                approvalId = warnedPlanId,
                decision = "deny",
                actionHash = warnedApproval.actionHash,
                reason = "빈 계획 거절",
                nowEpochMs = System.currentTimeMillis(),
            ).getOrThrow()
        }
        assertEquals("denied", deniedResult.status)
        assertEquals(rawWarning, deniedResult.securityWarning)

        val validWarnId = "ta-b6-plan-valid-1"
        val validActionHash = "b".repeat(64)
        sqlite(
            "INSERT INTO session_tool_approvals (approval_id, session_id, turn_id, provider, request_id, tool_name, tool_input_json, risk_level, action_hash, status, created_at, expires_at, security_warning) " +
                "VALUES ('$validWarnId', '$sessionId', '$planTurnId', 'claude', 'req-b6-plan-2', 'ExitPlanMode', '{\"plan\":\"수정\"}', 'medium', '$validActionHash', 'pending', '$nowIso', '$expIso', '$escapedWarning');",
        )
        val validApproval = stored("pending").single { it.approvalId == validWarnId }
        assertFalse(PlanApprovalGuard.isEmptyPlanApprovalBlocked(validApproval))
        val approvedWithWarning = runBlocking {
            phone.parity.decideToolApproval(
                host = phone.host,
                sessionId = sessionId,
                approvalId = validWarnId,
                decision = "approve",
                actionHash = validApproval.actionHash,
                reason = null,
                nowEpochMs = System.currentTimeMillis(),
            ).getOrThrow()
        }
        assertEquals("approved", approvedWithWarning.status)
        assertEquals(rawWarning, approvedWithWarning.securityWarning)

        conversation.closeSession(sessionId)
    }

    @Test
    fun aRealSkillScriptApprovalIsShownAndApprovedFromTheConfirmScreen() {
        val botId = call(
            "POST",
            "/api/bots",
            """{"displayName":"Script bot","slug":"script-bot","role":"Runs skills"}""",
        ).getValue("bot").jsonObject.text("botId")
        val zipBytes = ByteArrayOutputStream().apply {
            ZipOutputStream(this).use { zip ->
                listOf(
                    "script-helper/SKILL.md" to "---\nname: script-helper\ndescription: Helper with script\n---\n# Script Helper\n",
                    "script-helper/scripts/run.sh" to "echo 1\n",
                ).forEach { (path, content) ->
                    val data = content.toByteArray(Charsets.UTF_8)
                    val checksum = CRC32().apply { update(data) }.value
                    zip.putNextEntry(
                        ZipEntry(path).apply {
                            method = ZipEntry.STORED
                            size = data.size.toLong()
                            compressedSize = data.size.toLong()
                            crc = checksum
                        },
                    )
                    zip.write(data)
                    zip.closeEntry()
                }
            }
        }.toByteArray()
        val zipBase64 = Base64.getEncoder().encodeToString(zipBytes)
        call(
            "POST",
            "/api/bots/$botId/skills/import",
            """{"zipBase64":"$zipBase64","fileName":"script-helper.zip"}""",
        )
        val runId = call(
            "POST",
            "/api/bots/$botId/runs",
            """{"domain":"custom"}""",
        ).text("runId")
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val activateReq = Request.Builder()
            .url("${phone.host.baseUrl.trimEnd('/')}/api/bots/$botId/skills/activate")
            .header("Authorization", "Bearer $token")
            .post(
                """{"runId":"$runId","skillId":"script-helper","skillDir":"bots/$botId/skills/script-helper"}"""
                    .toRequestBody("application/json".toMediaType()),
            )
            .build()
        val approvalId = OkHttpClient().newCall(activateReq).execute().use { response ->
            val raw = response.body?.string().orEmpty()
            assertEquals(raw, 403, response.code)
            val body = json.parseToJsonElement(raw).jsonObject
            assertEquals("script_execution_not_approved", body.getValue("error").jsonObject.text("code"))
            body.getValue("approval").jsonObject.text("approvalId")
        }
        fun approvalStatus() = sqlite("SELECT status FROM bot_approvals WHERE approval_id = '$approvalId';")
        assertEquals("pending", approvalStatus())

        val hosts = InMemoryHostRepository(listOf(phone.host), token)
        val registry = ActiveHostRegistry().apply { update(phone.host.baseUrl, token, phone.host.id, phone.host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(http, json))
        val feed = ApprovalFeedStateStore()
        val ledger = ApprovalDispatchLedger()
        val snapshots = DeskSnapshotRepositoryImpl(hosts, api, feed, ledger)
        val noBiometric = object : BiometricSigner {
            override suspend fun sign(request: BiometricSignRequest): Result<String> =
                Result.failure(IllegalStateException("skill script approval does not require biometric"))
        }
        val approvals = ApprovalRepositoryImpl(hosts, api, noBiometric, ledger)
        val inboxVm = InboxViewModel(
            ResolveApprovalUseCase(approvals),
            feed,
            ledger,
            hosts,
            SessionExpiry(),
            sendsNothing(approvals),
        )
        var currentItem by mutableStateOf<BotApprovalItem?>(null)
        compose.setContent {
            val inbox by inboxVm.state.collectAsState()
            AgentFlowTheme {
                ApprovalScreen(
                    item = currentItem,
                    inbox = inbox,
                    nowMs = System.currentTimeMillis(),
                    dispatch = inboxVm::dispatch,
                    onBack = {},
                    scope = phone.host.scope,
                )
            }
        }
        val initialSnapshot = runBlocking { snapshots.fetchSnapshot().getOrThrow() }
        compose.runOnIdle {
            inboxVm.setApprovals(initialSnapshot.approvals)
            currentItem = initialSnapshot.approvals.singleOrNull { it.approvalId == approvalId }
        }
        await {
            currentItem != null &&
                inboxVm.state.value.readState == ApprovalScreenReadState.Authoritative &&
                inboxVm.state.value.approvals.any { it.approvalId == approvalId }
        }

        compose.onAllNodesWithText("스크립트가 든 스킬을 쓸까요?").assertCountEquals(1)
        compose.onNodeWithText("script-helper").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("scripts/run.sh").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("7 B").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("내용이 바뀌면 다시 물어봐요").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("할 수 있는 일", substring = true).assertCountEquals(0)

        compose.onNodeWithText("승인하고 쓰기").performScrollTo().performClick()
        await { inboxVm.state.value.lastOutcome?.approvalId == approvalId }
        assertTrue(inboxVm.state.value.lastOutcome.toString(), inboxVm.state.value.lastOutcome?.accepted == true)
        assertEquals("approved", approvalStatus())

        val afterSnapshot = runBlocking { snapshots.fetchSnapshot().getOrThrow() }
        assertTrue(afterSnapshot.approvals.none { it.approvalId == approvalId })
        compose.runOnIdle {
            inboxVm.setApprovals(afterSnapshot.approvals)
            currentItem = afterSnapshot.approvals.singleOrNull { it.approvalId == approvalId }
        }
        await { compose.onAllNodesWithText("이 확인 요청은 더 이상 대기 중이 아닙니다").fetchSemanticsNodes().isNotEmpty() }
    }
}
