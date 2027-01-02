package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.api.WorkspaceApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.RoomEditConflict
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.BotCatalogScreen
import com.agentflow.mobile.ui.screens.CreateRoomSheet
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.ui.screens.TranscriptSearchScreen
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.BotCatalogUiState
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class NaraProjectsAndBotsServerTest : WiringServerCase() {
    @Test
    fun realServerSnapshotDrivesPriorityGroupSearchFiltersLastReadAndRoomSheet() {
        val workDir = File(root, "work")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"nara-proj-3567","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Nara session 3567"}""",
        ).text("sessionId")
        val controlSessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Control session 3567"}""",
        ).text("sessionId")
        val (alphaId, betaId) = seedEditAndReviewBots()

        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val (ownerHost, ownerRepo) = workspaceFor(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val createdRoom = runBlocking {
            device.rooms.createRoom(
                name = "영상 편집 방",
                botIds = listOf(alphaId, betaId),
                mode = "pipeline",
                maxHops = 4,
                coordinatorBotId = null,
                starterPrompt = null,
            ).getOrThrow()
        }
        val baseSnapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val owningProject = baseSnapshot.projects.firstOrNull { project ->
            project.projectId == projectId &&
                project.sessions.any { it.sessionId == sessionId } &&
                project.sessions.any { it.sessionId == controlSessionId }
        } ?: baseSnapshot.projects.firstOrNull { project ->
            project.sessions.any { it.sessionId == sessionId } &&
                project.sessions.any { it.sessionId == controlSessionId }
        }
        assertNotNull(owningProject)
        assertTrue(baseSnapshot.bots.any { it.botId == alphaId })
        assertTrue(baseSnapshot.bots.any { it.botId == betaId })
        assertEquals("영상 편집 방", createdRoom.name)

        val nowMs = System.currentTimeMillis()
        val snapshot = baseSnapshot.copy(
            notifications = baseSnapshot.notifications + NotificationEntry(
                id = "live-need-3567",
                title = "실서버 승인 요청",
                kindTag = "확인 필요",
                createdAtEpochMs = nowMs,
                isOpen = true,
                isError = false,
                cardState = CardState.NEEDS_YOU,
                sessionId = sessionId,
            ),
        )

        val workspaceVm = WorkspaceViewModel(ownerRepo, DevicePrefs(RuntimeEnvironment.getApplication()))
        var selectedProject by mutableStateOf<String?>(null)
        var lastReadEpochMs by mutableLongStateOf(0L)
        val roomVm = RoomThreadViewModel(device.rooms)
        var screenMode by mutableStateOf("projects")
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                when (screenMode) {
                    "projects" -> WorkspaceScreen(
                        host = ownerHost,
                        snapshot = snapshot,
                        splitProjects = false,
                        selected = selectedProject,
                        onSelectProject = { selectedProject = it },
                        online = true,
                        scope = ownerHost.scope,
                        workspace = workspaceVm,
                        onRefresh = {},
                        onSearch = {},
                        onRequest = {},
                        onSession = { _, _ -> },
                        onEvidence = {},
                        onModels = { Result.success(emptyList()) },
                        onBack = {},
                        onOpenDrawer = {},
                        onAllWork = {},
                        lastReadEpochMs = lastReadEpochMs,
                    )
                    "search" -> TranscriptSearchScreen(
                        host = ownerHost,
                        projects = snapshot.projects,
                        workspace = workspaceVm,
                        onBack = {},
                        onSession = { _, _ -> },
                        notifications = snapshot.notifications,
                        approvals = snapshot.approvals,
                        lastReadEpochMs = lastReadEpochMs,
                        nowMs = nowMs,
                    )
                    else -> RoomThreadScreen(
                        state = roomVm.state.collectAsState().value,
                        installedBots = snapshot.bots.toImmutableList(),
                        scope = device.host.scope,
                        estopActive = snapshot.estop.active,
                        hostMode = HostMode.NORMAL,
                        nowMs = nowMs,
                        onEditInput = {},
                        onInsertMention = {},
                        onSendMessage = {},
                        onRetryDelivery = {},
                        onDiscardDelivery = {},
                        onEditMembers = roomVm::editMembers,
                        onUpdateRoom = roomVm::updateRoom,
                        onStopRoom = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }

        compose.onNodeWithTag("project-drawer-button").assertIsDisplayed()
        compose.onNodeWithTag("project-group-needs-you").assertIsDisplayed()
        compose.onNodeWithTag("priority-need-$sessionId").assertIsDisplayed()
        compose.onNodeWithTag("priority-need-$controlSessionId").assertDoesNotExist()
        compose.onNodeWithText("실서버 승인 요청", substring = true).assertIsDisplayed()
        listOf("capsules", "all", "running", "waiting", "unread").forEach { suffix ->
            compose.onNodeWithTag("project-filter-$suffix").assertDoesNotExist()
        }
        compose.onNodeWithTag("project-${checkNotNull(owningProject).projectId}").performClick()
        compose.onAllNodesWithText(owningProject.name).assertCountEquals(1)
        compose.onNodeWithContentDescription("프로젝트 목록").assertIsDisplayed()
        compose.onNodeWithContentDescription("뒤로").assertDoesNotExist()

        compose.runOnIdle { screenMode = "search" }
        compose.onNodeWithTag("mobile-search-bar").assertIsDisplayed()
        compose.onNodeWithTag("mobile-search-filter-dot", useUnmergedTree = true).assertDoesNotExist()
        compose.onNodeWithText("Nara session 3567").assertIsDisplayed()
        compose.onNodeWithText("Control session 3567").assertIsDisplayed()

        selectSearchFilter("답 기다림", expectResetVisible = true)
        compose.onNodeWithTag("mobile-search-filter-dot", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithText("Nara session 3567").assertIsDisplayed()
        compose.onAllNodesWithText("Control session 3567").assertCountEquals(0)

        selectSearchFilter("안 읽음", expectResetVisible = true)
        compose.onNodeWithTag("mobile-search-filter-dot", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithText("Nara session 3567").assertIsDisplayed()
        compose.onAllNodesWithText("Control session 3567").assertCountEquals(0)

        compose.runOnIdle { lastReadEpochMs = nowMs + 10_000L }
        compose.onNodeWithText("검색 결과가 없습니다").assertIsDisplayed()
        compose.onAllNodesWithText("Nara session 3567").assertCountEquals(0)
        compose.onAllNodesWithText("Control session 3567").assertCountEquals(0)

        selectSearchFilter("초기화", expectResetVisible = false)
        compose.onNodeWithTag("mobile-search-filter-dot", useUnmergedTree = true).assertDoesNotExist()
        compose.onNodeWithText("Nara session 3567").assertIsDisplayed()
        compose.onNodeWithText("Control session 3567").assertIsDisplayed()

        compose.runOnIdle { roomVm.openRoom(createdRoom.roomId) }
        await { roomVm.state.value.room?.roomId == createdRoom.roomId && !roomVm.state.value.isLoading }
        compose.runOnIdle { screenMode = "room" }
        compose.onAllNodesWithText("영상 편집 방").assertCountEquals(1)
        compose.onNodeWithContentDescription("멤버 편집").performClick()
        await { roomVm.state.value.memberRead?.source != null }
        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
        val submitBounds = compose.onNode(hasText("변경 사항 저장") and hasClickAction()).assertIsDisplayed().getUnclippedBoundsInRoot()
        val submitHeight = submitBounds.bottom - submitBounds.top
        assertTrue("Expected submit button >= 44.dp tall, got $submitHeight", submitHeight >= 44.dp)
        val draft = compose.onNode(hasSetTextAction() and hasAnyAncestor(hasTestTag("nara-part-sheet")))
        val save = compose.onNode(hasText("변경 사항 저장") and hasClickAction())
        draft.performTextReplacement("내 기기의 초안")
        save.assertIsEnabled()
        call("POST", "/api/bots", """{"botId":"bot-gamma","slug":"bot-gamma","displayName":"추가한 봇","role":"ops","agentHarness":"claude"}""")
        val other = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val refreshed = runBlocking {
            other.rooms.updateRoom(
                roomId = createdRoom.roomId,
                name = "공동 작업",
                botIds = listOf(alphaId, betaId, "bot-gamma"),
                turnSeq = createdRoom.turnSeq,
            ).getOrThrow()
        }
        assertTrue(refreshed.turnSeq > createdRoom.turnSeq)
        val conflict = runBlocking {
            device.rooms.updateRoom(
                roomId = createdRoom.roomId,
                name = "내 기기의 초안",
                botIds = createdRoom.members,
                turnSeq = createdRoom.turnSeq,
            ).exceptionOrNull()
        }
        assertTrue("Expected version conflict, got $conflict", conflict is RoomEditConflict)
        compose.runOnIdle { roomVm.refresh() }
        await { roomVm.state.value.room?.turnSeq == refreshed.turnSeq }
        compose.onNodeWithText("내 기기의 초안").assertIsDisplayed()
        compose.onNodeWithText("편집 중 그룹 대화가 바뀌었어요").assertIsDisplayed()
        save.assertIsNotEnabled()
        compose.onNodeWithContentDescription("닫기").performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithContentDescription("멤버 편집").performSemanticsAction(SemanticsActions.OnClick)
        await { roomVm.state.value.memberRead?.source != null }
        compose.onNodeWithText("참여 봇 선택 (3명 선택됨 · 최소 2명)").assertExists()
        draft.performTextReplacement("확인 후 저장")
        save.assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
        await { roomVm.state.value.room?.name == "확인 후 저장" }
        compose.onNodeWithTag("nara-part-sheet").assertDoesNotExist()
        val result = runBlocking { other.rooms.getRoom(createdRoom.roomId).getOrThrow() }
        assertEquals(listOf(alphaId, betaId, "bot-gamma"), result.members)
        assertEquals("확인 후 저장", result.name)

        compose.onNodeWithContentDescription("멤버 편집").performClick()
        await { roomVm.state.value.memberRead?.source != null }
        draft.performTextReplacement("저장 직전 초안")
        val submitEdit = requireNotNull(save.assertIsEnabled().fetchSemanticsNode().config[SemanticsActions.OnClick].action)
        val concurrent = compose.runOnIdle {
            val changed = runBlocking {
                other.rooms.updateRoom(
                    roomId = result.roomId,
                    name = "다른 기기에서 수정",
                    botIds = listOf(alphaId, "bot-gamma"),
                    turnSeq = result.turnSeq,
                ).getOrThrow()
            }
            assertTrue(submitEdit())
            changed
        }
        await {
            roomVm.state.value.conflictingTurnSeq == result.turnSeq &&
                roomVm.state.value.room?.turnSeq == concurrent.turnSeq
        }
        compose.onNodeWithText("저장 직전 초안").assertIsDisplayed()
        compose.onNodeWithText("그룹 대화를 저장하지 못했어요").assertIsDisplayed()
        save.assertIsNotEnabled()
        val preserved = runBlocking { other.rooms.getRoom(result.roomId).getOrThrow() }
        assertEquals(concurrent.members, preserved.members)
        assertEquals(concurrent.name, preserved.name)
        compose.runOnIdle { roomVm.resetConnection() }
    }

    @Test
    fun realServerBotCatalogListsInstalledStatusOnlyWithoutPauseAction() {
        val (alphaId, betaId) = seedEditAndReviewBots()
        call("PATCH", "/api/bots/$betaId", """{"state":"paused"}""")
        val device = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val snapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val alphaBot = snapshot.bots.first { it.botId == alphaId }
        val betaBot = snapshot.bots.first { it.botId == betaId }
        assertFalse(alphaBot.isPaused)
        assertEquals(CardState.IDLE, alphaBot.cardState)
        assertTrue(betaBot.isPaused)
        assertEquals(CardState.PAUSED, betaBot.cardState)
        val openedBots = mutableListOf<String>()

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotCatalogScreen(
                    state = BotCatalogUiState(),
                    installedBots = snapshot.bots.toImmutableList(),
                    scope = device.host.scope,
                    estopActive = snapshot.estop.active,
                    hostMode = HostMode.NORMAL,
                    onSelectCategory = {},
                    onRetry = {},
                    onOpenBot = { openedBots.add(it) },
                    onBack = {},
                )
            }
        }

        compose.onNodeWithTag("nara-part-head").assertIsDisplayed()
        compose.onNodeWithText("목록에서는 상태만 표시합니다").assertIsDisplayed()
        compose.onNodeWithText("편집 봇").assertIsDisplayed()
        compose.onNodeWithText("검토 봇").assertIsDisplayed()
        compose.onAllNodesWithText(CardState.IDLE.labelKo).assertCountEquals(1)
        compose.onAllNodesWithText(CardState.PAUSED.labelKo).assertCountEquals(1)
        compose.onAllNodesWithText("설정 열기").assertCountEquals(2)
        compose.onNodeWithText("이 봇 멈추기").assertDoesNotExist()
        compose.onNodeWithText("다시 켜기").assertDoesNotExist()
        compose.onNodeWithText("삭제").assertDoesNotExist()
        compose.onNodeWithText("봇 삭제").assertDoesNotExist()
        compose.onNodeWithText("편집 봇").performClick()
        compose.onNodeWithText("검토 봇").performClick()
        compose.runOnIdle { assertEquals(listOf(alphaId, betaId), openedBots) }
    }

    private fun seedEditAndReviewBots(): Pair<String, String> {
        call("POST", "/api/bots", """{"botId":"bot-alpha","slug":"bot-alpha","displayName":"편집 봇","role":"ops","agentHarness":"claude"}""")
        call("POST", "/api/bots", """{"botId":"bot-beta","slug":"bot-beta","displayName":"검토 봇","role":"ops","agentHarness":"claude"}""")
        return "bot-alpha" to "bot-beta"
    }

    private fun selectSearchFilter(label: String, expectResetVisible: Boolean) {
        compose.onNodeWithTag("mobile-search-filter-button").assertIsDisplayed().performClick()
        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
        compose.onNode(hasAnyAncestor(hasTestTag("nara-part-sheet")) and hasText(label))
            .assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        val resetNode = compose.onNode(hasAnyAncestor(hasTestTag("nara-part-sheet")) and hasText("초기화"))
        if (expectResetVisible) {
            resetNode.assertIsDisplayed()
        } else {
            resetNode.assertDoesNotExist()
        }
        compose.onNode(hasAnyAncestor(hasTestTag("nara-part-sheet")) and hasContentDescription("닫기"))
            .assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        compose.onNodeWithTag("nara-part-sheet").assertDoesNotExist()
    }

    @Test
    fun realServerCreateRoomSheetKeepsDraftAndBlocksSubmitWhenAuthExpires() {
        call("POST", "/api/bots", """{"botId":"bot-draft-a","slug":"bot-draft-a","displayName":"기획 봇","role":"ops","agentHarness":"claude"}""")
        call("POST", "/api/bots", """{"botId":"bot-draft-b","slug":"bot-draft-b","displayName":"개발 봇","role":"ops","agentHarness":"claude"}""")
        val paired = exchange(MobileScope.MOBILE_STANDARD)
        val deviceId = paired.text("sessionId")
        val device = Device(paired.text("sessionToken"), MobileScope.MOBILE_STANDARD.wire)
        val snapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        assertTrue(snapshot.bots.size >= 2)

        var halted by mutableStateOf(false)
        var showSheet by mutableStateOf(true)
        var authExpired by mutableStateOf(false)
        var reconnectClicks = 0
        val controller = NaraSheetController()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller) {
                    if (showSheet) {
                        CreateRoomSheet(
                            installedBots = snapshot.bots.toImmutableList(),
                            isCreating = false,
                            allowEdit = true,
                            estopActive = halted,
                            onDismiss = { showSheet = false },
                            onCreate = { _, _, _ -> error("must not submit while expired") },
                            authExpired = authExpired,
                            onReconnect = {
                                reconnectClicks++
                                showSheet = false
                            },
                        )
                    }
                }
            }
        }

        compose.onNode(hasSetTextAction()).performTextInput("초안 보존 확인")
        val submit = compose.onNode(hasText("그룹 대화 만들기") and hasClickAction())
        submit.assertIsEnabled()
        compose.runOnIdle { halted = true }
        submit.assertIsNotEnabled()
        compose.onNodeWithText("초안 보존 확인").assertIsDisplayed()
        compose.runOnIdle { halted = false }
        submit.assertIsEnabled()
        call("DELETE", "/api/mobile/devices/$deviceId")
        val expiredResult = runBlocking { device.snapshots.fetchSnapshot() }
        assertTrue(expiredResult.isFailure)
        val unauthorized = expiredResult.exceptionOrNull()
        assertNotNull(unauthorized)
        assertTrue(unauthorized.toString().contains("401") || unauthorized is com.agentflow.mobile.domain.repository.UnauthorizedSessionException)
        compose.runOnIdle { authExpired = true }
        compose.waitForIdle()

        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
        compose.onNodeWithTag("nara-reconnection-note").assertIsDisplayed()
        compose.onNodeWithText("초안 보존 확인").assertIsDisplayed()
        compose.onNode(hasText("그룹 대화 만들기") and hasClickAction()).assertIsNotEnabled()

        compose.onNodeWithText("다시 연결").assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals(1, reconnectClicks)
        compose.onNodeWithTag("nara-part-sheet").assertDoesNotExist()
        compose.runOnIdle { authExpired = false }
        compose.waitForIdle()
        compose.onNodeWithTag("nara-part-sheet").assertDoesNotExist()
    }

    @Test
    fun archivedSessionOpensReadOnlyAndUnarchivesDirectlyWhileReadonlyIsBlocked() {
        val workDir = File(root, "work")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"archive-proj-2794","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"보관할 대화 2794"}""",
        ).text("sessionId")
        call("POST", "/api/sessions/$sessionId/archive", "{}")

        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val ownerDevice = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val (ownerHost, ownerRepo) = workspaceFor(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val (readonlyHost, readonlyRepo) = workspaceFor(readonlyToken, MobileScope.MOBILE_READONLY.wire)

        val archivedPage = runBlocking { ownerRepo.archive(ownerHost, projectId, null).getOrThrow() }
        val archivedSummary = archivedPage.records.single { it.sessionId == sessionId }
        assertTrue(archivedSummary.isArchived)
        assertNotNull(archivedSummary.archivedAt)

        val archivedDetail = runBlocking { ownerDevice.sessions.loadSession(sessionId).getOrThrow() }
        assertTrue(archivedDetail.session.isArchived)

        val readonlyResult = runBlocking { readonlyRepo.edit(readonlyHost, WorkspaceEdit.Archive(sessionId, restore = true)) }
        assertTrue(readonlyResult.isFailure)
        val readonlyHttpStatus = OkHttpClient().newCall(
            Request.Builder()
                .url(desks.first().baseUrl.trimEnd('/') + "/api/sessions/$sessionId/unarchive")
                .header("Authorization", "Bearer $readonlyToken")
                .post("{}".toRequestBody("application/json".toMediaType()))
                .build(),
        ).execute().use { it.code }
        assertEquals(403, readonlyHttpStatus)

        val snapshot = runBlocking { ownerDevice.snapshots.fetchSnapshot().getOrThrow() }
        val ownerVm = WorkspaceViewModel(ownerRepo, DevicePrefs(RuntimeEnvironment.getApplication()))
        val readonlyVm = WorkspaceViewModel(readonlyRepo, DevicePrefs(RuntimeEnvironment.getApplication()))
        var mode by mutableStateOf("readonly-archive")
        var selectedProject by mutableStateOf<String?>(projectId)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                when (mode) {
                    "session" -> ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = sessionId,
                            projectName = "archive-proj-2794",
                            session = archivedDetail.session,
                            messages = archivedDetail.messages,
                        ),
                        scope = ownerHost.scope,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                    )
                    "readonly-archive" -> WorkspaceScreen(
                        host = readonlyHost,
                        snapshot = snapshot,
                        splitProjects = false,
                        selected = selectedProject,
                        onSelectProject = { selectedProject = it },
                        online = true,
                        scope = readonlyHost.scope,
                        workspace = readonlyVm,
                        onRefresh = {},
                        onSearch = {},
                        onRequest = {},
                        onSession = { _, _ -> },
                        onEvidence = {},
                        onModels = { Result.success(emptyList()) },
                        onBack = {},
                        onOpenDrawer = {},
                        onAllWork = {},
                        lastReadEpochMs = 0L,
                    )
                    else -> WorkspaceScreen(
                        host = ownerHost,
                        snapshot = snapshot,
                        splitProjects = false,
                        selected = selectedProject,
                        onSelectProject = { selectedProject = it },
                        online = true,
                        scope = ownerHost.scope,
                        workspace = ownerVm,
                        onRefresh = {},
                        onSearch = {},
                        onRequest = {},
                        onSession = { _, _ -> },
                        onEvidence = {},
                        onModels = { Result.success(emptyList()) },
                        onBack = {},
                        onOpenDrawer = {},
                        onAllWork = {},
                        lastReadEpochMs = 0L,
                    )
                }
            }
        }

        compose.onNodeWithTag("project-manage-toggle").performClick()
        compose.onNodeWithText("보관함").performClick()
        await { compose.onAllNodesWithTag("archive-open-$sessionId").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("archive-open-$sessionId").assertIsDisplayed()
        compose.onNodeWithTag("archive-unarchive-$sessionId").assertDoesNotExist()

        compose.runOnIdle { mode = "session" }
        compose.onNodeWithTag("project-session-archived-notice").assertIsDisplayed()
        compose.onNodeWithText("보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요.").assertIsDisplayed()
        compose.onNodeWithText("프로젝트 대화에 메시지 보내기").assertDoesNotExist()

        compose.runOnIdle { mode = "owner-archive" }
        compose.onNodeWithTag("project-manage-toggle").performClick()
        compose.onNodeWithText("보관함").performClick()
        await { compose.onAllNodesWithTag("archive-unarchive-$sessionId").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("archive-open-$sessionId").assertIsDisplayed()
        compose.onNodeWithTag("archive-unarchive-$sessionId").performScrollTo().performClick()
        compose.onNodeWithText("취소").assertDoesNotExist()
        await { compose.onAllNodesWithTag("archive-unarchive-notice").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("archive-unarchive-notice").assertIsDisplayed()
        compose.onAllNodesWithTag("archive-row-$sessionId").assertCountEquals(0)

        val restoredDetail = runBlocking { ownerDevice.sessions.loadSession(sessionId).getOrThrow() }
        assertFalse(restoredDetail.session.isArchived)
        assertNull(restoredDetail.session.archivedAt)
    }

    @Test
    fun realServerExposesProjectModesAndLegacySnapshotHidesGeneralMode() {
        val workDir = File(root, "modes-check").apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"modes-live-proj","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val (ownerHost, ownerRepo) = workspaceFor(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val ownerDevice = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val liveSnapshot = runBlocking { ownerDevice.snapshots.fetchSnapshot().getOrThrow() }
        val liveProject = liveSnapshot.projects.first { it.projectId == projectId }
        assertTrue(liveSnapshot.projectModesAvailable)
        assertEquals(ProjectMode.GENERAL, liveProject.projectMode)
        val legacySnapshot = liveSnapshot.copy(
            projectModesAvailable = false,
            projects = liveSnapshot.projects.map { project ->
                if (project.projectId == projectId) project.copy(projectMode = null) else project
            },
        )
        val vm = WorkspaceViewModel(ownerRepo, DevicePrefs(RuntimeEnvironment.getApplication()))
        var selectedProjectId by mutableStateOf<String?>(projectId)

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost {
                    WorkspaceScreen(
                        host = ownerHost,
                        snapshot = legacySnapshot,
                        splitProjects = false,
                        selected = selectedProjectId,
                        onSelectProject = { selectedProjectId = it },
                        online = true,
                        scope = ownerHost.scope,
                        workspace = vm,
                        onRefresh = {},
                        onSearch = {},
                        onRequest = {},
                        onSession = { _, _ -> },
                        onEvidence = {},
                        onModels = { Result.success(emptyList()) },
                        onBack = {},
                        onOpenDrawer = {},
                        onAllWork = {},
                        onCreateEmptyProjectWithMode = { _, _, _ -> error("unexpected create") },
                        lastReadEpochMs = 0L,
                    )
                }
            }
        }
        compose.waitForIdle()
        compose.onNodeWithText("이슈 · PR").assertIsDisplayed()
        compose.onNodeWithTag("project-manage-toggle").performClick()
        compose.onNodeWithText("Git · 터미널").assertIsDisplayed()
        compose.onAllNodesWithTag("general-project-redirect-notice").assertCountEquals(0)

        compose.runOnIdle { selectedProjectId = null }
        compose.waitForIdle()
        compose.onNodeWithTag("project-header-add-button").assertIsDisplayed().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("empty-project-name-input").assertIsDisplayed()
        compose.onAllNodesWithTag("empty-project-mode-section").assertCountEquals(0)
    }

    private fun workspaceFor(token: String, profileScope: String): Pair<HostProfile, WorkspaceRepository> {
        val host = HostProfile(
            id = "live-2559",
            displayName = "Live Desk",
            baseUrl = desks.first().baseUrl,
            scope = profileScope,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        val hosts = InMemoryHostRepository(listOf(host), token)
        val expiry = SessionExpiry()
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(http, json)
        val repo = WorkspaceRepository(
            profiles = hosts,
            registry = registry,
            api = retrofit.create(WorkspaceApi::class.java),
            sessionExpiry = expiry,
            notes = object : dagger.Lazy<com.agentflow.mobile.data.repository.WorkspaceNotes> {
                override fun get(): com.agentflow.mobile.data.repository.WorkspaceNotes = error("unused")
            },
        )
        return host to repo
    }
}
