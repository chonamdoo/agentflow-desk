package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.sendsNothing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.CancelStoppedRunRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.ApprovalRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import com.agentflow.mobile.ui.screens.ApprovalPanel
import com.agentflow.mobile.viewmodel.InboxViewModel
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class StoppedRunServerTest : WiringServerCase() {
    private inner class Phone(scope: MobileScope) {
        private val token = pairedToken(scope)
        private val profile = HostProfile(
            id = "stopped-${scope.wire}",
            displayName = "Live Desk",
            baseUrl = desks.first().baseUrl,
            scope = scope.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(profile), token)
        private val registry = ActiveHostRegistry().apply {
            update(profile.baseUrl, token, profile.id, profile.pairedAtEpochMs)
        }
        val api = NetworkModule.provideApiService(
            NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json),
        )
        private val feed = ApprovalFeedStateStore()
        val ledger = ApprovalDispatchLedger()
        private val snapshots = DeskSnapshotRepositoryImpl(hosts, api, feed, ledger)
        private val approvals = ApprovalRepositoryImpl(hosts, api, NoSigner, ledger)

        fun inbox() = InboxViewModel(ResolveApprovalUseCase(approvals), feed, ledger, hosts, SessionExpiry(), sendsNothing(approvals))

        fun pending(): List<BotApprovalItem> = runBlocking { snapshots.fetchSnapshot().getOrThrow().approvals }
    }

    private object NoSigner : BiometricSigner {
        override suspend fun sign(request: BiometricSignRequest): Result<String> =
            error("cancelling a stopped run must not sign: ${request.title}")
    }

    private fun seedRun(botId: String, run: String) = sqlite(
        "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, " +
            "state, token_budget, created_at, updated_at) VALUES ('$run', '$botId', 'custom', 'chain-$run', 'owner', 0, 2, 1, " +
            "'NEEDS_YOU', 1000, 1, 1);",
    )

    private fun runState(run: String) = sqlite("SELECT state FROM bot_runs WHERE run_id = '$run';")

    @Test
    fun aStoppedRunIsShownCancelledOnceAndStaysGone() {
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"moved-bot","displayName":"멈춘 봇","kind":"specialist","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
        seedRun(botId, "run-stopped")
        seedRun(botId, "run-recorded")
        sqlite(
            "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, " +
                "status, created_at, expires_at) VALUES ('ask-resume', '$botId', 'run-recorded', 'act-1', 'resume_run', " +
                "'${"a".repeat(64)}', 1, 'pending', 1, 9999999999999);",
        )
        val plain = "needs_you:run-stopped"

        val viewer = Phone(MobileScope.MOBILE_READONLY)
        val seen = viewer.pending()
        assertEquals(listOf("ask-resume", plain).sorted(), seen.map { it.approvalId }.sorted())
        assertTrue(seen.all { it.stoppedRun })
        val refused = runBlocking { viewer.api.cancelStoppedRun(CancelStoppedRunRequestDto(botId, "run-stopped")) }
        assertEquals(403, refused.code())
        assertEquals("NEEDS_YOU", runState("run-stopped"))

        val owner = Phone(MobileScope.MOBILE_STANDARD)
        val inbox = owner.inbox()
        var shown by mutableStateOf<BotApprovalItem?>(seen.single { it.approvalId == plain })
        var scope by mutableStateOf(MobileScope.MOBILE_READONLY)
        compose.setContent {
            val state by inbox.state.collectAsState()
            AgentFlowTheme {
                shown?.let {
                    ApprovalPanel(item = it, inbox = state, nowMs = 2L, dispatch = inbox::dispatch, scope = scope.wire)
                }
            }
        }
        compose.onNodeWithTag("stopped-run-cancel").assertIsNotEnabled()

        fun cancel(approvalId: String, run: String) {
            val items = owner.pending()
            inbox.setApprovals(items)
            shown = items.single { it.approvalId == approvalId }
            scope = MobileScope.MOBILE_STANDARD
            await { inbox.state.value.approvals.size == items.size }
            compose.onNodeWithTag("stopped-run-cancel").assertIsEnabled().performClick()
            await { runState(run) == "CANCELLED" && inbox.state.value.pendingApprovalIds.isEmpty() }
        }

        cancel(plain, "run-stopped")
        assertEquals(1, owner.ledger.snapshot().metrics.totalDispatchAttempts)
        assertEquals(listOf("ask-resume"), owner.pending().map { it.approvalId })

        cancel("ask-resume", "run-recorded")
        assertEquals("void", sqlite("SELECT status FROM bot_approvals WHERE approval_id = 'ask-resume';"))
        assertTrue(owner.pending().isEmpty())
        assertTrue(Phone(MobileScope.MOBILE_STANDARD).pending().isEmpty())
    }
}
