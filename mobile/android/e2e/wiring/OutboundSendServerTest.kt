package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.api.createOutboundSendApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.ApprovalRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.data.repository.OutboundSendRepositoryImpl
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.approval.ApproveOutboundSendUseCase
import com.agentflow.mobile.domain.mvi.InboxUiEffect
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import com.agentflow.mobile.ui.screens.ApprovalScreen
import com.agentflow.mobile.ui.screens.approvalCard
import com.agentflow.mobile.viewmodel.InboxViewModel
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class OutboundSendServerTest : WiringServerCase() {
    private enum class Reply(val script: String) {
        OK("""printf 'HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{"ok":true,"ts":"1.1"}\n200'"""),
        REFUSED("""printf 'HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{"ok":false,"error":"channel_not_found"}\n200'"""),
        TIMEOUT("exit 28"),
    }

    private lateinit var botId: String

    @Before
    fun startServerWithALocalMessenger() {
        val root = Files.createTempDirectory("af-2877-android-server-").toFile()
        listOf("lock", "data", "state", "home", "bin", "messenger").forEach { File(root, it).mkdirs() }
        reply(Reply.OK, root)
        val migrations = generateSequence(File(System.getProperty("user.dir") ?: ".").canonicalFile) { it.parentFile }
            .map { File(it, "server-rs/crates/af-desk-db/migrations") }
            .first { it.isDirectory }
        val process = ProcessBuilder(
            requireNotNull(System.getenv("AF_DESK_SERVER_BIN")) { "Missing required env var: AF_DESK_SERVER_BIN" },
            "--host", "127.0.0.1",
            "--port", "0",
            "--attach-port", "0",
            "--lock-home", File(root, "lock").absolutePath,
            "--data-dir", File(root, "data").absolutePath,
            "--migrations-dir", migrations.absolutePath,
        ).apply {
            redirectError(File(root, "server.stderr.log"))
            environment().keys.removeAll(setOf("AF_BIN", "AGY_HOME", "CLAUDE_CONFIG_DIR", "AFDESK_TEST_PROVIDER_BIN"))
            environment() += mapOf(
                "AFDESK_TOKEN" to "af2559_android_live_token_0123456789abcdef0123456789",
                "AFDESK_HOME" to root.absolutePath,
                "AFDESK_LOCK_HOME" to File(root, "lock").absolutePath,
                "AGENT_FLOW_STATE_ROOT" to File(root, "state").absolutePath,
                "HOME" to File(root, "home").absolutePath,
                "AFDESK_TEST" to "1",
                "AFDESK_ISOLATED_BIN_DIR" to File(root, "bin").absolutePath,
                "PATH" to File(root, "messenger").absolutePath + File.pathSeparator + System.getenv("PATH"),
            )
        }.start()
        val ready = process.inputStream.bufferedReader().readLine()
            ?: error("af-desk-server exited early: ${File(root, "server.stderr.log").readText()}")
        desks.add(0, LiveDesk(root, process, json.parseToJsonElement(ready).jsonObject.text("url")))

        call("POST", "/api/setup/complete", "{}")
        call(
            "POST",
            "/api/connectors",
            """{"id":"team-slack","kind":"slack","label":"Team Slack","accountLabel":"Team","apiBaseUrl":"https://192.88.99.1/api",""" +
                """"secrets":{"botToken":"synthetic-e2e-token"},"persistenceMode":"memory_only"}""",
        )
        botId = call(
            "POST",
            "/api/bots",
            """{"slug":"replier","displayName":"알림 봇","role":"ops","agentHarness":"acme-local"}""",
        ).getValue("bot").jsonObject.text("botId")
        call(
            "PUT",
            "/api/connectors/bots/$botId/bindings/team-slack",
            """{"mode":"send_with_approval","ownerOnlyChat":true,"allowedChannels":["C_TEAM"]}""",
        )
    }

    private fun reply(reply: Reply, folder: File = root) = File(folder, "messenger/curl").run {
        writeText("#!/bin/sh\n{ cat; echo \"== end\"; } >> '${File(folder, "messenger/sent.log").absolutePath}'\n${reply.script}\n")
        check(setExecutable(true))
    }

    private fun sent(): List<String> = File(root, "messenger/sent.log").takeIf { it.exists() }?.readText().orEmpty()
        .split("== end\n").filter { "/chat.postMessage" in it }

    private fun ask(text: String): String = call(
        "POST",
        "/api/connectors/team-slack/send-request",
        """{"botId":"$botId","runId":"run-$text","preview":{"connectorId":"team-slack","kind":"slack","accountLabel":"Team",""" +
            """"recipientsOrTarget":["C_TEAM"],"bodyPreview":"$text"}}""",
    ).text("approvalId")

    private fun stored(approvalId: String) = sqlite("SELECT status FROM bot_approvals WHERE approval_id = '$approvalId';")

    private object NoSigner : BiometricSigner {
        override suspend fun sign(request: BiometricSignRequest): Result<String> = error("Unexpected biometric request")
    }

    private inner class Phone(serverScope: MobileScope) {
        private val token = pairedToken(serverScope)
        private val host = HostProfile(
            id = "live-2877",
            displayName = "Live Desk",
            baseUrl = desks.first().baseUrl,
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        private val retrofit = NetworkModule.provideRetrofit(http, json)
        private val api = NetworkModule.provideApiService(retrofit)
        private val feed = ApprovalFeedStateStore()
        private val ledger = ApprovalDispatchLedger()
        private val snapshots = DeskSnapshotRepositoryImpl(hosts, api, feed, ledger)
        private val resolve = ResolveApprovalUseCase(ApprovalRepositoryImpl(hosts, api, NoSigner, ledger))
        private val sender = OutboundSendRepositoryImpl(hosts, registry, createOutboundSendApi(retrofit, http))
        val vm = InboxViewModel(resolve, feed, ledger, hosts, SessionExpiry(), ApproveOutboundSendUseCase(resolve, sender))
        var opened by mutableStateOf("")

        fun refresh(): List<BotApprovalItem> {
            val items = runBlocking { snapshots.fetchSnapshot().getOrThrow().approvals }
            compose.runOnIdle { vm.setApprovals(items) }
            return items
        }

        fun open(approvalId: String) {
            refresh()
            compose.runOnIdle { opened = approvalId }
            await { vm.state.value.approvals.any { it.approvalId == approvalId } && !vm.state.value.isLoading }
        }

        fun approve(approvalId: String) {
            open(approvalId)
            compose.onNodeWithText("승인").performScrollTo().performClick()
            await { approvalId !in vm.state.value.pendingApprovalIds }
        }

        fun result(approvalId: String): OutboundSendResult? = vm.state.value.outboundSends[approvalId]?.result

        fun show() = compose.setContent {
            val inbox by vm.state.collectAsState()
            AgentFlowTheme {
                ApprovalScreen(
                    item = approvalCard(inbox.approvals, inbox, opened),
                    inbox = inbox,
                    nowMs = System.currentTimeMillis(),
                    dispatch = vm::dispatch,
                    onBack = {},
                )
            }
        }
    }

    private fun shows(text: String) {
        compose.onAllNodesWithText(text, substring = true).onFirst().performScrollTo().assertIsDisplayed()
    }

    private fun hides(vararg labels: String) = labels.forEach { label ->
        assertTrue(label, compose.onAllNodesWithText(label).fetchSemanticsNodes().isEmpty())
    }

    @Test
    fun anApprovalOnTheScreenSendsOneMessageAndTheServerKeepsIt() {
        val approvalId = ask("hello-team")
        val phone = Phone(MobileScope.MOBILE_STANDARD).apply { show() }
        assertEquals("pending", stored(approvalId))
        phone.approve(approvalId)
        assertTrue("${phone.result(approvalId)}", phone.result(approvalId) is OutboundSendResult.Sent)
        assertEquals(1, sent().size)
        assertTrue(sent().single(), "hello-team" in sent().single())
        assertEquals("consumed", stored(approvalId))
        assertTrue(phone.refresh().isEmpty())
        shows("보냈어요")
        hides("승인", "보내기", "다시 보내기", "결과 확인")
    }

    @Test
    fun aRefusedMessageShowsTheReasonAndNeedsANewApproval() {
        reply(Reply.REFUSED)
        val approvalId = ask("refused-once")
        val phone = Phone(MobileScope.MOBILE_STANDARD).apply { show() }
        phone.approve(approvalId)
        val retryId = requireNotNull((phone.result(approvalId) as? OutboundSendResult.NotSent)?.retryApprovalId) {
            "${phone.result(approvalId)}"
        }
        shows("메시지를 보내지 못했어요")
        shows("channel_not_found")
        assertEquals("pending", stored(retryId))

        reply(Reply.OK)
        compose.onNodeWithText("다시 보내기").performScrollTo().performClick()
        val next = runBlocking {
            withTimeout(5_000) { phone.vm.effects.filterIsInstance<InboxUiEffect.OpenApproval>().first() }
        }
        assertEquals(retryId, next.approvalId)
        assertEquals(1, sent().size)
        phone.approve(retryId)
        assertTrue("${phone.result(retryId)}", phone.result(retryId) is OutboundSendResult.Sent)
        assertEquals(2, sent().size)
    }

    @Test
    fun aMessageThatMayHaveGoneOutIsNeverShownAsSentAndIsNotSentAgain() {
        reply(Reply.TIMEOUT)
        val approvalId = ask("lost-on-the-way")
        val phone = Phone(MobileScope.MOBILE_STANDARD).apply { show() }
        phone.approve(approvalId)
        assertTrue("${phone.result(approvalId)}", phone.result(approvalId) is OutboundSendResult.Unknown)
        shows("보냈는지 확인하지 못했어요")
        hides("다시 보내기", "보내기", "결과 확인", "승인", "보냈어요")
        assertEquals(1, sent().size)
    }

    @Test
    fun eachTestRunsOneServer() {
        assertEquals(1, desks.size)
    }

    @Test
    fun aViewOnlySessionIsRefusedByTheServerAndNothingIsSent() {
        val approvalId = ask("not-allowed")
        val phone = Phone(MobileScope.MOBILE_READONLY).apply { show() }
        phone.approve(approvalId)
        assertEquals(false, phone.vm.state.value.lastOutcome?.accepted)
        shows("읽기 전용 모바일 세션")
        assertEquals("pending", stored(approvalId))
        assertTrue(sent().isEmpty())
    }
}
