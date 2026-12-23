package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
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

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SessionWorkServerTest : WiringServerCase() {
    private fun installFileWritingProvider() {
        File(root, "bin/claude").writeText(
            listOf(
                "#!/bin/sh",
                "IFS= read -r first || first=",
                "case \"\$* \$first\" in *--no-session-persistence*) exit 0 ;; esac",
                "printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"tu-1\",\"name\":\"Write\",\"input\":{\"file_path\":\"note.txt\",\"content\":\"hi\"}}]}}'",
                "printf '%s\\n' '{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"tu-1\",\"is_error\":false,\"content\":\"ok\"}]}}'",
                "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"done\",\"session_id\":\"cl-work\"}'",
            ).joinToString("\n", postfix = "\n"),
        )
    }

    private inner class Phone {
        private val token = pairedToken(MobileScope.MOBILE_STANDARD)
        private val baseUrl = desks.first().baseUrl
        private val host = HostProfile(
            id = "live-2875",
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
            hostRepository = hosts,
            sessionExpiry = expiry,
            activePollIntervalMs = 600_000L,
            idlePollIntervalMs = 600_000L,
        )
    }

    @Test
    fun aRealFileChangeShowsInTheOpenChatAndAsOneCardAfterReopening() {
        installFileWritingProvider()
        val sessionId = createSession("작업 표시")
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
                )
            }
        }
        compose.runOnIdle { vm.openSession(sessionId) }
        await { vm.state.value.session != null }

        call("POST", "/api/sessions/$sessionId/messages", """{"text":"파일을 써 줘"}""")
        await { vm.state.value.messages.any { it.work.isNotEmpty() } }
        val live = vm.state.value.messages.single { it.work.isNotEmpty() }
        assertEquals(listOf("note.txt"), live.work.map { it.summary })
        compose.onNodeWithText("작업 1건").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("session_work_toggle").performScrollTo().performClick()
        compose.onNodeWithText("파일 수정 · 적용됨").performScrollTo().assertIsDisplayed()

        compose.runOnIdle {
            vm.closeSession(sessionId)
            vm = phone.viewModel().apply { openSession(sessionId) }
        }
        await { vm.state.value.messages.any { it.work.isNotEmpty() } }
        val reopened = vm.state.value.messages.single { it.work.isNotEmpty() }
        assertEquals(live.messageId, reopened.messageId)
        assertEquals(live.work, reopened.work)
        await { compose.onAllNodesWithTag("session_work_card").fetchSemanticsNodes().size == 1 }

        val readonly = pairedToken(MobileScope.MOBILE_READONLY)
        val watcher = Device(readonly, MobileScope.MOBILE_READONLY.wire)
        val seen = runBlocking { watcher.sessions.loadSession(sessionId) }.getOrThrow()
        assertEquals(reopened.work, seen.messages.single { it.work.isNotEmpty() }.work)
        val refused = runCatching {
            call("POST", "/api/sessions/$sessionId/messages", """{"text":"안 됨"}""", token = readonly)
        }.exceptionOrNull()
        assertTrue(refused?.message.orEmpty(), refused?.message.orEmpty().contains("(403)"))
    }
}
