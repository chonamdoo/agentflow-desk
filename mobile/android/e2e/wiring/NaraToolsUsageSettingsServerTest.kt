package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.components.nara.NaraPhoneLock
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProviderLoginContract
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.AccountFailoverRepositoryImpl
import com.agentflow.mobile.data.repository.UsageRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.AccountFailoverSectionPanel
import com.agentflow.mobile.ui.screens.EvidenceListScreen
import com.agentflow.mobile.ui.screens.GeneralServerSettingsSection
import com.agentflow.mobile.ui.screens.UsageScreen
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import dagger.Lazy
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class NaraToolsUsageSettingsServerTest : WiringServerCase() {
    @Test
    fun realServerSnapshotSettingsUsageDriveEvidenceUsageAndSettingsPersistence() {
        val workDir = File(root, "work")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"nara-tools-live","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Nara tools live"}""",
        ).text("sessionId")

        val standardToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(standardToken, MobileScope.MOBILE_STANDARD.wire)
        val snapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }

        val standardHosts = InMemoryHostRepository(listOf(device.host), standardToken)
        val standardRegistry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, standardToken, device.host.id, device.host.pairedAtEpochMs)
        }
        val standardHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(standardRegistry))
        val standardRetrofit = NetworkModule.provideRetrofit(standardHttp, json)
        val standardApi = NetworkModule.provideApiService(standardRetrofit)
        val standardWorkspaceApi = NetworkModule.provideWorkspaceApi(standardRetrofit)
        val usageRepo = UsageRepositoryImpl(standardHosts, standardApi, standardRegistry)
        val usageSnapshot = runBlocking { usageRepo.load().getOrThrow() }

        val standardWorkspace = WorkspaceRepository(
            profiles = standardHosts,
            registry = standardRegistry,
            api = standardWorkspaceApi,
            sessionExpiry = SessionExpiry(),
            notes = Lazy { error("notes unused") },
        )
        runBlocking {
            standardWorkspace.edit(device.host, WorkspaceEdit.ResponseStyle("concise", "")).getOrThrow()
            standardWorkspace.edit(device.host, WorkspaceEdit.AutoCompact(75)).getOrThrow()
            val reloaded = standardWorkspace.generalSettings(device.host).getOrThrow()
            assertEquals("concise", reloaded.responseStylePreset)
            assertEquals(75, reloaded.autoCompactThresholdPercent)
        }

        val roToken = pairedToken(MobileScope.MOBILE_READONLY)
        val roHost = device.host.copy(id = "live-ro", scope = MobileScope.MOBILE_READONLY.wire)
        val roHosts = InMemoryHostRepository(listOf(roHost), roToken)
        val roRegistry = ActiveHostRegistry().apply {
            update(roHost.baseUrl, roToken, roHost.id, roHost.pairedAtEpochMs)
        }
        val roHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(roRegistry))
        val roRetrofit = NetworkModule.provideRetrofit(roHttp, json)
        val roWorkspace = WorkspaceRepository(
            profiles = roHosts,
            registry = roRegistry,
            api = NetworkModule.provideWorkspaceApi(roRetrofit),
            sessionExpiry = SessionExpiry(),
            notes = Lazy { error("notes unused") },
        )
        val roWrite = runBlocking { roWorkspace.edit(roHost, WorkspaceEdit.ResponseStyle("friendly", "")) }
        assertTrue(roWrite.isFailure)
        val roPatchReq = Request.Builder()
            .url(device.host.baseUrl.trimEnd('/') + "/api/settings")
            .header("Authorization", "Bearer $roToken")
            .patch("""{"responseStyle":{"preset":"friendly","customText":""}}""".toRequestBody("application/json".toMediaType()))
            .build()
        roHttp.newCall(roPatchReq).execute().use { response ->
            assertEquals(403, response.code)
        }

        var openedSession: String? = null
        var authExpired by mutableStateOf(false)
        var reconnected = false
        var screen by mutableStateOf(0)
        val workspaceVm = WorkspaceViewModel(standardWorkspace, DevicePrefs(RuntimeEnvironment.getApplication()))

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                when (screen) {
                    1 -> UsageScreen(
                        state = Loadable.Loaded(usageSnapshot),
                        nowMs = System.currentTimeMillis(),
                        onRetry = {},
                        onBack = { screen = 0 },
                    )
                    2 -> GeneralServerSettingsSection(
                        host = device.host,
                        workspace = workspaceVm,
                        writable = true,
                        reachable = true,
                    )
                    else -> EvidenceListScreen(
                        title = "프로젝트",
                        targets = snapshot.evidence,
                        connected = true,
                        authExpired = authExpired,
                        onOpenPairing = {
                            reconnected = true
                            authExpired = false
                        },
                        onOpen = {},
                        projects = snapshot.projects,
                        onOpenSession = { session, _ -> openedSession = session.sessionId },
                    )
                }
            }
        }

        compose.onNodeWithText("Nara tools live").assertIsDisplayed().performClick()
        compose.runOnIdle { assertEquals(sessionId, openedSession) }

        authExpired = true
        compose.onAllNodesWithTag("nara-reconnection-note").assertCountEquals(1)
        compose.onNodeWithText(NaraReconnectionCopy.DEFAULT_EXPIRED).assertIsDisplayed()
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        compose.runOnIdle { assertTrue(reconnected) }

        screen = 1
        compose.onNode(hasScrollAction()).performScrollToNode(hasText(NaraPhoneLock.DESKTOP_ONLY_NOTICE))
        compose.onNodeWithText(NaraPhoneLock.DESKTOP_ONLY_NOTICE).assertIsDisplayed()

        screen = 2
        compose.waitUntil(timeoutMillis = 10_000) {
            compose.onAllNodesWithText("짧고 핵심만").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("답변 말투").assertIsDisplayed()
        compose.onNodeWithText("짧고 핵심만").assertIsDisplayed()
        compose.onNodeWithText("대화 압축").assertIsDisplayed()
        compose.onNodeWithText("75%").assertIsDisplayed()
    }

    @Test
    fun realServerProviderCapabilitiesAndMobileLoginBoundary() {
        val standardToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(standardToken, MobileScope.MOBILE_STANDARD.wire)
        val hosts = InMemoryHostRepository(listOf(device.host), standardToken)
        val registry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, standardToken, device.host.id, device.host.pairedAtEpochMs)
        }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(http, json)
        val api = NetworkModule.provideApiService(retrofit)
        val repo = AccountFailoverRepositoryImpl(hosts, api)

        val accountSnapshot = runBlocking { repo.load().getOrThrow() }
        assertTrue(accountSnapshot.providers.entries.isNotEmpty())

        val targetId = accountSnapshot.accounts.firstOrNull()?.id ?: "acc-check"
        val loginReq = Request.Builder()
            .url("${device.host.baseUrl}/api/provider-accounts/$targetId/login-command")
            .post("""{}""".toRequestBody("application/json".toMediaType()))
            .build()
        http.newCall(loginReq).execute().use { res ->
            assertEquals(403, res.code)
        }

        val uiState = AccountFailoverUiState(
            slices = AccountFailoverProjection.buildSlices(accountSnapshot),
            allowConversationAccountSwitch = accountSnapshot.allowConversationAccountSwitch,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                AccountFailoverSectionPanel(
                    stateProvider = { uiState },
                    onRetryLoad = {},
                    hostName = device.host.displayName,
                    canSwitchConversationAccount = false,
                    canStartCliLogin = false,
                )
            }
        }
        compose.onNodeWithTag("mobile-login-boundary-notice").assertIsDisplayed()
        compose.onNodeWithText(ProviderLoginContract.MOBILE_LOGIN_NOTICE_TITLE).assertIsDisplayed()
        compose.onAllNodesWithText("authUrl", substring = true).assertCountEquals(0)
        compose.onAllNodesWithText("userCode", substring = true).assertCountEquals(0)
    }
}
