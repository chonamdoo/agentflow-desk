package com.agentflow.mobile.e2e

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.viewmodel.BotParityViewModel
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class BotPageRevokedServerTest : WiringServerCase() {
    @Test
    fun aPageRevokedOnTheDesktopLeavesTheOpenViewer() {
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"claude","account":"default","model":"claude-test-model"}]}}""",
        )
        call(
            "POST",
            "/api/bots",
            """{"botId":"bot-a","slug":"bot-a","displayName":"보고 봇","role":"reviewer","agentHarness":"claude","model":"claude-test-model"}""",
        )
        call(
            "POST",
            "/api/bots/bot-a/pages",
            """{"pageId":"page-2678","title":"주간 보고","sourceKind":"page_blocks_v1","blocks":[{"kind":"text","text":"비밀 본문"}]}""",
        )
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val owner = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val registry = ActiveHostRegistry().apply { update(owner.host.baseUrl, token, owner.host.id, owner.host.pairedAtEpochMs) }
        val realtime = DeskRealtimeRepositoryImpl(
            InMemoryHostRepository(listOf(owner.host), token),
            DeskRealtimeClient(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))),
            registry,
            SessionExpiry(),
        )
        val viewModel = BotParityViewModel(owner.bots, realtime)
        compose.setContent {
            val state by viewModel.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    BotParitySection(
                        state = state,
                        onRefresh = viewModel::refreshAll,
                        onOpenPage = viewModel::openPageBundle,
                        onClosePage = viewModel::closePageBundle,
                        onRevokePage = viewModel::revokePage,
                        onConfirmDashboard = {},
                        onPageExpired = viewModel::expireOpenPage,
                        onRecheckPage = viewModel::recheckOpenPage,
                        onEditMemoryDraft = {},
                        onSaveMemoryDraft = {},
                        onApproveMemory = {},
                        onForgetMemory = {},
                        onToggleChecklistItem = { _, _, _ -> },
                    )
                }
            }
        }
        compose.runOnIdle { viewModel.bind(owner.host, "bot-a") }
        await { viewModel.state.value.pages.isNotEmpty() }

        val refused = runBlocking { staleReadonly.bots.revokePage(staleReadonly.host, "bot-a", "page-2678") }
        assertTrue(refused.isFailure)

        compose.onNodeWithText("자료").performClick()
        compose.onNodeWithText("열기").performScrollTo().performClick()
        await { compose.onAllNodesWithText("비밀 본문").fetchSemanticsNodes().isNotEmpty() }

        call("POST", "/api/bots/bot-a/pages/page-2678/revoke", "{}")

        await { compose.onAllNodesWithText("비밀 본문").fetchSemanticsNodes().isEmpty() }
        await { viewModel.state.value.pages.single().isRevoked }
        compose.onNodeWithText("철회된 자료라 화면에서 지웠습니다.").assertExists()
    }
}
