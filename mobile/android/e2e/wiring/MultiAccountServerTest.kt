package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OwnerRotationEdit
import com.agentflow.mobile.core.model.ProviderFailoverSlice
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.AccountFailoverRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import dagger.Lazy
import java.io.File
import java.time.Instant
import java.time.temporal.ChronoUnit
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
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
                    "root=\${0%/bin/*}",
                    "[ -f \"\$root/turns.on\" ] || exit 0",
                    "case \"\$*\" in *--no-session-persistence*) exit 0 ;; esac",
                    "IFS= read -r first || first=",
                    "printf '%s\\n' \"\$id\" >> \"\$root/turns.log\"",
                    "if [ \"\$id\" = \"acc-ma-1\" ]; then",
                    "  while [ ! -f \"\$root/limit.gate\" ]; do sleep 0.05; done",
                    "  printf '%s\\n' '{\"type\":\"result\",\"is_error\":true,\"result\":\"You have hit your limit · resets 2099-01-01T00:00:00Z\"}'",
                    "  exit 0",
                    "fi",
                    "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"이어서 끝냈어요\",\"session_id\":\"cl-ma\"}'",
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

    private fun newProject(): String = call(
        "POST",
        "/api/projects",
        """{"name":"multi-account-live","source":{"type":"local","path":"${File(root, "work").absolutePath}"}}""",
    ).getValue("project").jsonObject.text("id")

    private fun ownerPatch(policy: String) {
        call("PATCH", "/api/settings", """{"providers":{"accountFailover":{"claude":$policy}}}""")
    }

    private fun Phone.claude(): ProviderFailoverSlice =
        AccountFailoverProjection.buildSlices(runBlocking { accounts.load().getOrThrow() }).single { it.provider.wire == "claude" }

    private fun markBillingInactive(accountId: String) {
        val probes = File(root, "data/provider-account-probes.json")
        val entries = json.parseToJsonElement(probes.readText()).jsonObject
        val entry = JsonObject(entries.getValue(accountId).jsonObject + ("failureClass" to JsonPrimitive("billing_inactive")))
        probes.writeText(JsonObject(entries + (accountId to entry)).toString())
    }

    @Test
    fun ownerRotationSettingsReachThePhoneAndThePhoneCannotChangeThem() {
        val projectId = newProject()
        addVerifiedAccount("acc-ma-1", "집 계정")
        addVerifiedAccount("acc-ma-2", "회사 계정")
        val standard = Phone(scopedToken(MobileScope.MOBILE_STANDARD, projectId), MobileScope.MOBILE_STANDARD)
        val readonly = Phone(scopedToken(MobileScope.MOBILE_READONLY, projectId), MobileScope.MOBILE_READONLY)

        val initial = standard.claude()
        assertTrue(initial.autoRotateSupported)
        assertFalse(initial.policy.ownerAutoRotate)
        assertNull(initial.policy.proactiveSwitchRemainingPct)

        ownerPatch("""{"ownerAutoRotate":true,"proactiveSwitchRemainingPct":15}""")
        listOf(standard, readonly).forEach { phone ->
            val capabilities = runBlocking { phone.accounts.load().getOrThrow() }
                .accountCapabilitiesByProvider.getValue(ProviderId("claude"))
            assertTrue(capabilities.officialLogin && capabilities.identityVerification && capabilities.isolatedMultiProfile)
            val on = phone.claude()
            assertTrue(on.rotatesAccounts)
            assertEquals(15, on.policy.proactiveSwitchRemainingPct)
            assertEquals(2, on.rotationAccountCount)
        }

        listOf(
            """{"providers":{"accountFailover":{"claude":{"ownerAutoRotate":false}}}}""",
            """{"providers":{"accountFailover":{"claude":{"proactiveSwitchRemainingPct":null}}}}""",
        ).forEach { body ->
            val refused = send("PATCH", "/api/settings", body, standard.token)
            assertEquals(refused.second, 403, refused.first)
            assertEquals("owner_required", errorCode(refused.second))
            assertEquals(403, send("PATCH", "/api/settings", body, readonly.token).first)
        }
        val edit = runBlocking { standard.accounts.patchPolicy(ProviderId("claude"), OwnerRotationEdit.AutoRotate(false)) }
        assertEquals("이 작업은 컴퓨터에서만 할 수 있습니다.", edit.exceptionOrNull()?.message)
        val unchanged = standard.claude().policy
        assertTrue(unchanged.ownerAutoRotate)
        assertEquals(15, unchanged.proactiveSwitchRemainingPct)

        ownerPatch("""{"proactiveSwitchRemainingPct":null}""")
        val cleared = standard.claude().policy
        assertTrue(cleared.ownerAutoRotate)
        assertNull(cleared.proactiveSwitchRemainingPct)
        ownerPatch("""{"ownerAutoRotate":false}""")
        assertFalse(standard.claude().policy.ownerAutoRotate)

        markBillingInactive("acc-ma-1")
        val oneLeft = standard.claude()
        assertEquals(listOf("acc-ma-1"), oneLeft.allAccounts.filter { it.isBillingInactive }.map { it.id })
        assertEquals(1, oneLeft.usableAccountCount)
        assertFalse(oneLeft.showsNoUsableAccounts)
        markBillingInactive("acc-ma-2")
        assertTrue(standard.claude().showsNoUsableAccounts)
    }

    @Test
    fun aRealOwnerRotationShowsOneLineInTheOpenConversation() {
        val projectId = newProject()
        addVerifiedAccount("acc-ma-1", "집 계정")
        addVerifiedAccount("acc-ma-2", "회사 계정")
        ownerPatch("""{"ownerAutoRotate":true}""")
        File(root, "turns.on").writeText("on")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"projectId":"$projectId","role":"agent","provider":"claude","accountId":"acc-ma-1","title":"이어 하기"}""",
        ).text("sessionId")

        val phone = Device(scopedToken(MobileScope.MOBILE_STANDARD, projectId), MobileScope.MOBILE_STANDARD.wire)
        val vm = ProjectSessionViewModel(
            repository = phone.sessions,
            realtimeRepository = phone.realtime,
            activePollIntervalMs = 600_000L,
            idlePollIntervalMs = 600_000L,
        )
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
        call("POST", "/api/sessions/$sessionId/messages", """{"text":"저장을 확인해 줘"}""")
        await { vm.state.value.session?.status == "running" }
        assertNull(vm.state.value.failoverNotice)

        File(root, "limit.gate").writeText("go")
        await { vm.state.value.failoverNotice != null }
        val event = vm.state.value.failoverNotice!!.event
        assertEquals("session", event.scope)
        assertEquals(sessionId, event.targetId)
        assertEquals("usage_limit_reached", event.reason)
        await { sqlite("SELECT account_id FROM sessions WHERE id = '$sessionId';") == "acc-ma-2" }
        assertEquals(listOf("acc-ma-1", "acc-ma-2"), File(root, "turns.log").readLines())
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("session-failover-line"))
        compose.onNodeWithText("집 계정 한도 도달 → 회사 계정으로 이어서 실행").assertIsDisplayed()
        compose.runOnIdle { vm.closeSession(sessionId) }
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
