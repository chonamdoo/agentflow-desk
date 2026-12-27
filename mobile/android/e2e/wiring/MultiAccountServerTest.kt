package com.agentflow.mobile.e2e

import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.AccountFailoverRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import dagger.Lazy
import java.io.File
import java.time.Instant
import java.time.temporal.ChronoUnit
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class MultiAccountServerTest : WiringServerCase() {
    private val raw = OkHttpClient()

    private inner class Phone(val token: String, scope: MobileScope) {
        val host = HostProfile(
            id = "live-multi-account-${scope.wire}",
            displayName = "Live Desk",
            baseUrl = desks.first().baseUrl,
            scope = scope.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        val accounts = AccountFailoverRepositoryImpl(hosts, NetworkModule.provideApiService(retrofit))
        val workspace = WorkspaceRepository(
            profiles = hosts,
            registry = registry,
            api = NetworkModule.provideWorkspaceApi(retrofit),
            sessionExpiry = SessionExpiry(),
            notes = Lazy { error("notes unused") },
        )
    }

    @Before
    override fun startServer() {
        startDesk { mapOf("AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE" to "1") }
        File(root, "bin/claude").apply {
            writeText(
                listOf(
                    "#!/bin/sh",
                    "cfg=\"\${CLAUDE_CONFIG_DIR:-default}\"",
                    "id=\${cfg##*/}",
                    "if [ \"\$1\" = \"auth\" ] && [ \"\$2\" = \"status\" ]; then",
                    "  case \"\$cfg\" in *canary*) printf '{\"loggedIn\":false}\\n'; exit 0 ;; esac",
                    "  printf '{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"apiProvider\":\"firstParty\",\"email\":\"%s@example.com\",\"configDirectory\":\"%s\"}\\n' \"\$id\" \"\$cfg\"",
                    "  exit 0",
                    "fi",
                    "if [ \"\$1\" = \"--version\" ]; then printf '2.1.0\\n'; exit 0; fi",
                    "exit 0",
                ).joinToString("\n", postfix = "\n"),
            )
            setExecutable(true)
        }
    }

    private fun send(method: String, path: String, body: String?, token: String): Pair<Int, String> {
        val request = Request.Builder().url(desks.first().baseUrl.trimEnd('/') + path)
            .header("Authorization", "Bearer $token")
            .method(method, body?.toRequestBody("application/json".toMediaType()))
            .build()
        return raw.newCall(request).execute().use { it.code to it.body?.string().orEmpty() }
    }

    private fun errorCode(body: String): String =
        json.parseToJsonElement(body).jsonObject.getValue("error").jsonObject.text("code")

    private fun scopedToken(scope: MobileScope, projectId: String): String {
        val issued = call(
            "POST",
            "/api/network/mobile-pair",
            """{"scope":"${scope.wire}","allowLoopback":true,"projectIds":["$projectId"]}""",
        )
        return call(
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"${issued.text("code")}","deviceName":"multi-account","platform":"android","scope":"${scope.wire}","env":"${issued.text("environmentId")}"}""",
            token = null,
        ).text("sessionToken")
    }

    private fun addVerifiedAccount(id: String, label: String): JsonObject {
        File(root, "data/profiles/$id").mkdirs()
        call(
            "POST",
            "/api/provider-accounts",
            """{"id":"$id","providerKind":"claude","label":"$label","authMode":"subscription_cli","profileIsolation":"isolated_dir","profileDir":"profiles/$id"}""",
        )
        val probed = call("POST", "/api/provider-accounts/$id/probe", "{}")
        assertEquals(probed.toString(), "verified", probed.getValue("status").jsonObject.text("verificationState"))
        return probed
    }

    private fun seedWindows(accountId: String, fiveHourUsed: Double, weeklyUsed: Double) {
        val generation = sqlite("SELECT auth_generation FROM provider_accounts WHERE id = '$accountId';")
        val now = Instant.now()
        val observed = now.toString()
        val fiveHourReset = now.plus(2, ChronoUnit.HOURS).toString()
        val weeklyReset = now.plus(3, ChronoUnit.DAYS).toString()
        sqlite(
            """
            INSERT OR REPLACE INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id, observation_source)
              VALUES ('$accountId', 'claude', $generation, 'five_hour', 'ok', $fiveHourUsed, '$observed', '$fiveHourReset', '$observed', NULL, 'official_cli');
            INSERT OR REPLACE INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id, observation_source)
              VALUES ('$accountId', 'claude', $generation, 'seven_day', 'ok', $weeklyUsed, '$observed', '$weeklyReset', '$observed', NULL, 'official_cli');
            """.trimIndent(),
        )
    }

    private fun allowSwitch(allowed: Boolean) {
        call("PATCH", "/api/settings", """{"mobile":{"allowConversationAccountSwitch":$allowed}}""")
    }

    @Test
    fun twoAccountsOfOneProviderKeepSeparateLimitsAndMobileStartHonorsTheChosenAccount() {
        val workDir = File(root, "work")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"multi-account-live","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        addVerifiedAccount("acc-ma-1", "Work login")
        addVerifiedAccount("acc-ma-2", "Home login")
        seedWindows("acc-ma-1", fiveHourUsed = 20.0, weeklyUsed = 35.0)
        seedWindows("acc-ma-2", fiveHourUsed = 70.0, weeklyUsed = 90.0)

        val standard = Phone(scopedToken(MobileScope.MOBILE_STANDARD, projectId), MobileScope.MOBILE_STANDARD)
        allowSwitch(false)
        val closed = runBlocking { standard.accounts.load().getOrThrow() }
        assertFalse(closed.allowConversationAccountSwitch)
        val claudeAccounts = closed.accounts.filter { it.provider.wire == "claude" }.associateBy { it.id }
        assertEquals(setOf("acc-ma-1", "acc-ma-2"), claudeAccounts.keys)
        val first = claudeAccounts.getValue("acc-ma-1")
        val second = claudeAccounts.getValue("acc-ma-2")
        assertTrue(first.isVerified && second.isVerified)
        assertEquals(80, first.remainingPercent)
        assertEquals(30, second.remainingPercent)
        assertEquals(listOf(80, 65), first.quotaWindows.map { it.remainingPercent })
        assertEquals(listOf(30, 10), second.quotaWindows.map { it.remainingPercent })
        assertTrue(first.quotaWindows.none { it.isLimited } && second.quotaWindows.none { it.isLimited })
        val slice = AccountFailoverProjection.buildSlices(closed).single { it.provider.wire == "claude" }
        assertEquals(listOf("acc-ma-1", "acc-ma-2"), slice.allAccounts.map { it.id }.sorted())

        allowSwitch(true)
        val open = runBlocking { standard.accounts.load().getOrThrow() }
        assertTrue(open.allowConversationAccountSwitch)
        val project = RegisteredProject(projectId = projectId, name = "multi-account-live", path = workDir.absolutePath, defaultProvider = "claude")
        val started = runBlocking {
            standard.workspace.edit(
                standard.host,
                WorkspaceEdit.Start(project = project, title = "second login chat", provider = "claude", accountId = second.id),
            ).getOrThrow()
        }
        assertEquals("acc-ma-2", sqlite("SELECT account_id FROM sessions WHERE id = '$started';"))
        val detail = call("GET", "/api/sessions/$started")
        assertEquals("acc-ma-2", detail.getValue("session").jsonObject.getValue("accountId").jsonPrimitive.content)

        val switched = send("POST", "/api/sessions/$started/switch-account", """{"accountId":"acc-ma-1"}""", standard.token)
        assertEquals(switched.second, 200, switched.first)
        val switchedBody = json.parseToJsonElement(switched.second).jsonObject
        assertEquals("acc-ma-1", switchedBody.text("accountId"))
        val switchedSession = switchedBody.getValue("session").jsonObject.text("id")
        assertEquals("acc-ma-1", sqlite("SELECT account_id FROM sessions WHERE id = '$switchedSession';"))
        assertTrue(switchedSession != started)
        assertEquals("acc-ma-2", sqlite("SELECT account_id FROM sessions WHERE id = '$started';"))

        allowSwitch(false)
        val denied = send("POST", "/api/sessions/$switchedSession/switch-account", """{"accountId":"acc-ma-2"}""", standard.token)
        assertEquals(denied.second, 403, denied.first)
        assertEquals("mobile_account_switch_forbidden", errorCode(denied.second))
        assertEquals("acc-ma-1", sqlite("SELECT account_id FROM sessions WHERE id = '$switchedSession';"))

        allowSwitch(true)
        val readonlyToken = scopedToken(MobileScope.MOBILE_READONLY, projectId)
        val readonlyStart = send(
            "POST",
            "/api/sessions",
            """{"projectId":"$projectId","role":"agent","provider":"claude","title":"readonly chat","accountId":"acc-ma-2"}""",
            readonlyToken,
        )
        assertEquals(readonlyStart.second, 403, readonlyStart.first)
        val readonlySwitch = send("POST", "/api/sessions/$switchedSession/switch-account", """{"accountId":"acc-ma-2"}""", readonlyToken)
        assertEquals(readonlySwitch.second, 403, readonlySwitch.first)
        val readonlyAccountWrite = send(
            "POST",
            "/api/provider-accounts",
            """{"id":"acc-ma-3","providerKind":"claude","label":"Phone login","authMode":"subscription_cli","profileIsolation":"isolated_dir"}""",
            readonlyToken,
        )
        assertEquals(readonlyAccountWrite.second, 403, readonlyAccountWrite.first)
        val readonlyPhone = Phone(readonlyToken, MobileScope.MOBILE_READONLY)
        val readonlyEdit = runBlocking {
            readonlyPhone.workspace.edit(
                readonlyPhone.host,
                WorkspaceEdit.Start(project = project, title = "readonly chat", provider = "claude", accountId = second.id),
            )
        }
        assertTrue(readonlyEdit.isFailure)
        assertEquals("0", sqlite("SELECT COUNT(*) FROM sessions WHERE title = 'readonly chat';"))
        assertEquals("0", sqlite("SELECT COUNT(*) FROM provider_accounts WHERE id = 'acc-ma-3';"))
    }
}
