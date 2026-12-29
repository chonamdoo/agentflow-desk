package com.agentflow.mobile.e2e

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.ConnectionBrowser
import com.agentflow.mobile.ui.screens.ConnectionsCopy
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ConnectionsCapabilitiesServerTest : WiringServerCase() {
    private fun workspaceFor(device: Device, token: String): WorkspaceRepository {
        val registry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs)
        }
        val retrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)),
            json,
        )
        return WorkspaceRepository(
            InMemoryHostRepository(listOf(device.host), token),
            registry,
            NetworkModule.provideWorkspaceApi(retrofit),
            SessionExpiry(),
            { error("unused") },
        )
    }

    @Test
    fun connectionsCapabilitiesLoadsFromRealServerForScopedTokensAndRendersReadOnlyTabs() {
        for (scope in listOf(MobileScope.MOBILE_STANDARD, MobileScope.MOBILE_READONLY)) {
            val token = pairedToken(scope)
            val phone = Device(token, scope.wire)
            val repo = workspaceFor(phone, token)

            val caps = runBlocking { repo.connectionsCapabilities(phone.host).getOrThrow() }
            assertEquals(12, caps.channels.size)

            val gmail = requireNotNull(caps.channelForKind(ExternalConnectorKind.GMAIL))
            assertTrue(gmail.canReceive)
            assertTrue(gmail.canDraft)
            assertTrue(gmail.canSendAfterApproval)

            val imap = requireNotNull(caps.channelForKind(ExternalConnectorKind.IMAP_SMTP))
            assertTrue(imap.canReceive)
            assertFalse(imap.canSendAfterApproval)
            assertFalse(imap.supportsSmtp)
            assertTrue(imap.readOnlyMode)

            val threads = requireNotNull(caps.channelForKind(ExternalConnectorKind.THREADS))
            assertTrue(threads.canReceive)
            assertFalse(threads.canDraft)
            assertTrue(threads.canSendAfterApproval)

            val telegram = requireNotNull(caps.channelForKind(ExternalConnectorKind.TELEGRAM))
            assertFalse(telegram.canDraft)
            assertTrue(telegram.supportsAutoIngest)

            val slack = requireNotNull(caps.channelForKind(ExternalConnectorKind.SLACK))
            assertTrue(slack.canDraft)

            val x = requireNotNull(caps.channelForKind(ExternalConnectorKind.X))
            assertFalse(x.canReceive)
            assertFalse(x.canDraft)
            assertTrue(x.canSendAfterApproval)

            val linkedin = requireNotNull(caps.channelForKind(ExternalConnectorKind.LINKEDIN))
            assertFalse(linkedin.canReceive)
            assertFalse(linkedin.canDraft)
            assertTrue(linkedin.canSendAfterApproval)

            assertTrue(caps.mcp.desktopOnlyInstall)
            assertEquals(listOf("all_allowed_bots", "selected_bots_only"), caps.mcp.scopeModes)

            assertFalse(caps.externalBots.pairingSupported)
            assertTrue(caps.externalBots.optInDefaultOff)
            assertEquals(
                listOf("read_only", "no_tools", "no_host_access"),
                caps.externalBots.fixedSecurityLocks,
            )
            assertEquals(listOf("muse_ai", "pickle"), caps.externalBots.catalog.map { it.id })
        }

        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val readonlyPhone = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
        val workspace = WorkspaceViewModel(
            workspaceFor(readonlyPhone, readonlyToken),
            DevicePrefs(RuntimeEnvironment.getApplication()),
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = readonlyPhone.host,
                        workspace = workspace,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }
        }
        await {
            compose.onAllNodesWithTag("connections-tab-external-bots")
                .fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("connections-tab-external-bots").performClick()
        await {
            compose.onAllNodesWithText("호스트 접근 차단", substring = true, useUnmergedTree = true)
                .fetchSemanticsNodes().isNotEmpty()
        }

        compose.onNodeWithTag("connections-external-bot-empty", useUnmergedTree = true)
            .assert(hasAnyDescendant(hasText(ConnectionsCopy.EXTERNAL_BOT_EMPTY_TITLE)))
            .assert(hasAnyDescendant(hasText(ConnectionsCopy.EXTERNAL_BOT_EMPTY_BODY)))
        compose.onAllNodesWithText("연결된 외부 봇이 없어요").fetchSemanticsNodes().let {
            assertTrue(it.isEmpty())
        }
        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("connections-external-bot-catalog-muse_ai"))
        compose.onNodeWithTag("connections-external-bot-catalog-muse_ai", useUnmergedTree = true)
            .assert(hasAnyDescendant(hasText("Muse AI")))
        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("connections-external-bot-catalog-pickle"))
        compose.onNodeWithTag("connections-external-bot-catalog-pickle", useUnmergedTree = true)
            .assert(hasAnyDescendant(hasText("Pickle")))
        compose.onAllNodesWithText("쿨다운", substring = true).fetchSemanticsNodes().let {
            assertTrue(it.isEmpty())
        }
        compose.onAllNodesWithText("바인딩", substring = true).fetchSemanticsNodes().let {
            assertTrue(it.isEmpty())
        }
        compose.onAllNodesWithText("executed=false", substring = true).fetchSemanticsNodes().let {
            assertTrue(it.isEmpty())
        }
    }
}
