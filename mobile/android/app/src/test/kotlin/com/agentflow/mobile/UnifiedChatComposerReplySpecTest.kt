package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ComposerUsage
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SubscriptionLimit
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.SendMessageInputDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendRoomMessageRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.components.ComposerContextButton
import com.agentflow.mobile.ui.components.ComposerUsageScope
import com.agentflow.mobile.ui.components.ComposerUsageSource
import com.agentflow.mobile.ui.components.ComposerUsageState
import com.agentflow.mobile.ui.components.MobileMenuActions
import com.agentflow.mobile.ui.components.SubscriptionLinks
import com.agentflow.mobile.ui.components.SubscriptionStrip
import com.agentflow.mobile.ui.components.remainingLabel
import com.agentflow.mobile.ui.components.LocalComposerUsage
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.screens.AppReleaseUpdateScreen
import com.agentflow.mobile.ui.screens.AppUpdateHomeNoticeBanner
import com.agentflow.mobile.update.AppReleaseAvailability
import com.agentflow.mobile.update.AppReleaseChannel
import com.agentflow.mobile.update.AppReleaseInstalledBuild
import com.agentflow.mobile.update.AppReleasePhase
import com.agentflow.mobile.update.AppReleaseUpdateReducer
import com.agentflow.mobile.update.AppReleaseUpdateUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class UnifiedChatComposerReplySpecTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun compactModelMenuChangesEffortAndPlusLongPressShowsAddHint() {
        val model = ChatModelOption("test", "local", "m", "모델", efforts = listOf("low", "high"))
        var selected by mutableStateOf<ChatModelOption?>(model)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(239.dp)) {
                    UnifiedChatComposer(
                        value = "",
                        placeholder = "메시지",
                        canSend = false,
                        isSending = false,
                        onEdit = {},
                        onSend = {},
                        onOpenPlus = {},
                        modelTargetId = "session",
                        selectedModel = selected,
                        onLoadModels = { Result.success(listOf(model)) },
                        onSelectModel = { selected = it },
                    )
                }
            }
        }
        composeRule.onNodeWithTag("composer-plus-button").performTouchInput { longClick() }
        composeRule.onNodeWithText("추가").assertIsDisplayed()
        composeRule.onNodeWithContentDescription("모델 및 생각하는 정도 선택", substring = true).performClick()
        composeRule.onNodeWithTag("model-picker-effort").performSemanticsAction(SemanticsActions.OnClick)
        composeRule.onNodeWithText("높음").performScrollTo().assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        composeRule.runOnIdle { assertEquals("high", selected?.effort) }
    }

    @Test
    fun drawerShowsZeroAndDistinguishesMissingEmptyErrorAndExpiredLimits() {
        val row = SubscriptionLimit("future", "a", "Future", null, "account", "available", 0, null, null, null)
        var state by mutableStateOf<Loadable<List<SubscriptionLimit>?>>(Loadable.Loaded(listOf(row)))
        var retry = false
        var report = false
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(296.dp)) {
                    SubscriptionStrip(state, onReport = { report = true }, onRetry = { retry = true })
                }
            }
        }
        composeRule.onNodeWithText("Future").assertIsDisplayed()
        composeRule.onNodeWithText("0% 남음").assertIsDisplayed()
        composeRule.runOnIdle {
            state = Loadable.Loaded(listOf(row.copy(accountLabel = "A"), row.copy(accountId = "b", accountLabel = "B")))
        }
        composeRule.onNodeWithText("Future · A").assertIsDisplayed()
        composeRule.onNodeWithText("Future · B").assertIsDisplayed()
        composeRule.runOnIdle { state = Loadable.Loaded(listOf(row.copy(state = "expired"))) }
        composeRule.onNodeWithText("만료").assertIsDisplayed()
        composeRule.onNodeWithText("0% 남음").assertDoesNotExist()
        composeRule.runOnIdle { state = Loadable.Loaded(null) }
        composeRule.onNodeWithText("구독 요약 미지원").assertIsDisplayed()
        composeRule.runOnIdle { state = Loadable.Loaded(emptyList()) }
        composeRule.onNodeWithText("구독 계정 없음").assertIsDisplayed()
        composeRule.runOnIdle { state = Loadable.Failed("한도 조회 실패") }
        composeRule.onNodeWithText("조회 실패 · 재시도").performClick()
        composeRule.runOnIdle { assertTrue(retry) }
        composeRule.onNodeWithText("내 사용량").performClick()
        composeRule.runOnIdle { assertTrue(report) }
        for (invalid in listOf(null, -1, 101)) {
            assertEquals("미확인", row.copy(remainingPercent = invalid).remainingLabel())
        }
        assertEquals("갱신 필요", row.copy(state = "stale").remainingLabel())
        assertEquals("미집계", row.copy(state = "unmetered").remainingLabel())
    }

    @Test
    fun drawerRetainsTheSelectedAccountOnRefreshAndForgetsItOnHostChange() {
        val host = HostProfile("one", "A", "http://127.0.0.1", transportKind = TailscaleTransportKind.LAN_FALLBACK)
        var active by mutableStateOf(host)
        val account = SubscriptionLimit("future", "a", "Future", null, "account", "available", 23, null, null, null)
        val local = account.copy(accountId = "default", source = "host", accountLabel = " ")
        val rows = MutableStateFlow(Loadable.Loaded(listOf(local, account)))
        val other = MutableStateFlow(Loadable.Loaded(listOf(local.copy(remainingPercent = 91))))
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                SubscriptionLinks(MobileMenuActions(active, {}, {}, {}, {}, {}, {}, {}, readLimits = {
                    if (it == host) rows else other
                })) {}
            }
        }
        composeRule.onNodeWithText("Future · 기본 연결").performClick()
        composeRule.onNodeWithText("기본 연결").assertIsDisplayed()
        composeRule.runOnIdle {
            rows.value = Loadable.Loaded(listOf(account, local.copy(accountLabel = "Studio", remainingPercent = 63)))
        }
        composeRule.onNodeWithText("Studio").assertIsDisplayed()
        composeRule.onNodeWithText("전체 사용량 리포트").assertIsDisplayed()
        composeRule.runOnIdle { active = host.copy(id = "two", pairedAtEpochMs = 9) }
        composeRule.onNodeWithText("전체 사용량 리포트").assertDoesNotExist()
        composeRule.onNodeWithText("91% 남음").assertIsDisplayed()
        composeRule.onNodeWithText("63% 남음").assertDoesNotExist()
    }

    @Test
    fun contextRefreshFailureKeepsReadingWithoutReloadingAtDismissAndIsolatesRoom() {
        val calls = mutableListOf<String>()
        var scope by mutableStateOf("bot:42")
        val source = ComposerUsageSource("host", "local", 1L) { id ->
            calls.add(id)
            when (calls.size) {
                1 -> Result.success(ComposerUsage(64000, 136000, 200000, 32.0))
                3 -> Result.success(ComposerUsage(82000, 118000, 200000, 41.0))
                else -> Result.failure(IllegalStateException("offline"))
            }
        }
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(LocalComposerUsage provides source) {
                    UnifiedChatComposer(
                        value = "",
                        placeholder = "메시지",
                        canSend = false,
                        isSending = false,
                        onEdit = {},
                        onSend = {},
                        usageSessionId = scope,
                    )
                }
            }
        }
        composeRule.onNodeWithTag("composer-plus-button").performClick()
        composeRule.onNodeWithContentDescription("컨텍스트 32%").performSemanticsAction(SemanticsActions.OnClick)
        composeRule.onNodeWithText("새로고침하지 못해 이전 사용량을 표시합니다.").assertIsDisplayed()
        composeRule.onNodeWithText("64,000", substring = true).assertIsDisplayed()
        composeRule.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.Dismiss)).onLast()
            .performSemanticsAction(SemanticsActions.Dismiss)
        composeRule.waitForIdle()
        composeRule.onNodeWithContentDescription("컨텍스트 32%").assertIsDisplayed()
        composeRule.runOnIdle { assertEquals(listOf("bot:42", "bot:42"), calls) }
        composeRule.onNodeWithContentDescription("컨텍스트 32%").performSemanticsAction(SemanticsActions.OnClick)
        composeRule.onNodeWithText("82,000", substring = true).assertIsDisplayed()
        composeRule.onNodeWithText("새로고침하지 못해 이전 사용량을 표시합니다.").assertDoesNotExist()
        scope = "room:42"
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag("composer-usage").assertCountEquals(0)
        composeRule.onNodeWithText("82,000", substring = true).assertDoesNotExist()
        composeRule.runOnIdle { assertEquals(listOf("bot:42", "bot:42", "bot:42", "room:42"), calls) }
    }

    @Test
    fun contextUsageDoesNotCarryBetweenHostsSharingTheSameSessionId() {
        val first = ComposerUsageSource("first", "local", 1L) {
            Result.success(ComposerUsage(64000, 136000, 200000, 32.0))
        }
        var source by mutableStateOf(first)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                ComposerContextButton(source, "bot:42", busy = false)
            }
        }
        composeRule.onNodeWithContentDescription("컨텍스트 32%").assertIsDisplayed()
        source = first.copy(hostId = "second", read = { Result.failure(IllegalStateException("offline")) })
        composeRule.onAllNodesWithTag("composer-usage").assertCountEquals(0)
        source = first
        composeRule.onNodeWithContentDescription("컨텍스트 32%").assertIsDisplayed()
        source = first.copy(pairedAt = 2L, read = { Result.failure(IllegalStateException("offline")) })
        composeRule.onAllNodesWithTag("composer-usage").assertCountEquals(0)
        source = first
        composeRule.onNodeWithContentDescription("컨텍스트 32%").assertIsDisplayed()
        source = first.copy(baseUrl = "second-endpoint", read = { Result.failure(IllegalStateException("offline")) })
        composeRule.onAllNodesWithTag("composer-usage").assertCountEquals(0)
    }

    @Test
    fun compactContextUsageMarksUnknownAndShowsObservedZeroWithoutTheMark() {
        var session by mutableStateOf("room:42")
        val source = ComposerUsageSource("host", "local", 1L) { id ->
            Result.success(
                if (id == "room:42") ComposerUsage(null, null, 200000, null)
                else ComposerUsage(0, 200000, 200000, 0.0),
            )
        }
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                ComposerContextButton(source, session, busy = true)
            }
        }
        composeRule.onNodeWithContentDescription("컨텍스트 미확인").assertIsDisplayed()
        composeRule.onNodeWithTag("composer-usage-unknown", useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithContentDescription("컨텍스트 미확인").performClick()
        composeRule.onNodeWithText("사용한 토큰  —").assertIsDisplayed()
        composeRule.onNodeWithText("남은 토큰  —").assertIsDisplayed()
        session = "bot:42"
        composeRule.onNodeWithContentDescription("컨텍스트 0%").assertIsDisplayed()
        composeRule.onNodeWithTag("composer-usage-unknown", useUnmergedTree = true).assertDoesNotExist()
    }

    @Test
    fun contextSheetShowsModelAndCompactionOwnerAndMarksMissingValuesUnknown() {
        var session by mutableStateOf("bot:provider")
        val owners = mapOf(
            "bot:provider" to "provider",
            "bot:session" to "session",
            "bot:user" to "user",
            "bot:desk" to "desk",
        )
        val source = ComposerUsageSource("host", "local", 1L) { id ->
            val usage = ComposerUsage(50000, 150000, 200000, 25.0)
            Result.success(owners[id]?.let { usage.copy(model = "model-a", compactionOwner = it) } ?: usage)
        }
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                ComposerContextButton(source, session, busy = true)
            }
        }
        val labels = mapOf(
            "bot:provider" to "제공자 기본 정책",
            "bot:session" to "이 세션",
            "bot:user" to "전역 사용자 설정",
            "bot:desk" to "Nara 직접 관리",
        )
        for ((id, label) in labels) {
            session = id
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("composer-usage").performSemanticsAction(SemanticsActions.OnClick)
            composeRule.onNodeWithText("모델  model-a").assertIsDisplayed()
            composeRule.onNodeWithText("조기 압축 주체  $label").assertIsDisplayed()
        }
        session = "bot:unknown"
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("composer-usage").performSemanticsAction(SemanticsActions.OnClick)
        composeRule.onNodeWithText("모델  미확인").assertIsDisplayed()
        composeRule.onNodeWithText("조기 압축 주체  미확인").assertIsDisplayed()
        composeRule.onNodeWithText("사용한 토큰  50,000").assertIsDisplayed()
    }

    @Test
    fun contextUsageRejectsEarlierRequestCompletingAfterNewerReply() = runBlocking {
        val state = ComposerUsageState(ComposerUsageScope("first", "local", 1L, "bot:42"))
        val resume = CompletableDeferred<Unit>()
        val late = launch(start = CoroutineStart.UNDISPATCHED) {
            state.refresh {
                resume.await()
                Result.success(ComposerUsage(64000, 136000, 200000, 32.0))
            }
        }
        state.refresh { Result.success(ComposerUsage(82000, 118000, 200000, 41.0)) }
        resume.complete(Unit)
        late.join()
        assertEquals(41.0, state.reading?.usage?.percent)
        assertEquals(false, state.reading?.stale)
    }

    @Test
    fun contextSessionPathPreservesLiteralBotAndRoomPrefix() {
        val baseUrl = System.getenv("AFDESK_TEST_SERVER_URL")?.takeIf(String::isNotBlank)
        val localServer = if (baseUrl == null) MockWebServer().apply { start() } else null
        try {
            val registry = ActiveHostRegistry()
            registry.update(baseUrl ?: requireNotNull(localServer).url("/").toString(), if (localServer == null) System.getenv("AFDESK_TEST_TOKEN") else null)
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            for (id in listOf("room:room-release-check", "bot:room-release-check")) {
                localServer?.enqueue(MockResponse().setBody("""{"sessionId":"$id","contextUsage":{"usageStatus":"unknown"}}"""))
                val result = runBlocking { api.getSessionUsage(id, requireNotNull(registry.snapshot()).binding) }
                assertEquals("/api/usage/sessions/$id", result.raw().request.url.encodedPath)
                assertTrue(result.isSuccessful)
                assertEquals(id, result.body()?.sessionId)
                assertTrue(result.body()?.contextUsage != null)
            }
        } finally {
            localServer?.shutdown()
        }
    }

    @Test
    fun composerRealHttpJourneyPersistsReplyReEntryUpdatesMenuAndPreservesDraftOnRejection() {
        val liveBaseUrl = System.getenv("AFDESK_TEST_SERVER_URL")?.trim()?.takeIf { it.isNotEmpty() }
        val liveToken = System.getenv("AFDESK_TEST_TOKEN")?.trim().orEmpty()
        val liveRoomId = System.getenv("AFDESK_TEST_ROOM_ID")?.trim()?.takeIf { it.isNotEmpty() }
        var mockServer: MockWebServer? = null
        val persistedMockMessages = mutableListOf<String>()

        val baseUrl = if (liveBaseUrl != null) {
            liveBaseUrl.trimEnd('/')
        } else {
            val server = MockWebServer()
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    val path = request.path.orEmpty()
                    return when {
                        path == "/api/snapshot" -> MockResponse()
                            .setResponseCode(200)
                            .setBody("""{"serverVersion":"9.9.9-remote","generatedAt":"2026-12-13T00:00:00Z","estop":{"active":false}}""")
                        request.method == "GET" && path == "/api/bots/rooms/room-mock-1047" -> MockResponse()
                            .setResponseCode(200)
                            .setBody("""{"roomId":"room-mock-1047","roomSendScope":"${"a".repeat(64)}"}""")
                        request.method == "POST" && path == "/api/bots/rooms/room-mock-1047/messages" -> {
                            val body = request.body.readUtf8()
                            val extracted = Regex(""""content"\s*:\s*"((?:\\.|[^"])*)"""").find(body)?.groupValues?.get(1)
                                ?.replace("\\n", "\n").orEmpty()
                            persistedMockMessages.add(extracted)
                            MockResponse()
                                .setResponseCode(200)
                                .setBody("""{"roomId":"room-mock-1047","message":{"messageId":"rmsg-1","content":"실서버 답장 저장 검증\n둘째 줄 확인"}}""")
                        }
                        request.method == "GET" && path.startsWith("/api/bots/rooms/room-mock-1047/messages") -> {
                            val escaped = persistedMockMessages.lastOrNull().orEmpty().replace("\n", "\\n")
                            MockResponse()
                                .setResponseCode(200)
                                .setBody("""{"roomId":"room-mock-1047","items":[{"messageId":"rmsg-1","roomId":"room-mock-1047","senderRole":"user","content":"$escaped"}],"hasMore":false}""")
                        }
                        path == "/api/sessions/nonexistent-session-1047/messages" -> MockResponse()
                            .setResponseCode(404)
                            .setBody("""{"error":{"code":"session_not_found","message":"No such session"}}""")
                        else -> MockResponse().setResponseCode(404).setBody("""{"error":"not_found"}""")
                    }
                }
            }
            server.start()
            mockServer = server
            server.url("/").toString().trimEnd('/')
        }
        val targetRoomId = liveRoomId ?: "room-mock-1047"

        try {
            val registry = ActiveHostRegistry()
            registry.update(baseUrl, liveToken.ifEmpty { null })
            val endpoint = requireNotNull(registry.snapshot())
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(client, NetworkModule.provideJson())
            val api = NetworkModule.provideApiService(retrofit)

            val snapResp = runBlocking { api.getSnapshot() }
            assertTrue("GET /api/snapshot failed: HTTP ${snapResp.code()}", snapResp.isSuccessful)
            val remoteServerVersion = snapResp.body()?.serverVersion.orEmpty()
            assertTrue("Expected non-blank serverVersion", remoteServerVersion.isNotBlank())
            val installedAppBuild = AppReleaseInstalledBuild.current()
            assertEquals(BuildConfig.VERSION_NAME, installedAppBuild.versionName)
            assertTrue(
                "Installed app build (${installedAppBuild.versionName}) must stay isolated from remote server ($remoteServerVersion)",
                installedAppBuild.versionName != remoteServerVersion,
            )

            val roomDetailResp = runBlocking { api.getRoom(targetRoomId, endpoint.binding) }
            assertTrue("GET /api/bots/rooms/$targetRoomId failed: HTTP ${roomDetailResp.code()}", roomDetailResp.isSuccessful)
            val roomBody = roomDetailResp.body()
            val roomSendScope = ((roomBody?.get("roomSendScope")
                ?: (roomBody?.get("room") as? JsonObject)?.get("roomSendScope")) as? JsonPrimitive)
                ?.contentOrNull
                .orEmpty()
            assertTrue("Expected server-issued roomSendScope", roomSendScope.isNotBlank())

            val context = ApplicationProvider.getApplicationContext<android.content.Context>()
            val prefs = DevicePrefs(context)
            prefs.setAppUpdateAlerts(true)

            val replyContent = "실서버 답장 저장 검증\n둘째 줄 확인"
            var draft by mutableStateOf(replyContent)
            var attachments by mutableStateOf<List<ChatAttachmentDraft>>(emptyList())
            var showingUpdates by mutableStateOf(false)
            var sendToMissingSession by mutableStateOf(false)
            var roomSendStatus: Int? = null
            var missingSendStatus: Int? = null
            var updateState by mutableStateOf(
                AppReleaseUpdateUiState(
                    installedBuild = installedAppBuild,
                    phase = AppReleasePhase.Available(
                        AppReleaseAvailability(
                            versionName = "0.7.13",
                            versionCode = installedAppBuild.versionCode + 1L,
                            channel = AppReleaseChannel.GOOGLE_PLAY,
                            summary = "스토어 안내 검증",
                            releaseNotes = persistentListOf("답장 입력창 외곽 포커스 유지"),
                            checkedAtEpochMs = 1_765_000_000_000L,
                        ),
                    ),
                    alertsEnabled = prefs.state.value.appUpdateAlertsEnabled,
                ),
            )

            composeRule.setContent {
                AgentFlowTheme(darkTheme = true) {
                    Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                        if (showingUpdates) {
                            AppReleaseUpdateScreen(
                                state = updateState,
                                onCheckForUpdates = {},
                                onToggleReleaseNotes = { updateState = AppReleaseUpdateReducer.toggleReleaseNotes(updateState) },
                                onOpenGuideSheet = { updateState = AppReleaseUpdateReducer.openGuideSheet(updateState) },
                                onCloseGuideSheet = { updateState = AppReleaseUpdateReducer.closeGuideSheet(updateState) },
                                onToggleDefer = {
                                    val (next, deferred) = AppReleaseUpdateReducer.toggleDeferCurrentVersion(updateState)
                                    updateState = next
                                    if (deferred) showingUpdates = false
                                },
                                onToggleAlerts = {
                                    val nextAlerts = !updateState.alertsEnabled
                                    prefs.setAppUpdateAlerts(nextAlerts)
                                    updateState = AppReleaseUpdateReducer.setAlertsEnabled(updateState, nextAlerts)
                                },
                                onBack = { showingUpdates = false },
                            )
                        } else {
                            Column(modifier = Modifier.fillMaxSize()) {
                                if (updateState.shouldShowHomeNotice) {
                                    AppUpdateHomeNoticeBanner(
                                        versionName = updateState.availableRelease!!.versionName,
                                        onOpenUpdates = { showingUpdates = true },
                                        modifier = Modifier.padding(AgentFlowSpacing.s4u),
                                    )
                                }
                                UnifiedChatComposer(
                                    value = draft,
                                    placeholder = "답장을 입력하세요",
                                    canSend = draft.isNotBlank(),
                                    isSending = false,
                                    onEdit = { draft = it },
                                    onSend = {
                                        if (!sendToMissingSession) {
                                            val resp = runBlocking {
                                                api.sendRoomMessage(
                                                    roomId = targetRoomId,
                                                    request = SendRoomMessageRequestDto(
                                                        clientMessageId = "msg-1047-e2e",
                                                        roomSendScope = roomSendScope,
                                                        content = draft,
                                                    ),
                                                    binding = endpoint.binding,
                                                )
                                            }
                                            roomSendStatus = resp.code()
                                            if (resp.isSuccessful) {
                                                draft = ""
                                            }
                                        } else {
                                            val resp = runBlocking {
                                                api.sendSessionMessage(
                                                    sessionId = "nonexistent-session-1047",
                                                    request = SendMessageRequestDto(
                                                        input = SendMessageInputDto(text = draft),
                                                    ),
                                                )
                                            }
                                            missingSendStatus = resp.code()
                                            if (resp.isSuccessful) {
                                                draft = ""
                                            }
                                        }
                                    },
                                    onOpenPlus = {},
                                    attachments = attachments,
                                )
                            }
                        }
                    }
                }
            }

            composeRule.onNodeWithContentDescription("보내기").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            assertEquals(200, roomSendStatus)
            assertEquals("", draft)

            composeRule.onNodeWithTag("app-update-home-notice").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithText("현재 ${BuildConfig.VERSION_NAME}").assertIsDisplayed()
            composeRule.onNodeWithTag("app-update-alert-toggle").performClick()
            composeRule.waitForIdle()
            assertFalse(DevicePrefs(context).state.value.appUpdateAlertsEnabled)
            composeRule.onNodeWithTag("app-update-alert-toggle").performClick()
            composeRule.waitForIdle()
            assertTrue(DevicePrefs(context).state.value.appUpdateAlertsEnabled)
            composeRule.onNodeWithTag("app-update-later-button").performClick()
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("app-update-home-notice").assertCountEquals(0)

            val reReadResp = runBlocking { api.getRoomMessagesPage(roomId = targetRoomId) }
            assertTrue("GET /api/bots/rooms/$targetRoomId/messages failed: HTTP ${reReadResp.code()}", reReadResp.isSuccessful)
            val reReadItems = reReadResp.body()?.items.orEmpty() + reReadResp.body()?.messages.orEmpty()
            assertTrue(
                "Expected persisted reply '$replyContent' on re-entry (found=${reReadItems.map { it.content }})",
                reReadItems.any { it.content == replyContent },
            )

            sendToMissingSession = true
            draft = "실패 시 유지할 초안\n둘째 줄"
            attachments = listOf(
                ChatAttachmentDraft(
                    id = "att-http-1",
                    name = "note.txt",
                    mimeType = "text/plain",
                    dataBase64 = "aGk=",
                    sizeBytes = 2L,
                ),
            )
            composeRule.waitForIdle()
            composeRule.onNodeWithContentDescription("보내기").assertIsDisplayed().performClick()
            composeRule.waitForIdle()

            assertNotNull(missingSendStatus)
            assertTrue("Expected 4xx on missing session (actual=$missingSendStatus)", missingSendStatus!! in 400..499)
            assertEquals("실패 시 유지할 초안\n둘째 줄", draft)
            composeRule.onNodeWithText("note.txt").assertIsDisplayed()

            val mode = if (liveBaseUrl != null) "live_af_desk_server" else "mock_wire"
            println("REAL_SERVER_HTTP_JOURNEY mode=$mode baseUrl=$baseUrl roomId=$targetRoomId serverVersion=$remoteServerVersion appVersion=${installedAppBuild.versionName} roomSendStatus=$roomSendStatus reReadCount=${reReadItems.size} missingSessionStatus=$missingSendStatus draftPreserved=true")
        } finally {
            mockServer?.shutdown()
        }
    }
}
