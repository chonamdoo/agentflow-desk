package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.onAllNodesWithText
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.data.repository.UsageRepositoryImpl
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.File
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
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class CompletionCheckServerTest : WiringServerCase() {
    private inner class Client(token: String, scope: MobileScope) {
        val host = HostProfile(
            id = "live-completion-checks",
            displayName = "Live Desk",
            baseUrl = desks.first().baseUrl,
            scope = scope.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val registry = ActiveHostRegistry().apply {
            update(host.baseUrl, token, host.id, host.pairedAtEpochMs)
        }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        private val retrofit = NetworkModule.provideRetrofit(http, json)
        private val api = NetworkModule.provideApiService(retrofit)
        val snapshots = DeskSnapshotRepositoryImpl(hosts, api)
        val sessions = ProjectSessionRepositoryImpl(hosts, api)
        val usage = UsageRepositoryImpl(hosts, api, registry)
    }

    @Test
    fun realServerReportsCapabilityAndEnforcesOwnerOnlyConfigWhileKeepingConversationClean() {
        File(root, "bin/claude").writeText(
            listOf(
                "#!/bin/sh",
                "IFS= read -r first || first=",
                "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"끝났어요\",\"session_id\":\"cl-cc\"}'",
            ).joinToString("\n", postfix = "\n"),
        )
        val workDir = File(root, "work")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"완료검사","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","projectId":"$projectId","cwd":"${workDir.absolutePath}","title":"완료 검사 실서버 대화"}""",
        ).text("sessionId")
        val standardToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val standard = Client(standardToken, MobileScope.MOBILE_STANDARD)
        val readonly = Client(readonlyToken, MobileScope.MOBILE_READONLY)

        val snapshot = runBlocking { standard.snapshots.fetchSnapshot() }.getOrThrow()
        assertFalse(snapshot.completionChecksAvailable)

        val rawHttp = OkHttpClient()
        listOf(standardToken to 503, readonlyToken to 403).forEach { (token, expected) ->
            val request = Request.Builder()
                .url("${desks.first().baseUrl.trimEnd('/')}/api/projects/$projectId/completion-checks")
                .header("Authorization", "Bearer $token")
                .put("""{"enabled":true,"commands":["echo ok"]}""".toRequestBody("application/json".toMediaType()))
                .build()
            rawHttp.newCall(request).execute().use { response ->
                assertEquals(expected, response.code)
            }
        }

        val checkUsage = runBlocking { standard.usage.completionCheckUsage(standard.host, sessionId) }.getOrThrow()
        assertNull(checkUsage)
        val readonlyUsage = runBlocking { readonly.usage.completionCheckUsage(readonly.host, sessionId) }
        assertTrue(readonlyUsage.isSuccess)

        val vm = ProjectSessionViewModel(standard.sessions)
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
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    showsCompletionChecks = snapshot.completionChecksAvailable,
                )
            }
        }
        compose.runOnIdle { vm.openSession(sessionId) }
        await { vm.state.value.session != null }
        assertTrue(vm.state.value.completionChecks.isEmpty())
        assertTrue(compose.onAllNodesWithText("검사 실패").fetchSemanticsNodes().isEmpty())
        assertTrue(compose.onAllNodesWithText("검사 통과").fetchSemanticsNodes().isEmpty())
        compose.runOnIdle { vm.closeSession(sessionId) }
    }
}
