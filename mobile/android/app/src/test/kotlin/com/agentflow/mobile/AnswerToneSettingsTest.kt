package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.AnswerToneSettings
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
class AnswerToneSettingsTest {
    @get:Rule
    val compose = createComposeRule()

    private val server = MockWebServer()
    private val patches = Collections.synchronizedList(mutableListOf<String>())

    @Volatile private var settings = """{"responseStyle":{"preset":"default","customText":""}}"""
    @Volatile private var patchStatus = 200
    @Volatile private var keepsChanges = true
    @Volatile private var losesReadAfterSave = false
    @Volatile private var failsNextRead = false
    private var reads = 0
    private var canWrite by mutableStateOf(true)
    private var reachable by mutableStateOf(true)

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
                        val saved = Json.parseToJsonElement(settings).jsonObject.getValue("responseStyle").jsonObject
                        val change = Json.parseToJsonElement(body).jsonObject.getValue("responseStyle").jsonObject
                        settings = """{"responseStyle":${JsonObject(saved + change)}}"""
                    }
                    failsNextRead = losesReadAfterSave
                } else if (failsNextRead) {
                    failsNextRead = false
                    return MockResponse().setResponseCode(500).setBody("{}")
                }
                return MockResponse().setBody(settings)
            }
        }
        server.start()
    }

    @After
    fun stopServer() = server.shutdown()

    private fun open(writable: Boolean = true, restoration: StateRestorationTester? = null) {
        canWrite = writable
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
        val counted = object : Workspace by repository {
            override suspend fun answerTone(host: HostProfile) = repository.answerTone(host).also { reads += 1 }
        }
        val workspace = WorkspaceViewModel(counted, DevicePrefs(RuntimeEnvironment.getApplication()))
        val content = @androidx.compose.runtime.Composable {
            AgentFlowTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    Text("설정")
                    AnswerToneSettings(host, workspace, canWrite, reachable)
                }
            }
        }
        if (restoration == null) compose.setContent(content) else restoration.setContent(content)
    }

    private fun awaitText(text: String) = compose.waitUntil(10_000) {
        compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    private fun awaitRow(label: String) = compose.waitUntil(10_000) {
        compose.onAllNodes(hasTestTag("answer-tone") and hasText(label)).fetchSemanticsNodes().isNotEmpty()
    }

    private fun awaitSaved(label: String) = compose.waitUntil(10_000) {
        compose.onAllNodesWithText("다음 답변부터 적용돼요.").fetchSemanticsNodes().isEmpty() &&
            compose.onAllNodes(hasTestTag("answer-tone") and hasText(label)).fetchSemanticsNodes().isNotEmpty()
    }

    private fun write(text: String) {
        pick("custom")
        compose.onNodeWithTag("answer-tone-text").performScrollTo().performTextReplacement(text)
    }

    private fun pick(preset: String) {
        compose.onNodeWithTag("answer-tone").performClick()
        compose.onNodeWithTag("answer-tone-$preset").performScrollTo().performClick()
    }

    @Test
    fun aPresetIsSavedWithoutTouchingTheWrittenTone() {
        settings = """{"responseStyle":{"preset":"default","customText":"내 말투"}}"""
        open()
        awaitText("쉬운 설명 · 간결체")
        compose.onNodeWithText("어떤 AI를 쓰든 똑같이 적용돼요.", substring = true).assertIsDisplayed()
        pick("concise")
        compose.onNodeWithText("저장").performClick()
        awaitSaved("실용 · 핵심형")
        assertEquals(listOf("""{"responseStyle":{"preset":"concise"}}"""), patches.toList())
    }

    @Test
    fun aWrittenToneNeedsTextWithinTheLimit() {
        open()
        awaitText("쉬운 설명 · 간결체")
        pick("custom")
        compose.onNodeWithText("저장").assertIsNotEnabled()
        compose.onNodeWithTag("answer-tone-text").performScrollTo().performTextReplacement("가".repeat(4001))
        compose.onNodeWithText("저장").assertIsNotEnabled()
        compose.onNodeWithTag("answer-tone-text").performTextReplacement(" 짧게 답해 주세요. ")
        compose.onNodeWithText("저장").performClick()
        awaitSaved("직접 입력")
        assertEquals(listOf("""{"responseStyle":{"preset":"custom","customText":"짧게 답해 주세요."}}"""), patches.toList())
    }

    @Test
    fun aReadonlyDeviceSeesTheToneAndHowToGetPermission() {
        open(writable = false)
        awaitText("보기 전용")
        compose.onNodeWithTag("answer-tone").assertHasNoClickAction()
        assertTrue(patches.isEmpty())
    }

    @Test
    fun aRefusedOrIgnoredChangeKeepsTheSavedTone() {
        patchStatus = 403
        open()
        awaitText("쉬운 설명 · 간결체")
        pick("friendly")
        compose.onNodeWithText("저장").performClick()
        awaitText("승인·검토 권한으로 다시 연결해 주세요.")
        patchStatus = 200
        keepsChanges = false
        compose.onNodeWithText("저장").performClick()
        awaitText("말투가 저장되지 않았어요.")
        compose.onNodeWithText("취소").performClick()
        compose.onNodeWithTag("answer-tone").assertTextContains("쉬운 설명 · 간결체")
        assertEquals(2, patches.size)
    }

    @Test
    fun aServerWithoutAKnownToneShowsNoSetting() {
        settings = """{"responseStyle":{"preset":"brand_new","customText":""}}"""
        open()
        compose.waitUntil(10_000) { reads == 1 }
        compose.waitForIdle()
        compose.onNodeWithTag("answer-tone-settings").assertDoesNotExist()
    }

    @Test
    fun aWrittenToneIsHeldWhileTheConnectionIsUnconfirmed() {
        open()
        awaitText("쉬운 설명 · 간결체")
        write("천천히 설명해 주세요")
        compose.runOnIdle { canWrite = false }
        compose.onNodeWithText("저장").assertIsNotEnabled()
        awaitText("연결이 돌아오면 바꿀 수 있어요.")
        compose.onAllNodesWithText("다시 연결해 주세요", substring = true).assertCountEquals(0)
        compose.runOnIdle { reachable = false }
        compose.onNodeWithTag("answer-tone-settings").assertDoesNotExist()
        compose.onNodeWithTag("answer-tone-text").assertTextContains("천천히 설명해 주세요")
        compose.onNodeWithText("저장").assertIsNotEnabled()
        assertTrue(patches.isEmpty())
        compose.runOnIdle {
            reachable = true
            canWrite = true
        }
        compose.onNodeWithText("저장").performClick()
        awaitSaved("직접 입력")
        assertEquals(listOf("""{"responseStyle":{"preset":"custom","customText":"천천히 설명해 주세요"}}"""), patches.toList())
    }

    @Test
    fun aWrittenToneSurvivesTheScreenBeingRecreated() {
        val restoration = StateRestorationTester(compose)
        open(restoration = restoration)
        awaitText("쉬운 설명 · 간결체")
        write("돌려도 남아야 해요")
        restoration.emulateSavedInstanceStateRestore()
        compose.onNodeWithTag("answer-tone-text").assertTextContains("돌려도 남아야 해요")
    }

    @Test
    fun aSavedToneIsReadAgainWhenTheFirstReadAfterSavingFails() {
        losesReadAfterSave = true
        open()
        awaitText("쉬운 설명 · 간결체")
        pick("concise")
        compose.onNodeWithText("저장").performClick()
        awaitText("HTTP 500")
        awaitRow("실용 · 핵심형")
        compose.onNodeWithText("취소").performClick()
        compose.onNodeWithTag("answer-tone").assertTextContains("실용 · 핵심형")
    }

    @Test
    fun aFailedReadAsksToCheckTheToneNotAList() {
        settings = "{"
        open()
        awaitText("말투를 다시 확인해 주세요.")
        compose.onAllNodesWithText("목록", substring = true).assertCountEquals(0)
    }
}
