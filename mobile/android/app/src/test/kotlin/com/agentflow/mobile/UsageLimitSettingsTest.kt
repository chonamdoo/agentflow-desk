package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.isOff
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.UsageLimitUi
import com.agentflow.mobile.ui.screens.UsageLimitSettings
import com.agentflow.mobile.ui.screens.rememberUsageLimit
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.util.Collections
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h900dp-xhdpi")
class UsageLimitSettingsTest {
    @get:Rule
    val compose = createComposeRule()

    private val server = MockWebServer()
    private val patches = Collections.synchronizedList(mutableListOf<String>())

    @Volatile private var settings = """{"sessions":{"autoRetry":true,"prFeedback":true}}"""
    @Volatile private var patchStatus = 200
    @Volatile private var keepsChanges = true

    @Before
    fun startServer() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                if (request.path != "/api/settings") return MockResponse().setResponseCode(404)
                if (request.method == "PATCH") {
                    val body = request.body.readUtf8()
                    patches += body
                    if (patchStatus != 200) return MockResponse().setResponseCode(patchStatus).setBody("{}")
                    if (keepsChanges) {
                        val saved = Json.parseToJsonElement(settings).jsonObject.getValue("sessions").jsonObject
                        val change = Json.parseToJsonElement(body).jsonObject.getValue("sessions").jsonObject
                        settings = """{"sessions":${JsonObject(saved + change)}}"""
                    }
                }
                return MockResponse().setBody(settings)
            }
        }
        server.start()
    }

    @After
    fun stopServer() = server.shutdown()

    private fun phone(writable: Boolean): Pair<HostProfile, WorkspaceViewModel> {
        val host = HostProfile(
            id = "host",
            displayName = "Desk",
            baseUrl = server.url("/").toString().trimEnd('/'),
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = (if (writable) MobileScope.MOBILE_STANDARD else MobileScope.MOBILE_READONLY).wire,
            isActive = true,
            pairedAtEpochMs = 1L,
        )
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, null, host.id, host.pairedAtEpochMs) }
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
        val repository = WorkspaceRepository(InMemoryHostRepository(listOf(host)), registry, api, SessionExpiry()) { error("Unexpected note") }
        val workspace = WorkspaceViewModel(repository, DevicePrefs(RuntimeEnvironment.getApplication()))
        return host to workspace
    }

    private fun open(writable: Boolean = true, accounts: AccountFailoverUiState = AccountFailoverUiState()) {
        val (host, workspace) = phone(writable)
        compose.setContent {
            AgentFlowTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    Text("설정")
                    UsageLimitSettings(host, workspace, writable, accounts)
                }
            }
        }
    }

    private fun awaitText(text: String) = compose.waitUntil(10_000) {
        compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    private val switch get() = compose.onNodeWithTag("usage-limit-resume-switch")

    @Test
    fun turningItOffIsSavedAndTheSwitchFollows() {
        open()
        awaitText("컴퓨터에서 AgentFlow를 켜 두면 한도가 풀린 뒤 같은 계정으로 이어서 해요. 이미 멈춘 대화에는 적용되지 않아요.")
        awaitText("다른 계정이나 유료 API로 저절로 바꾸지 않아요.")
        switch.assertIsOn().performClick()
        compose.waitUntil(10_000) {
            compose.onAllNodes(hasTestTag("usage-limit-resume-switch") and isOff()).fetchSemanticsNodes().isNotEmpty()
        }
        switch.assertIsEnabled()
        assertEquals(listOf("""{"sessions":{"autoRetry":false}}"""), patches.toList())
    }

    @Test
    fun aRefusedOrIgnoredChangeKeepsTheSavedValue() {
        patchStatus = 403
        open()
        awaitText("한도가 풀리면 이어서 하기")
        switch.performClick()
        awaitText("승인·검토 권한으로 다시 연결해 주세요.")
        switch.assertIsOn()
        patchStatus = 200
        keepsChanges = false
        compose.waitForIdle()
        switch.performClick()
        awaitText("한도 설정이 저장되지 않았어요.")
        switch.assertIsOn()
        assertEquals(2, patches.size)
    }

    @Test
    fun aReadonlyDeviceSeesTheValueAndHowToGetPermission() {
        open(writable = false)
        awaitText("보기 전용")
        compose.waitUntil(10_000) {
            compose.onAllNodes(hasTestTag("usage-limit-resume-switch")).fetchSemanticsNodes().isNotEmpty()
        }
        switch.assertIsOn().assertIsNotEnabled()
        compose.onNodeWithText("보기만 할 수 있어서 새 대화에 쓸 계정을 고를 수 없어요.", substring = true).assertIsDisplayed()
        compose.onAllNodesWithText("컴퓨터의 AgentFlow 설정에서 켜면", substring = true).assertCountEquals(0)
        assertTrue(patches.isEmpty())
    }

    @Test
    fun switchedOffThePhoneAsksNothingAndBuildsNoCard() {
        val (host, workspace) = phone(writable = true)
        var loads = 0
        var built: UsageLimitUi? = UsageLimitUi(0L, null, null, false) {}
        compose.setContent {
            built = rememberUsageLimit(host, "s-1", true, null, 0L, false, workspace, { loads += 1 }, {}, on = false)
        }
        compose.waitForIdle()
        assertNull(built)
        assertEquals(0, loads)
        assertEquals(0, server.requestCount)
    }

    @Test
    fun aServerThatDoesNotSayShowsNoSwitch() {
        settings = """{"sessions":{}}"""
        open(accounts = AccountFailoverUiState(allowConversationAccountSwitch = true))
        awaitText("켜져 있어요. 아래 연결 계정에서 고른 계정은 새로 만드는 대화에 한 번만 써요.")
        compose.waitUntil(10_000) { server.requestCount == 1 }
        compose.waitForIdle()
        switch.assertDoesNotExist()
    }
}
