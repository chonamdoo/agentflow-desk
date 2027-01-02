package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import com.agentflow.mobile.R
import com.agentflow.mobile.core.designsystem.components.WorkingStage
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.ContextHandoffException
import com.agentflow.mobile.core.model.ContextHandoffRequest
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.SESSION_CONTEXT_HANDOFF_NOTICE_CODE
import com.agentflow.mobile.core.model.SessionAgentsScope
import com.agentflow.mobile.core.model.SessionDetailFetchException
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.data.repository.LoginCallbackRelayModule
import com.agentflow.mobile.data.repository.LoginCallbackRelayPolicy
import com.agentflow.mobile.data.repository.LoginCallbackRelayRepositoryImpl
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.NaraInboxSiftPolicy
import com.agentflow.mobile.ui.screens.NaraStoppedWorkCopy
import com.agentflow.mobile.ui.screens.NotificationsScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.buildRoomProgressWorkingCard
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionOverviewViewModel
import java.io.File
import java.time.Instant
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class NaraChatInboxServerTest : WiringServerCase() {
    @Test
    fun realServerQueueRoundTripMissingSessionAndNotificationsWorkEndToEnd() {
        val workDir = File(root, "work-nara-chat").apply { mkdirs() }.canonicalFile
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"nara-chat-live","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Live chat"}""",
        ).text("sessionId")

        val queuedOne = call(
            "POST",
            "/api/sessions/$sessionId/queue",
            """{"input":{"text":"첫 대기 말"}}""",
        ).getValue("message").jsonObject.text("id")
        val queuedTwo = call(
            "POST",
            "/api/sessions/$sessionId/queue",
            """{"input":{"text":"둘째 대기 말"}}""",
        ).getValue("message").jsonObject.text("id")

        val device = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val loadedBefore = runBlocking { device.sessions.loadSession(sessionId).getOrThrow() }
        assertEquals(listOf(queuedOne, queuedTwo), loadedBefore.queuedMessages.map { it.messageId })
        assertEquals(listOf("첫 대기 말", "둘째 대기 말"), loadedBefore.queuedMessages.map { it.text })
        assertEquals(loadedBefore, runBlocking { device.sessions.loadSession(sessionId).getOrThrow() })
        val snapshotCalls = device.answered.filter { it.endsWith("/api/sessions/$sessionId/snapshot") }
        assertEquals(2, snapshotCalls.size)
        assertEquals("200 /api/sessions/$sessionId/snapshot", snapshotCalls[0])
        assertTrue(
            snapshotCalls[1] in setOf(
                "200 /api/sessions/$sessionId/snapshot",
                "304 /api/sessions/$sessionId/snapshot",
            ),
        )

        val cancelResult = runBlocking { device.sessions.cancelQueuedMessage(sessionId, queuedOne) }
        assertTrue("expected DELETE queue 2xx, got: ${cancelResult.exceptionOrNull()}", cancelResult.isSuccess)
        val loadedAfterCancel = runBlocking { device.sessions.loadSession(sessionId).getOrThrow() }
        assertEquals(listOf(queuedTwo), loadedAfterCancel.queuedMessages.map { it.messageId })

        val sendNowResult = runBlocking { device.sessions.sendQueuedMessageNow(sessionId, queuedTwo) }
        assertTrue("expected send-now 2xx from real server, got: ${sendNowResult.exceptionOrNull()}", sendNowResult.isSuccess)

        val missingResult = runBlocking { device.sessions.loadSession("nonexistent-nara-session") }
        val missingError = missingResult.exceptionOrNull() as? SessionDetailFetchException
        assertEquals(404, missingError?.httpStatus)

        val normalInboxId = "nara-run-failed-1"
        val afInboxId = "af:nara-chat-live:card-1:attach_failed"
        sqlite(
            "INSERT INTO inbox_items(id,kind,status,title,created_at,updated_at,notify) VALUES " +
                "('$normalInboxId','run_failed','open','실행 실패 알림','2026-12-23T01:00:00Z','2026-12-23T01:00:00Z','failure')," +
                "('$afInboxId','attach_failed','open','자동 항목','2026-12-23T00:00:00Z','2026-12-23T00:00:00Z','failure');",
        )

        val snapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val owningProject = snapshot.projects.first { it.projectId == projectId }
        val liveSession = owningProject.sessions.first { it.sessionId == sessionId }
        assertTrue("expected non-empty notifications from real server", snapshot.notifications.isNotEmpty())
        val normalEntry = snapshot.notifications.first { it.id == normalInboxId }
        val afEntry = snapshot.notifications.first { it.id == afInboxId }
        assertEquals("run_failed", normalEntry.rawKind)
        assertEquals("attach_failed", afEntry.rawKind)
        snapshot.notifications.forEach { entry ->
            assertTrue("expected non-blank server rawKind for ${entry.id}", entry.rawKind.isNotBlank())
            assertTrue("rawKind must be server wire token, not Korean label: ${entry.rawKind}", entry.rawKind.all { it.code < 128 })
        }

        val afDismiss = runBlocking { device.snapshots.dismissInboxItems(listOf(afInboxId)) }.getOrThrow()
        assertEquals(0, afDismiss.updated)
        assertEquals(listOf(afInboxId), afDismiss.skippedAfIds)

        val normalDismiss = runBlocking { device.snapshots.dismissInboxItems(listOf(normalInboxId)) }.getOrThrow()
        assertEquals(1, normalDismiss.updated)
        assertTrue(normalDismiss.skippedAfIds.isEmpty())
        assertEquals("dismissed", sqlite("SELECT status FROM inbox_items WHERE id = '$normalInboxId';"))
        val snapshotAfterDismiss = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        assertTrue(snapshotAfterDismiss.notifications.none { it.id == normalInboxId })
        assertTrue(snapshotAfterDismiss.notifications.any { it.id == afInboxId })

        var wentBack = 0
        var retries = 0
        var showSession by mutableStateOf(true)
        var fetchError by mutableStateOf<SessionDetailFetchException?>(null)
        var mediaSessionState by mutableStateOf<ProjectSessionUiState?>(null)
        var inboxWarnEntry by mutableStateOf<NotificationEntry?>(null)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                val activeMedia = mediaSessionState
                val activeWarnNotif = inboxWarnEntry
                if (activeWarnNotif != null) {
                    NotificationsScreen(
                        entries = persistentListOf(activeWarnNotif),
                        connected = true,
                        filter = NotificationFilter.ALL,
                        lastReadEpochMs = 0L,
                        nowMs = System.currentTimeMillis(),
                        onSelectFilter = {},
                        onMarkAllRead = {},
                        routeFor = { null },
                        onOpenRoute = {},
                        onBack = {},
                    )
                } else if (activeMedia != null) {
                    ProjectSessionScreen(
                        state = activeMedia,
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
                } else if (showSession) {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = liveSession.sessionId,
                            projectName = owningProject.name,
                            session = liveSession,
                            errorMessage = fetchError?.message,
                            errorHttpStatus = fetchError?.httpStatus,
                            errorCode = fetchError?.errorCode,
                            queuedMessages = loadedAfterCancel.queuedMessages,
                        ),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = { retries += 1 },
                        onBack = { wentBack += 1 },
                    )
                } else {
                    NotificationsScreen(
                        entries = snapshot.notifications,
                        connected = true,
                        filter = NotificationFilter.ALL,
                        lastReadEpochMs = 0L,
                        nowMs = System.currentTimeMillis(),
                        onSelectFilter = {},
                        onMarkAllRead = {},
                        routeFor = { null },
                        onOpenRoute = {},
                        onBack = {},
                    )
                }
            }
        }
        val app = RuntimeEnvironment.getApplication()
        val disclosure = compose.onNodeWithText(app.getString(R.string.voice_processing_location_android))
        val cancel = compose.onNodeWithText(app.getString(android.R.string.cancel))
        disclosure.assertDoesNotExist()
        compose.onNodeWithTag("composer-voice-trigger").assertIsDisplayed().performClick()
        disclosure.assertIsDisplayed()
        cancel.performClick()
        disclosure.assertDoesNotExist()
        compose.onNodeWithTag("composer-plus-button").performClick()
        compose.onNodeWithTag("composer-voice-processing-location").assertIsDisplayed()
        compose.onNodeWithTag("composer-voice-mic").assertIsDisplayed().assertIsEnabled()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithTag("composer-voice-processing-location").assertDoesNotExist()
        disclosure.assertIsDisplayed()
        compose.onNodeWithText(app.getString(R.string.voice_start)).assertIsDisplayed()
        cancel.performClick()
        disclosure.assertDoesNotExist()
        compose.runOnIdle { fetchError = missingError }
        compose.onNodeWithTag("nara-inaccessible-session-note").assertIsDisplayed()
        compose.onNodeWithText(NaraStoppedWorkCopy.INACCESSIBLE_TITLE).assertIsDisplayed()
        compose.onNodeWithText("다시 확인").performClick()
        assertEquals(1, retries)
        compose.onNodeWithText("목록으로").performClick()
        assertEquals(1, wentBack)

        compose.runOnIdle { showSession = false }
        compose.onNodeWithText("알림함").assertIsDisplayed()

        sqlite(
            "INSERT INTO inbox_items(id,kind,status,title,created_at,updated_at,notify,project_id,session_id) VALUES " +
                "('qa-inbox-approval-1','approval','open','5% 배포 확인','2026-12-23T02:00:00Z','2026-12-23T02:00:00Z','needs_you','$projectId','$sessionId')," +
                "('qa-inbox-pr-1','pr_review','open','PR #482 머지 확인','2026-12-23T02:01:00Z','2026-12-23T02:01:00Z','needs_you','$projectId','$sessionId');",
        )
        val confirmSnapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val confirmIds = confirmSnapshot.boardCards.map { it.id }.toSet()
        assertTrue(confirmIds.contains("inbox:qa-inbox-approval-1"))
        assertTrue(confirmIds.contains("inbox:qa-inbox-pr-1"))
        assertEquals(1, BoardProjection.project(confirmSnapshot.boardCards, BoardFilter.APPROVAL).attention.count { it.id == "inbox:qa-inbox-approval-1" })

        assertTrue(confirmSnapshot.sessionsAgentsAvailable)
        assertTrue(confirmSnapshot.sessionsHandoffAvailable)
        val handoffSessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"agent","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Nara Handoff Chat"}""",
        ).text("sessionId")
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val readonlyDevice = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
        val staleReadonly = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)
        val roAgents = runBlocking {
            readonlyDevice.overview.loadSessionAgents(readonlyDevice.host, handoffSessionId, SessionAgentsScope.ACTIVE).getOrThrow()
        }
        assertEquals(handoffSessionId, roAgents.sessionId)
        val disabledAgentsDevice = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val disabledOverviewVm = SessionOverviewViewModel(disabledAgentsDevice.overview)
        disabledOverviewVm.bindSession(
            host = disabledAgentsDevice.host,
            sessionId = handoffSessionId,
            sessionsAgentsAvailable = false,
        )
        disabledOverviewVm.openAgentsSheet()
        assertTrue(disabledAgentsDevice.answered.none { it.contains("/agents") })

        val handoffDetail = runBlocking { device.sessions.loadSession(handoffSessionId).getOrThrow() }
        val provider = requireNotNull(handoffDetail.session.provider)
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"$provider","model":"model-b","account":"default"},{"provider":"$provider","model":"model-c","account":"default"}]}}""",
        )
        val roServerErr = runBlocking {
            staleReadonly.overview.contextHandoff(
                staleReadonly.host,
                handoffSessionId,
                ContextHandoffRequest(provider = provider, model = "model-b"),
            )
        }.exceptionOrNull() as ContextHandoffException
        assertEquals(403, roServerErr.httpStatus)
        assertTrue(roServerErr.errorCode in setOf("readonly_forbidden", "forbidden"))

        val secretToken = listOf("sk", "ant", "api03", "NaraChatSecretValue1234567890abcdef").joinToString("-")
        val secretErr = runBlocking {
            device.overview.contextHandoff(
                device.host,
                handoffSessionId,
                ContextHandoffRequest(provider = provider, model = "model-b", note = "key=$secretToken"),
            )
        }.exceptionOrNull() as ContextHandoffException
        assertEquals(400, secretErr.httpStatus)
        assertEquals("secret_detected", secretErr.errorCode)

        val firstHop = runBlocking {
            device.overview.contextHandoff(
                device.host,
                handoffSessionId,
                ContextHandoffRequest(provider = provider, model = "model-b", note = "채팅 인계 1"),
            ).getOrThrow()
        }
        val secondHop = runBlocking {
            device.overview.contextHandoff(
                device.host,
                handoffSessionId,
                ContextHandoffRequest(provider = provider, model = "model-c"),
            ).getOrThrow()
        }
        assertEquals(1, firstHop.contextHandoff.seqIndex)
        assertEquals(2, secondHop.contextHandoff.seqIndex)
        assertEquals(3, secondHop.contextHandoff.chain.size)
        val afterHandoffDetail = runBlocking { device.sessions.loadSession(handoffSessionId).getOrThrow() }
        assertTrue(
            afterHandoffDetail.messages.any {
                it.noticeCode == SESSION_CONTEXT_HANDOFF_NOTICE_CODE && it.contextHandoff?.seqIndex == 2
            },
        )
        assertEquals(1, BoardProjection.project(confirmSnapshot.boardCards, BoardFilter.MERGE).attention.count { it.id == "inbox:qa-inbox-pr-1" })

        val b6NowIso = Instant.now().plusSeconds(10).toString()
        val omittedFullText = "이전 그림 용량이 한도를 넘어, 이번 응답은 이전 그림을 빼고 글 기록만 넘겨 새 대화로 이어갑니다. 원래 그림 파일과 대화 기록은 그대로 남아 있습니다."
        val b6RootThreadId = sqlite("SELECT COALESCE(NULLIF(TRIM(root_thread_id), ''), 'root') FROM sessions WHERE id = '$handoffSessionId';").trim()
        sqlite(
            "INSERT INTO threads (session_id, id, created_at) VALUES ('$handoffSessionId', '$b6RootThreadId', '$b6NowIso') ON CONFLICT DO NOTHING; " +
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind) VALUES ('$handoffSessionId', 'turn-b6-media', '$b6RootThreadId', 'completed', '$b6NowIso', '$b6NowIso', 'user'); " +
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES " +
                "('$handoffSessionId', 'err-b6-media', '$b6RootThreadId', 'turn-b6-media', 50, 'error', 'completed', '{\"id\":\"err-b6-media\",\"kind\":\"error\",\"error\":{\"code\":\"inline_media_budget_exceeded\",\"retryable\":false,\"message\":\"inline media limit exceeded\"}}', '$b6NowIso', '$b6NowIso')," +
                "('$handoffSessionId', 'notice-b6-media', '$b6RootThreadId', 'turn-b6-media', 51, 'notice', 'completed', '{\"id\":\"notice-b6-media\",\"kind\":\"notice\",\"code\":\"inline_media_omitted\",\"message\":\"$omittedFullText\"}', '$b6NowIso', '$b6NowIso'); " +
                "UPDATE sessions SET updated_at = '$b6NowIso' WHERE id = '$handoffSessionId';",
        )
        val freshMediaDevice = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val mediaDetail = runBlocking { freshMediaDevice.sessions.loadSession(handoffSessionId).getOrThrow() }
        val budgetError = mediaDetail.messages.single { it.errorCode == "inline_media_budget_exceeded" }
        assertEquals(false, budgetError.errorRetryable)
        val omittedNotice = mediaDetail.messages.single { it.noticeCode == "inline_media_omitted" }
        assertEquals(omittedFullText, omittedNotice.content)

        val wsRegistry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, pairedToken(MobileScope.MOBILE_STANDARD), device.host.id, device.host.pairedAtEpochMs)
        }
        val turnProgress = DeskRealtimeEventParser.parseFrame(
            """{"type":"agent.turn.progress","payload":{"sessionId":"$handoffSessionId","turnId":"turn-1","phase":"waiting_tool","label":"도구 실행 대기 중 · bash"}}""",
        ).single() as DeskRealtimeEvent.AgentTurnProgress
        assertEquals("도구 실행 대기 중 · bash", turnProgress.label)
        val roomProgress = DeskRealtimeEventParser.parseFrame(
            """{"type":"room.progress","payload":{"roomId":"room-1","botId":"bot-1","displayName":"개발 봇","phase":"waiting_tool","label":"도구 승인 대기 · Edit"}}""",
        ).single() as DeskRealtimeEvent.RoomProgressReceived
        assertEquals("도구 승인 대기 · Edit", roomProgress.progress.label)
        val progressCard = buildRoomProgressWorkingCard(
            progress = RoomProgressState(
                roomId = "room-1",
                botId = "bot-1",
                displayName = "개발 봇",
                phase = "waiting_tool",
                label = "도구 승인 대기 · Edit",
            ),
            nowMs = 10_000L,
            startedAtMs = 5_000L,
        )
        assertNotNull(progressCard)
        assertEquals(WorkingStage.WAITING, progressCard.stage)
        assertEquals("도구 승인 대기 · Edit", progressCard.steps.single().label)

        val setupJson = call("GET", "/api/setup/status")
        val serverSetupCompleted = setupJson["setupCompleted"]?.let { it.toString().toBooleanStrictOrNull() }
        val updatesOverview = runBlocking { device.updates.loadOverview(refresh = false).getOrThrow() }
        assertEquals(serverSetupCompleted, updatesOverview.setupCompleted)

        val relayRetrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(wsRegistry)),
            json,
        )
        val disabledRelay = LoginCallbackRelayRepositoryImpl(
            device.hosts,
            wsRegistry,
            LoginCallbackRelayModule.provideLoginCallbackRelayApi(relayRetrofit),
            SessionExpiry(),
            json,
            isDisabled = { true },
        )
        val disabledRelayRes = runBlocking { disabledRelay.relay(device.host, "attempt-1", "http://localhost:1455/cb?code=a") }
        assertTrue(disabledRelayRes.isFailure)
        val badHostRelay = LoginCallbackRelayRepositoryImpl(
            device.hosts,
            wsRegistry,
            LoginCallbackRelayModule.provideLoginCallbackRelayApi(relayRetrofit),
            SessionExpiry(),
            json,
            isDisabled = { false },
        )
        val badHostRes = runBlocking { badHostRelay.relay(device.host, "attempt-1", "https://evil.example/cb?code=a") }
        assertTrue(badHostRes.isFailure)
        assertTrue(LoginCallbackRelayPolicy.isDisabledInEnv("1", null))
        assertEquals(HostMode.UNKNOWN, HostMode.fromWire("unexpected_mode"))

        compose.runOnIdle {
            mediaSessionState = ProjectSessionUiState(
                sessionId = handoffSessionId,
                projectName = owningProject.name,
                session = mediaDetail.session,
                messages = mediaDetail.messages,
            )
            inboxWarnEntry = null
        }
        compose.onNodeWithTag("session-error-inline-media-budget").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("session-notice-inline_media_omitted").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("그림 제외 안내").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText(omittedFullText).performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithText("inline_media_budget_exceeded", substring = true).assertCountEquals(0)
        compose.onAllNodesWithText("inline_media_omitted", substring = true).assertCountEquals(0)

        val warnedNotif = normalEntry.copy(securityWarning = "<b>수신함 경고</b> 명령 확인 필요")
        compose.runOnIdle { inboxWarnEntry = warnedNotif }
        compose.onNodeWithTag("inbox-security-warning-${warnedNotif.id}").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("<b>수신함 경고</b> 명령 확인 필요").performScrollTo().assertIsDisplayed()
        compose.runOnIdle { inboxWarnEntry = normalEntry.copy(securityWarning = null) }
        compose.onAllNodesWithTag("inbox-security-warning-${normalEntry.id}").assertCountEquals(0)
    }
}
