package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ComposerUsage
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.components.ComposerUsageSource
import com.agentflow.mobile.ui.components.LocalComposerUsage
import com.agentflow.mobile.ui.screens.CompactionSettings
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionCompactAction
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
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
class CompactionSettingsTest {
    @get:Rule
    val compose = createComposeRule()

    private val server = MockWebServer()
    private val patches = Collections.synchronizedList(mutableListOf<String>())

    @Volatile private var compaction = """{"idleCompactEnabled":false,"idleCompactMinUsedPercent":50}"""
    @Volatile private var patchStatus = 200
    @Volatile private var keepsChanges = true
    @Volatile private var readStatus = 200
    private var reachable by mutableStateOf(true)
    private var canWrite by mutableStateOf(true)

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
                        val change = Json.parseToJsonElement(body).jsonObject.getValue("compaction").jsonObject
                        compaction = JsonObject(Json.parseToJsonElement(compaction).jsonObject + change).toString()
                    }
                } else if (readStatus != 200) {
                    return MockResponse().setResponseCode(readStatus).setBody("{}")
                }
                return MockResponse().setBody("""{"compaction":$compaction}""")
            }
        }
        server.start()
    }

    @After
    fun stopServer() = server.shutdown()

    private fun open(writable: Boolean = true, restoration: StateRestorationTester? = null) {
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
        val content: @Composable () -> Unit = {
            AgentFlowTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    CompactionSettings(host, workspace, writable && canWrite, reachable)
                }
            }
        }
        if (restoration == null) compose.setContent(content) else restoration.setContent(content)
    }

    private fun awaitText(text: String) = compose.waitUntil(10_000) {
        compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    private fun SemanticsNodeInteraction.pressInSheet() {
        assertIsDisplayed().assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
    }

    @Test
    fun turningIdleCompactionOnShowsItsLevelAndSavesOnlyTheChangedField() {
        open()
        awaitText("모델에 맡겨요.")
        listOf("AI가 읽어 둔 파일은 다시 읽어야 할 수 있어요.", "지금은 1시간 캐시를 쓴 Claude 대화에만 적용돼요.").forEach {
            compose.onNodeWithText(it, substring = true).performScrollTo().assertIsDisplayed()
        }
        compose.onAllNodesWithTag("compaction-idle-percent").fetchSemanticsNodes().let { assertTrue(it.isEmpty()) }
        val minimum = with(compose.density) { 44.dp.toPx() }
        val touch = compose.onNodeWithTag("compaction-idle-switch").fetchSemanticsNode().touchBoundsInRoot
        assertTrue("$touch", touch.width >= minimum && touch.height >= minimum)
        compose.onNodeWithTag("compaction-idle-switch").assertIsOff()
            .performTouchInput { click(Offset(center.x, center.y - 21.dp.toPx())) }
        awaitText("50% 이상. 이보다 적게 찬 대화는 그대로 둬요.")
        compose.onNodeWithTag("compaction-idle-switch").assertIsOn()
        compose.onNodeWithTag("compaction-idle-percent").performScrollTo().performClick()
        compose.onNodeWithTag("compaction-percent-input").performScrollTo().performTextInput("39")
        compose.onNodeWithText("저장").assertIsNotEnabled()
        compose.onNodeWithText("75%").performScrollTo().pressInSheet()
        compose.onNodeWithText("저장").performScrollTo().pressInSheet()
        awaitText("75% 이상.")
        assertEquals(
            listOf("""{"compaction":{"idleCompactEnabled":true}}""", """{"compaction":{"idleCompactMinUsedPercent":75}}"""),
            patches.toList(),
        )
    }

    @Test
    fun theAutomaticLevelCanBeTypedAndHandedBackToTheModel() {
        open()
        awaitText("모델에 맡겨요.")
        compose.onNodeWithTag("compaction-auto").performClick()
        compose.onNodeWithTag("compaction-percent-input").performScrollTo().performTextInput("63")
        compose.onNodeWithText("저장").performScrollTo().pressInSheet()
        awaitText("63%가 차면")
        compose.onNodeWithTag("compaction-auto").performClick()
        compose.onNodeWithTag("compaction-percent-input").performScrollTo().assertTextContains("63")
        compose.onNodeWithText("모델에 맡기기").performScrollTo().pressInSheet()
        compose.onNodeWithText("저장").performScrollTo().pressInSheet()
        awaitText("모델에 맡겨요.")
        assertEquals(
            listOf("""{"compaction":{"autoCompactThresholdPercent":63}}""", """{"compaction":{"autoCompactThresholdPercent":null}}"""),
            patches.toList(),
        )
    }

    @Test
    fun aTypedLevelSurvivesTheScreenBeingCreatedAgain() {
        val restoration = StateRestorationTester(compose)
        open(restoration = restoration)
        awaitText("모델에 맡겨요.")
        compose.onNodeWithTag("compaction-auto").performClick()
        compose.onNodeWithTag("compaction-percent-input").performScrollTo().performTextInput("63")

        restoration.emulateSavedInstanceStateRestore()

        compose.onNodeWithTag("compaction-percent-input").performScrollTo().assertTextContains("63")
        assertTrue(patches.isEmpty())
    }

    private fun showConversation(
        usage: Result<ComposerUsage>,
        estopActive: Boolean = false,
        onCompact: () -> Unit = {},
    ) {
        val source = ComposerUsageSource("host", "local", 1L) { usage }
        val session = ProjectSessionSummary(sessionId = "s1", projectId = "p", title = "대화", status = "idle", provider = "local-llm")
        compose.setContent {
            AgentFlowTheme {
                CompositionLocalProvider(LocalComposerUsage provides source) {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(sessionId = "s1", session = session),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = estopActive,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        compactAction = { SessionCompactAction(!estopActive, false, null, null, onCompact = onCompact) },
                    )
                }
            }
        }
    }

    @Test
    fun compactNowStaysWhenAProviderReportsNoUsage() {
        var runs = 0
        showConversation(Result.failure(IllegalStateException("컨텍스트를 불러올 수 없습니다.")), onCompact = { runs += 1 })
        compose.onNodeWithTag("composer-plus-button").performClick()
        compose.onNodeWithTag("composer-usage").assertDoesNotExist()
        compose.onNodeWithTag("project-session-compact-button").performScrollTo().performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithText("압축 실행").performClick()
        compose.runOnIdle { assertEquals(1, runs) }
    }

    @Test
    fun compactNowStaysOnAHaltedConversationAndCannotBePressed() {
        showConversation(Result.success(ComposerUsage(null, null, null, null)), estopActive = true)
        compose.onNodeWithTag("composer-plus-button").assertDoesNotExist()
        compose.onNodeWithTag("project-session-compact-button").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithText("전체 정지 중에는 메시지를 보낼 수 없습니다.").assertIsDisplayed()
    }

    @Test
    fun aServerWithoutIdleCompactionOnlyOffersTheAutomaticLevel() {
        compaction = """{"autoCompactThresholdPercent":85}"""
        open()
        awaitText("85%가 차면")
        compose.onNodeWithText("쉬는 대화 미리 압축").assertDoesNotExist()
        compose.onNodeWithTag("compaction-idle-switch").assertDoesNotExist()
    }

    @Test
    fun aReadonlyDeviceSeesTheValuesAndHowToGetPermission() {
        compaction = """{"idleCompactEnabled":true,"idleCompactMinUsedPercent":60}"""
        open(writable = false)
        awaitText("60% 이상.")
        compose.onNodeWithText("보기 전용").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("compaction-idle-switch").assertIsOn().assertIsNotEnabled()
        compose.onNodeWithTag("compaction-auto").assertHasNoClickAction()
        compose.onNodeWithTag("compaction-idle-percent").assertHasNoClickAction()
        assertTrue(patches.isEmpty())
    }

    @Test
    fun anUnreachableComputerKeepsTheRowLockedAndSaysItIsTheConnection() {
        reachable = false
        readStatus = 500
        open()
        awaitText("컴퓨터 연결을 확인한 뒤 바꿀 수 있어요.")
        awaitText("압축 설정을 확인해 주세요")
        compose.onNodeWithText("자동 압축").performScrollTo().assertIsDisplayed().assertHasNoClickAction()
        compose.onNodeWithText("연결 확인 필요").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("보기 전용").assertDoesNotExist()

        readStatus = 200
        compaction = """{"idleCompactEnabled":true,"idleCompactMinUsedPercent":60}"""
        compose.runOnIdle {
            reachable = true
        }
        awaitText("60% 이상.")
        compose.onNodeWithText("연결 확인 필요").assertDoesNotExist()
        compose.onNodeWithTag("compaction-idle-switch").assertIsEnabled()

        compose.runOnIdle { reachable = false }
        compose.onNodeWithText("연결 확인 필요").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("compaction-idle-switch").assertIsOn().assertIsNotEnabled()
        compose.onNodeWithTag("compaction-auto").assertHasNoClickAction()
        compose.onNodeWithTag("compaction-idle-percent").assertHasNoClickAction()
        compose.onNodeWithText("보기 전용").assertDoesNotExist()
        assertTrue(patches.isEmpty())
    }

    @Test
    fun aTypedLevelIsHeldWhileTheConnectionIsUnconfirmed() {
        open()
        awaitText("모델에 맡겨요.")
        compose.onNodeWithTag("compaction-auto").performClick()
        compose.onNodeWithTag("compaction-percent-input").performScrollTo().performTextInput("63")

        compose.runOnIdle { canWrite = false }
        compose.onNodeWithText("저장").assertIsNotEnabled()
        compose.onNodeWithTag("compaction-percent-input").performScrollTo().assertTextContains("63")
        compose.onNodeWithText("보기 전용").assertDoesNotExist()
        assertTrue(patches.isEmpty())

        compose.runOnIdle { canWrite = true }
        compose.onNodeWithText("저장").performScrollTo().pressInSheet()
        awaitText("63%가 차면")
        assertEquals(listOf("""{"compaction":{"autoCompactThresholdPercent":63}}"""), patches.toList())
    }

    @Test
    fun aRefusedOrIgnoredChangeKeepsTheSavedValueAndSaysSo() {
        patchStatus = 403
        open()
        awaitText("모델에 맡겨요.")
        compose.onNodeWithTag("compaction-idle-switch").performScrollTo().performClick()
        awaitText("승인·검토 권한으로 다시 연결해 주세요.")
        compose.onNodeWithTag("compaction-idle-switch").assertIsOff()
        patchStatus = 200
        keepsChanges = false
        compose.onNodeWithTag("compaction-idle-switch").performScrollTo().performClick()
        awaitText("압축 설정이 저장되지 않았어요.")
        compose.onNodeWithTag("compaction-idle-switch").assertIsOff()
        assertEquals(2, patches.size)
    }

    @Test
    fun compactNowLivesInTheComposerUsageSheetAndRunsAfterConfirmation() {
        var runs = 0
        val source = ComposerUsageSource("host", "local", 1L) { Result.success(ComposerUsage(64000, 136000, 200000, 32.0)) }
        compose.setContent {
            AgentFlowTheme {
                CompositionLocalProvider(LocalComposerUsage provides source) {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(sessionId = "s1"),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        compactAction = {
                            SessionCompactAction(true, false, null, null, onCompact = { runs += 1 })
                        },
                    )
                }
            }
        }
        compose.onNodeWithTag("project-session-compact-button").assertDoesNotExist()
        compose.onNodeWithTag("composer-plus-button").performClick()
        compose.onNodeWithTag("composer-usage").performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithTag("project-session-compact-button").performScrollTo().performSemanticsAction(SemanticsActions.OnClick)
        assertEquals(0, runs)
        compose.onNodeWithText("압축 실행").performClick()
        compose.runOnIdle { assertEquals(1, runs) }
    }
}
