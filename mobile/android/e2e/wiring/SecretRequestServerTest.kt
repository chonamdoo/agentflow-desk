package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SecretRequestAnswer
import com.agentflow.mobile.core.model.SecretRequestLock
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.SecretRequestRepositoryImpl
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.FollowSecretRequests
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.SecretRequestViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import okhttp3.Request
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SecretRequestServerTest : WiringServerCase() {
    private val plain = "wiring-plain-value-7c1d9e"

    private fun askForASecretOnEveryTurn() {
        File(root, "ask.json").writeText(
            """{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"request_secret","arguments":{
                "label":"배포 키를 넣어 주세요","reason":"배포에 써요","url":"https://a.example/keys",
                "fields":[{"name":"key","label":"API 키","secret":true},{"name":"mail","label":"이메일","secret":false,"optional":true}]}}}""",
        )
        File(root, "bin/claude").writeText(
            listOf(
                "#!/bin/sh",
                "root=\${0%/bin/*}",
                "case \"\$*\" in *--no-session-persistence*) exit 0 ;; esac",
                "IFS= read -r first || first=",
                "for arg in \"\$@\"; do case \"\$arg\" in *afdesk-secret-request-mcp*) config=\$arg ;; esac; done",
                "url=\$(/usr/bin/sed -n 's/.*\"url\":\"\\([^\"]*\\)\".*/\\1/p' \"\$config\")",
                "auth=\$(/usr/bin/sed -n 's/.*\"Authorization\":\"\\([^\"]*\\)\".*/\\1/p' \"\$config\")",
                "/usr/bin/curl -sS -m 90 -H \"Authorization: \$auth\" -H 'Content-Type: application/json' " +
                    "-H 'Accept: application/json, text/event-stream' --data @\"\$root/ask.json\" \"\$url\" >> \"\$root/replies.log\" 2>&1",
                "echo >> \"\$root/replies.log\"",
                "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-1\"}'",
            ).joinToString("\n", postfix = "\n"),
        )
    }

    private fun secrets(host: HostProfile, token: String): SecretRequestRepositoryImpl {
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        return SecretRequestRepositoryImpl(
            InMemoryHostRepository(listOf(host), token),
            registry,
            NetworkModule.provideSecretRequestApi(NetworkModule.provideRetrofit(http, json)),
            SessionExpiry(),
            json,
        )
    }

    private fun Result<*>.refusal(): Pair<Int?, String> =
        (exceptionOrNull() as ParityFailureException).let { it.httpStatus to it.code }

    private fun stored(column: String) = sqlite("SELECT $column FROM session_secret_requests ORDER BY created_at;").lines()

    private fun shown(tag: String) = compose.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()

    @Test
    fun theOwnerSwitchTheSavedValueAndEveryEndingReachAnOpenConversation() {
        askForASecretOnEveryTurn()
        val sessionId = createSession("배포")
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val repository = secrets(phone.host, token)
        val conversation = ProjectSessionViewModel(phone.sessions, phone.realtime)
        val requests = SecretRequestViewModel(repository)
        fun ask(count: Int): String {
            call("POST", "/api/sessions/$sessionId/messages", """{"text":"배포해 줘"}""")
            await { stored("request_id").count { it.isNotBlank() } == count }
            return stored("request_id").last()
        }
        fun finished() = await { !runBlocking { phone.sessions.loadSession(sessionId).getOrThrow() }.session.isActiveTurn }

        compose.setContent {
            val state by conversation.state.collectAsState()
            val secrets by requests.state.collectAsState()
            FollowSecretRequests(phone.host, sessionId, conversation.secretRequestChanges, requests)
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
                    secretRequests = secrets,
                    secretRequestActions = requests.actions,
                )
            }
        }
        conversation.openSession(sessionId)
        await { conversation.state.value.session != null && requests.state.value.lock == SecretRequestLock.TURNED_OFF }

        val first = ask(1)
        await { shown("secret-request-lock-$first") }
        compose.onNodeWithText(SecretRequestLock.TURNED_OFF.reason).assertIsDisplayed()
        val save = SecretRequestAnswer.Save(mapOf("key" to plain))
        assertEquals(403 to "owner_required", runBlocking { repository.list(phone.host, sessionId) }.refusal())
        assertEquals(403 to "owner_required", runBlocking { repository.answer(phone.host, sessionId, first, save) }.refusal())
        assertEquals(listOf("pending"), stored("status"))

        call("PATCH", "/api/settings", """{"mobile":{"allowSecretRequests":true}}""")
        await { shown("secret-request-field-$first-key") }

        val readToken = pairedToken(MobileScope.MOBILE_READONLY)
        val staleReader = Device(readToken, MobileScope.MOBILE_STANDARD.wire).host
        assertEquals(403 to "forbidden", runBlocking { secrets(staleReader, readToken).list(staleReader, sessionId) }.refusal())
        assertEquals(
            403 to "forbidden",
            runBlocking { secrets(staleReader, readToken).answer(staleReader, sessionId, first, save) }.refusal(),
        )
        assertEquals(listOf("pending"), stored("status"))

        compose.onNodeWithTag("secret-request-field-$first-key").performScrollTo().performTextInput(plain)
        compose.onNodeWithTag("secret-request-save-$first").performScrollTo().performClick()
        await { shown("secret-request-settled-$first") }
        compose.onNodeWithText("보안 저장됨 · 원문 비공개").assertIsDisplayed()
        assertEquals(listOf("saved"), stored("status"))
        finished()
        val listed = OkHttpClient().newCall(
            Request.Builder()
                .url("${phone.host.baseUrl.trimEnd('/')}/api/sessions/$sessionId/secret-requests")
                .header("Authorization", "Bearer $token")
                .build(),
        ).execute().use { response ->
            assertEquals(200, response.code)
            response.body?.string().orEmpty()
        }
        assertTrue(first in listed && "\"saved\"" in listed)
        val written = root.walkTopDown().filter { it.isFile && it.name != "af-desk-server" }.associate { it.name to it.readText(Charsets.ISO_8859_1) }
        assertTrue("saved" in written.getValue("replies.log"))
        assertEquals(emptyList<String>(), written.filterValues { plain in it }.keys.toList())
        assertFalse(plain in listed)
        compose.onAllNodesWithText(plain, substring = true).assertCountEquals(0)

        val second = ask(2)
        await { shown("secret-request-field-$second-key") }
        call("POST", "/api/sessions/$sessionId/secret-requests/$second/answer", """{"answer":{"type":"decline"}}""")
        await { shown("secret-request-settled-$second") }
        compose.onNodeWithText("거절됨").assertIsDisplayed()
        assertEquals(409 to "already_answered", runBlocking { repository.answer(phone.host, sessionId, second, save) }.refusal())
        finished()

        val third = ask(3)
        await { shown("secret-request-field-$third-key") }
        runBlocking { phone.sessions.interruptSession(sessionId).getOrThrow() }
        await { shown("secret-request-settled-$third") }
        compose.onNodeWithText("요청 종료됨").assertIsDisplayed()
        assertEquals(409 to "agent_stopped", runBlocking { repository.answer(phone.host, sessionId, third, save) }.refusal())
        assertEquals(listOf("saved", "declined", "cancelled"), stored("status"))

        conversation.closeSession(sessionId)
    }
}
