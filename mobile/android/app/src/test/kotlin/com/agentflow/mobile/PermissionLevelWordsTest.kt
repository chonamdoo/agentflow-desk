package com.agentflow.mobile

import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PermissionLevel
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.AgentConfiguration
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.ui.screens.resolveHomeComposerPermissionMode
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class PermissionLevelWordsTest {
    @get:Rule
    val compose = createComposeRule()

    private val server = MockWebServer().apply {
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest) = MockResponse().setResponseCode(404).setBody("{}")
        }
        start()
    }

    private val host = HostProfile(
        id = "host",
        displayName = "Desk",
        baseUrl = server.url("/").toString().trimEnd('/'),
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        scope = MobileScope.MOBILE_STANDARD.wire,
        isActive = true,
        pairedAtEpochMs = 1L,
    )

    private val workspace by lazy {
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, null, host.id, host.pairedAtEpochMs) }
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
        val repository = WorkspaceRepository(InMemoryHostRepository(listOf(host)), registry, api, SessionExpiry()) { error("Unexpected note") }
        WorkspaceViewModel(repository, DevicePrefs(RuntimeEnvironment.getApplication()))
    }

    @After
    fun stopServer() = server.shutdown()

    @Test
    fun everyLevelUsesTheAgreedWords() {
        val words = listOf("read_only", "supervised", "auto", "full").map { PermissionLevel.from(it)?.run { labelKo to descriptionKo } }
        assertEquals(
            listOf(
                "읽기 전용" to "파일을 읽기만 해요. 고치거나 커밋하지 않아요.",
                "승인 후 실행" to
                    "파일을 고치거나 명령을 실행하기 전에 물어봐요. 묻는 기능이 없는 프로바이더는 묻는 대신 파일을 고치지 않아요.",
                "자동" to "작업공간 자동 수정(auto) 정책이라 별도 승인 없이 파일이 바뀔 수 있습니다.",
                "전체 허용" to "묻지 않고 모두 실행해요.",
            ),
            words,
        )
        assertEquals(listOf(null, null, "later_level"), listOf(null, " ", "later_level").map(PermissionLevel::labelKo))
    }

    @Test
    fun everyProviderGetsTheSameWords() {
        listOf("claude", "codex", "agy", "local-llm").forEach { provider ->
            val project = RegisteredProject("p", "독서 모임", defaultProvider = provider, autonomy = "supervised")
            val mode = resolveHomeComposerPermissionMode(writable = true, selectedProject = project)
            assertEquals(provider, "승인 후 실행", mode?.label)
        }
    }

    @Test
    fun theProjectDefaultsNameTheSavedLevel() {
        compose.setContent {
            AgentFlowTheme {
                WorkspaceScreen(
                    host = host,
                    snapshot = DeskSnapshot(
                        serverVersion = "1", generatedAt = "", estop = EstopState(false),
                        bots = emptyList(), approvals = emptyList(), rooms = emptyList(), boardCards = emptyList(),
                        notifications = emptyList(), evidence = emptyList(), orchestratorSessionId = null,
                        projects = listOf(RegisteredProject("p", "독서 모임", autonomy = "supervised")),
                    ),
                    splitProjects = false,
                    selected = "p",
                    onSelectProject = {},
                    online = true,
                    scope = host.scope,
                    workspace = workspace,
                    onRefresh = {},
                    onSearch = {},
                    onRequest = {},
                    onSession = { _, _ -> },
                    onEvidence = {},
                    onModels = { Result.success(emptyList()) },
                    onBack = {},
                    onOpenDrawer = {},
                    onAllWork = {},
                )
            }
        }
        compose.onNodeWithTag("project-manage-toggle").performScrollTo().performClick()
        compose.onNodeWithText("환경 설정").performScrollTo().performClick()
        compose.onNodeWithText("승인 후 실행").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("supervised").assertDoesNotExist()
    }

    @Test
    fun theAppliedSettingsNameTheSavedLevel() {
        compose.setContent {
            AgentFlowTheme {
                AgentConfiguration(
                    host = host,
                    workspace = workspace,
                    projects = listOf(
                        RegisteredProject("p", "독서 모임", defaultProvider = "claude", autonomy = "full"),
                        RegisteredProject("q", "책방 소식"),
                    ),
                    close = {},
                    tools = {},
                    health = {},
                    modifier = Modifier,
                )
            }
        }
        compose.onNodeWithText("적용된 설정").performScrollTo().performClick()
        compose.onNodeWithText("claude · 전체 허용").assertIsDisplayed()
        compose.onNodeWithText("기본값").assertIsDisplayed()
    }
}
