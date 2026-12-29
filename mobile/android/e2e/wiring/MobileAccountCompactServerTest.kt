package com.agentflow.mobile.e2e

import android.os.Looper
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.model.CompactCommand
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LoginAttemptState
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.ProviderLoginAttempt
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.AccountFailoverRepositoryImpl
import com.agentflow.mobile.data.repository.AccountManagementRepositoryImpl
import com.agentflow.mobile.data.repository.LoginCallbackRelayModule
import com.agentflow.mobile.data.repository.LoginCallbackRelayRepositoryImpl
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.viewmodel.AccountManagementViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.SessionCompactionPhase
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.net.SocketTimeoutException
import java.time.Duration
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class MobileAccountCompactServerTest : WiringServerCase() {
    private val raw = OkHttpClient()
    private val claude = ProviderId("claude")

    private inner class Phone(private val token: String, scope: MobileScope) {
        val host = HostProfile(
            id = "live-account-${scope.wire}",
            displayName = "Live Desk",
            baseUrl = desks.first().baseUrl,
            scope = scope.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val retrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)),
            json,
        )
        private val expiry = SessionExpiry()
        val accounts = AccountFailoverRepositoryImpl(hosts, NetworkModule.provideApiService(retrofit))
        val management = AccountManagementRepositoryImpl(
            hosts,
            registry,
            NetworkModule.provideAccountManagementApi(retrofit),
            expiry,
            json,
        )
        val relay = LoginCallbackRelayRepositoryImpl(
            hosts,
            registry,
            LoginCallbackRelayModule.provideLoginCallbackRelayApi(retrofit),
            expiry,
            json,
        )
        val hostRepository = hosts

        fun status(method: String, path: String, body: String?): Int {
            val request = Request.Builder().url(host.baseUrl.trimEnd('/') + path)
                .header("Authorization", "Bearer $token")
                .method(method, body?.toRequestBody("application/json".toMediaType()))
                .build()
            return raw.newCall(request).execute().use { it.code }
        }

        fun snapshot() = runBlocking { accounts.load().getOrThrow() }
    }

    @Before
    override fun startServer() {
        startDesk { root ->
            mapOf(
                "AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE" to "1",
                "PATH" to "${File(root, "bin").absolutePath}:/usr/bin:/bin",
            )
        }
        listOf("codex", "agy").forEach { writeCli(it, "exit 0") }
        writeCli(
            "claude",
            """
            root=${'$'}{0%/bin/*}
            cfg="${'$'}{CLAUDE_CONFIG_DIR:-default}"
            if [ "${'$'}1" = "--version" ]; then printf '2.1.0\n'; exit 0; fi
            if [ "${'$'}1" = "auth" ] && [ "${'$'}2" = "status" ]; then
              case "${'$'}cfg" in *canary*) printf '{"loggedIn":false}\n'; exit 0 ;; esac
              printf '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"%s@example.com","configDirectory":"%s"}\n' "${'$'}{cfg##*/}" "${'$'}cfg"
              exit 0
            fi
            if [ "${'$'}1" = "auth" ] && [ "${'$'}2" = "login" ]; then
              port=${'$'}(cat "${'$'}root/callback.port")
              : > "${'$'}root/login.started"
              echo "Starting local login server on http://localhost:${'$'}port"
              echo "https://claude.ai/oauth/authorize?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A${'$'}port%2Fcallback"
              i=0
              while [ ! -f "${'$'}root/callback.received" ] && [ "${'$'}i" -lt 600 ]; do sleep 0.05; i=${'$'}((i+1)); done
              test -f "${'$'}root/callback.received"
              exit ${'$'}?
            fi
            printf '%s\n' "${'$'}*" >> "${'$'}root/prompts.log"
            case " ${'$'}* " in
              *--input-format*) IFS= read -r first; printf '%s\n' "${'$'}first" >> "${'$'}root/prompts.log" ;;
              *) cat >> "${'$'}root/prompts.log" ;;
            esac
            printf '%s\n' '{"type":"result","subtype":"success","result":"done","session_id":"cl-acc"}'
            """.trimIndent(),
        )
    }

    private fun writeCli(name: String, body: String) {
        File(root, "bin/$name").apply {
            writeText("#!/bin/sh\n$body\n")
            setExecutable(true)
        }
    }

    private fun allowManagement(allow: Boolean) {
        call("PATCH", "/api/settings", """{"mobile":{"allowAccountManagement":$allow}}""")
    }

    @Test
    fun ownerOptInGatesPhoneLoginRelayAndAccountManagement() {
        val phone = Phone(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD)
        assertFalse(phone.snapshot().allowAccountManagement)
        val refused = runBlocking { phone.management.createAccount(phone.host, claude, "폰 계정") }
        assertEquals(403, (refused.exceptionOrNull() as ParityFailureException).httpStatus)

        allowManagement(true)
        assertTrue(phone.snapshot().allowAccountManagement)
        runBlocking {
            phone.management.createAccount(phone.host, claude, "첫 계정").getOrThrow()
            phone.management.createAccount(phone.host, claude, "둘째 계정").getOrThrow()
        }
        val created = phone.snapshot().accounts.filter { it.provider == claude && it.displayAlias != null }
        val first = created.single { it.displayAlias == "첫 계정" }
        val second = created.single { it.displayAlias == "둘째 계정" }

        val callback = CallbackListener()
        val started = runBlocking { phone.management.startLogin(phone.host, first.id, "phone-req-1").getOrThrow() }
        var attempt = started
        await {
            attempt = runBlocking { phone.management.loginStatus(phone.host, first.id, started.attemptId).getOrThrow() }
            attempt.authorizationUrl != null
        }
        assertTrue(attempt.authorizationUrl!!.startsWith("https://claude.ai/oauth/authorize"))
        runBlocking {
            phone.relay.relay(
                phone.host,
                started.attemptId,
                "http://localhost:${callback.port}/callback?code=fake-code&state=fake-state",
            ).getOrThrow()
        }
        val requestLine = callback.requestLine()
        assertTrue(requestLine, requestLine.startsWith("GET /callback?code=fake-code"))
        await {
            attempt = runBlocking { phone.management.loginStatus(phone.host, first.id, started.attemptId).getOrThrow() }
            attempt.state.isTerminal
        }
        assertEquals(LoginAttemptState.SUCCEEDED, attempt.state)
        assertTrue(attempt.verified)

        runBlocking {
            phone.management.renameAccount(phone.host, second.id, "바꾼 이름").getOrThrow()
            phone.management.setAccountEnabled(phone.host, second.id, false).getOrThrow()
        }
        phone.snapshot().accounts.single { it.id == second.id }.let {
            assertEquals("바꾼 이름", it.displayAlias)
            assertFalse(it.enabled)
        }
        val order = phone.snapshot().accounts
            .filter { it.provider == claude }
            .sortedWith(compareBy({ it.priority }, { it.defaultDisplayNumber ?: 0 }, { it.id }))
            .map { it.id }
        val reversed = order.reversed()
        runBlocking { phone.management.reorderAccounts(phone.host, reversed).getOrThrow() }
        assertEquals(
            reversed,
            phone.snapshot().accounts
                .filter { it.provider == claude }
                .sortedWith(compareBy({ it.priority }, { it.defaultDisplayNumber ?: 0 }, { it.id }))
                .map { it.id },
        )
        val impact = runBlocking { phone.management.accountImpact(phone.host, second.id).getOrThrow() }
        assertFalse(impact.isBlocked)
        assertTrue(impact.disconnectSupported)
        runBlocking { phone.management.deleteAccount(phone.host, second.id).getOrThrow() }
        assertTrue(phone.snapshot().accounts.none { it.id == second.id })

        val readonly = Phone(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_READONLY)
        val paths = listOf(
            Triple("POST", "/api/provider-accounts", """{"providerKind":"claude","authMode":"subscription_cli","profileIsolation":"isolated_dir"}"""),
            Triple("PATCH", "/api/provider-accounts/${first.id}", """{"displayAlias":"x"}"""),
            Triple("DELETE", "/api/provider-accounts/${first.id}", null),
            Triple("POST", "/api/provider-accounts/reorder", """{"orderedIds":["${first.id}"]}"""),
            Triple("POST", "/api/provider-accounts/${first.id}/login-command", """{"action":"start","requestId":"ro-1"}"""),
            Triple("POST", "/api/provider-accounts/login-sessions/${started.attemptId}/callback", """{"code":"ro-code"}"""),
        )
        paths.forEach { (method, path, body) -> assertEquals("$method $path", 403, readonly.status(method, path, body)) }
        assertTrue(runBlocking { readonly.management.deleteAccount(readonly.host, first.id) }.isFailure)

        allowManagement(false)
        assertEquals(403, phone.status("DELETE", "/api/provider-accounts/${first.id}", null))
        assertTrue(phone.snapshot().accounts.any { it.id == first.id })
    }

    private inner class CallbackListener {
        private val socket = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).apply { soTimeout = 30_000 }
        val port = socket.localPort
        private var received = ""
        private val accept: Thread

        init {
            File(root, "callback.port").writeText("$port\n")
            accept = thread {
                try {
                    socket.accept().use { client ->
                        received = client.getInputStream().bufferedReader().readLine().orEmpty()
                        client.getOutputStream()
                            .write("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".toByteArray())
                        File(root, "callback.received").writeText("ok")
                    }
                } catch (_: SocketTimeoutException) {
                    received = ""
                }
            }
        }

        fun requestLine(): String {
            accept.join(30_000)
            socket.close()
            return received
        }
    }

    private fun awaitPolled(condition: () -> Boolean) = await {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(AccountManagementViewModel.POLL_INTERVAL_MS))
        condition()
    }

    @Test
    fun accountScreenStateDrivesLoginAndDisconnectAgainstTheServer() {
        val phone = Phone(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD)
        val viewModel = AccountManagementViewModel(phone.management, phone.relay)
        viewModel.setAccess(phone.host, phone.snapshot().allowAccountManagement)
        assertFalse(viewModel.state.value.enabled)
        viewModel.createAccount(claude, "화면 계정")
        compose.waitForIdle()
        assertTrue(phone.snapshot().accounts.none { it.displayAlias == "화면 계정" })

        allowManagement(true)
        viewModel.setAccess(phone.host, phone.snapshot().allowAccountManagement)
        assertTrue(viewModel.state.value.enabled)
        viewModel.createAccount(claude, "화면 계정")
        awaitPolled { viewModel.state.value.completed == 1L }
        val account = phone.snapshot().accounts.single { it.displayAlias == "화면 계정" }

        val callback = CallbackListener()
        viewModel.startLogin(account.id)
        awaitPolled { viewModel.state.value.login?.authorizationUrl != null }
        awaitPolled { viewModel.state.value.login?.state == LoginAttemptState.AWAITING_USER }
        viewModel.relayCallback("http://localhost:${callback.port}/callback?code=screen-code&state=screen-state")
        val requestLine = callback.requestLine()
        assertTrue(requestLine, requestLine.startsWith("GET /callback?code=screen-code"))
        awaitPolled { viewModel.state.value.notice == "로그인을 확인했어요." }

        viewModel.loadImpact(account.id)
        awaitPolled { viewModel.state.value.impact != null }
        viewModel.deleteAccount(account.id)
        awaitPolled { viewModel.state.value.completed == 2L }
        assertTrue(phone.snapshot().accounts.none { it.id == account.id })

        viewModel.createAccount(claude, "닫기 계정")
        awaitPolled { viewModel.state.value.completed == 3L }
        val closing = phone.snapshot().accounts.single { it.displayAlias == "닫기 계정" }
        File(root, "callback.received").delete()
        File(root, "login.started").delete()
        viewModel.startLogin(closing.id)
        viewModel.cancelLogin()
        waitForFile("login.started")
        val other = Phone(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD)
        var tries = 0
        var freed: ProviderLoginAttempt? = null
        compose.waitUntil(10_000) {
            shadowOf(Looper.getMainLooper()).idle()
            tries += 1
            freed = runBlocking { other.management.startLogin(other.host, closing.id, "other-$tries").getOrNull() }
            freed != null
        }
        runBlocking { other.management.cancelLogin(other.host, closing.id, requireNotNull(freed).attemptId).getOrThrow() }

        allowManagement(false)
        viewModel.createAccount(claude, "거절 계정")
        awaitPolled { !viewModel.state.value.enabled }
        assertEquals(1L, viewModel.state.value.denials)
        assertTrue(phone.snapshot().accounts.none { it.displayAlias == "거절 계정" })
    }

    @Test
    fun compactFocusReachesTheNextTurnAndRefusalsStayOnThePhone() {
        val sessionId = createSession("compact-phone")
        val phone = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val providers = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }.providers
        assertEquals(true, providers.entry("claude")?.supportsCompact)
        val viewModel = ProjectSessionViewModel(
            repository = phone.sessions,
            hostRepository = InMemoryHostRepository(listOf(phone.host)),
            compactRepository = phone.parity,
        )
        viewModel.openSession(sessionId)
        await { viewModel.state.value.session != null }

        val tooLong = "/compact ${"가".repeat(171)}"
        viewModel.editInput(tooLong)
        viewModel.sendMessage(providers)
        compose.waitForIdle()
        await { viewModel.state.value.composerNotice == CompactCommand.FOCUS_TOO_LONG_REFUSAL }
        assertEquals(tooLong, viewModel.state.value.inputText)

        viewModel.editInput("/compact 결정사항초점만")
        viewModel.sendMessage(providers)
        await { viewModel.state.value.compaction.phase == SessionCompactionPhase.DONE }
        assertEquals("결정사항초점만", viewModel.state.value.compaction.focus)
        assertNull(viewModel.state.value.composerNotice)
        assertEquals("", viewModel.state.value.inputText)
        runBlocking { phone.sessions.sendMessage(sessionId, "이어서 해 주세요").getOrThrow() }
        val prompts = File(root, "prompts.log")
        await { prompts.exists() && prompts.readText().contains("결정사항초점만") }
        assertFalse(prompts.readText().contains("/compact 결정사항초점만"))
        viewModel.closeSession()

        val readonly = Phone(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_READONLY)
        assertEquals(403, readonly.status("POST", "/api/sessions/$sessionId/compact", """{"focus":"x"}"""))
        val standard = Phone(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD)
        assertEquals(400, standard.status("POST", "/api/sessions/$sessionId/compact", """{"focus":"${"가".repeat(171)}"}"""))
    }
}
