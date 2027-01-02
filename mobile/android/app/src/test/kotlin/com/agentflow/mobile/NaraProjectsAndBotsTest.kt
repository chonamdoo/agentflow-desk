package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalCursorBlinkEnabled
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EmptyProjectOutcome
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.RoomMemberDetail
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.components.tabTopBarMinHeight
import com.agentflow.mobile.ui.screens.BotCatalogScreen
import com.agentflow.mobile.ui.screens.ConversationFilter
import com.agentflow.mobile.ui.screens.CreateRoomSheet
import com.agentflow.mobile.ui.screens.GENERAL_PROJECT_CHAT_REDIRECT_NOTICE
import com.agentflow.mobile.ui.screens.ProjectAddFormContent
import com.agentflow.mobile.ui.screens.ProjectDrawer
import com.agentflow.mobile.ui.screens.ProjectListFilter
import com.agentflow.mobile.ui.screens.ProjectTab
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.ui.screens.TranscriptSearchScreen
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.ui.screens.projectWorkspaceSessions
import com.agentflow.mobile.ui.screens.resolveProjectTabAccess
import com.agentflow.mobile.viewmodel.BotCatalogUiState
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import kotlin.math.abs
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class NaraProjectsAndBotsTest {
    @get:Rule
    val compose = createComposeRule()

    private val host = HostProfile(
        id = "host-1",
        displayName = "desk.tail9f.ts.net",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        scope = MobileScope.MOBILE_STANDARD.wire,
        isActive = true,
        pairedAtEpochMs = 100L,
    )

    private fun approvalFor(runId: String, title: String) = BotApprovalItem(
        approvalId = "ap-$runId",
        botId = "bot-1",
        botDisplayName = "작업 봇",
        runId = runId,
        actionId = "act-$runId",
        descriptor = ActionDescriptor(
            toolName = "shell",
            actionClass = ActionClass.DESTRUCTIVE,
            target = title,
            payloadSha256 = "sha",
            policyEpoch = 1,
            reversible = false,
            tainted = false,
        ),
        botProseNote = "",
        createdAtEpochMs = 200L,
        expiresAtEpochMs = 999_999L,
    )

    @Test
    fun priorityGroupingSeparatesNeedsYouAndRunningSearchesApprovalTitleAndExcludesClosedOrInfo() {
        val projects = listOf(
            RegisteredProject(
                projectId = "p1",
                name = "운동 기록 앱",
                sessions = listOf(
                    ProjectSessionSummary("s-need-noti", "p1", "결제 버그 수정", "running", updatedAtEpochMs = 500L),
                    ProjectSessionSummary("s-need-approval", "p1", "배포 스크립트", "idle", afRun = "run-9", updatedAtEpochMs = 400L),
                    ProjectSessionSummary("s-closed", "p1", "닫힌 질문", "idle", updatedAtEpochMs = 300L),
                    ProjectSessionSummary("s-info", "p1", "단순 알림", "idle", updatedAtEpochMs = 250L),
                    ProjectSessionSummary("s-run", "p1", "테스트 실행 중", "running", updatedAtEpochMs = 200L),
                    ProjectSessionSummary("s-idle", "p1", "일반 대화", "completed", updatedAtEpochMs = 100L),
                ).toImmutableList(),
            ),
        )
        val notifications = listOf(
            NotificationEntry("n1", "스키마 변경 승인", "확인 필요", 600L, isOpen = true, isError = false, cardState = CardState.NEEDS_YOU, sessionId = "s-need-noti"),
            NotificationEntry("n2", "끝난 요청", "확인 필요", 550L, isOpen = false, isError = false, cardState = CardState.NEEDS_YOU, sessionId = "s-closed"),
            NotificationEntry("n3", "완료 알림", "알림", 700L, isOpen = true, isError = false, cardState = CardState.IDLE, sessionId = "s-info"),
        )
        val approvals = listOf(approvalFor("run-9", "프로덕션 반영"))

        val projected = projectWorkspaceSessions(
            projects = projects,
            notifications = notifications,
            approvals = approvals,
            query = "",
            conversationFilter = ConversationFilter.ALL,
            projectFilter = ProjectListFilter.ALL,
            pins = emptySet(),
            lastReadEpochMs = 100L,
        )

        assertEquals(6, projected.counts.all)
        assertEquals(2, projected.counts.waiting)
        assertEquals(2, projected.counts.running)
        assertEquals(2, projected.counts.unread)
        assertEquals(listOf("s-need-noti", "s-need-approval"), projected.needsYou.map { it.session.sessionId })
        assertEquals("스키마 변경 승인", projected.needsYou[0].requestTitle)
        assertEquals("프로덕션 반영", projected.needsYou[1].requestTitle)
        assertEquals(listOf("s-run"), projected.running.map { it.session.sessionId })
        assertFalse(projected.needsYou.any { it.session.sessionId == "s-closed" || it.session.sessionId == "s-info" })

        val searchedNoti = projectWorkspaceSessions(
            projects = projects,
            notifications = notifications,
            approvals = approvals,
            query = "스키마",
            conversationFilter = ConversationFilter.ALL,
            projectFilter = ProjectListFilter.ALL,
            pins = emptySet(),
            lastReadEpochMs = 100L,
        )
        assertEquals(listOf("s-need-noti"), searchedNoti.needsYou.map { it.session.sessionId })
        assertTrue(searchedNoti.running.isEmpty())

        val searchedApproval = projectWorkspaceSessions(
            projects = projects,
            notifications = notifications,
            approvals = approvals,
            query = "프로덕션 반영",
            conversationFilter = ConversationFilter.ALL,
            projectFilter = ProjectListFilter.ALL,
            pins = emptySet(),
            lastReadEpochMs = 100L,
        )
        assertEquals(listOf("s-need-approval"), searchedApproval.needsYou.map { it.session.sessionId })
    }

    @Test
    fun workspaceHeaderCapsulesExpansionCollapseAndDrawerTagWorkAcrossRealFlow() {
        val sessions = (1..7).map { idx ->
            ProjectSessionSummary(
                sessionId = "need-$idx",
                projectId = "p1",
                title = "승인 대화 $idx",
                status = "waiting",
                updatedAtEpochMs = idx.toLong(),
            )
        }
        val snapshot = DeskSnapshot(
            serverVersion = "1",
            generatedAt = "",
            estop = EstopState(false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
            projects = listOf(RegisteredProject("p1", "정산 앱", sessions = sessions.toImmutableList())),
        )
        val workspace = WorkspaceViewModel(StubWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        val opened = mutableListOf<Pair<String, String>>()
        val drawers = mutableListOf<ProjectDrawer>()
        var searchClicks = 0
        val searchQueries = mutableListOf<String>()
        var selected by mutableStateOf<String?>(null)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspaceScreen(
                    host = host,
                    snapshot = snapshot,
                    splitProjects = false,
                    selected = selected,
                    onSelectProject = { selected = it },
                    online = true,
                    scope = host.scope,
                    workspace = workspace,
                    onRefresh = {},
                    onSearch = { searchClicks++ },
                    onSearchWithQuery = { searchQueries += it },
                    onRequest = {},
                    onSession = { id, name -> opened += id to name },
                    onEvidence = {},
                    onModels = { Result.success(emptyList()) },
                    onBack = {},
                    onOpenDrawer = { drawers += it },
                    onAllWork = {},
                    lastReadEpochMs = 0L,
                )
            }
        }

        compose.onNodeWithTag("project-drawer-button").assertIsDisplayed().performClick()
        compose.runOnIdle { assertEquals(listOf(ProjectDrawer.MENU), drawers) }
        compose.onAllNodesWithText("전체 대화 검색").assertCountEquals(0)
        compose.onNodeWithContentDescription("프로젝트 검색").assertIsDisplayed()
        compose.onNodeWithTag("project-header-add-button").assertIsDisplayed()
        compose.onNodeWithText("확인 필요").assertIsDisplayed()
        compose.onNodeWithTag("project-group-needs-you-toggle").assertIsDisplayed()
        compose.onNodeWithText("2개 더 보기").performClick()
        compose.onNodeWithText("접기").assertIsDisplayed()
        compose.onNodeWithTag("priority-need-need-7").performClick()
        compose.runOnIdle { assertEquals(listOf("need-7" to "정산 앱"), opened) }

        compose.onNodeWithTag("project-header-search-input").performImeAction()
        compose.runOnIdle {
            assertTrue(searchQueries.isEmpty())
        }
        compose.onNodeWithTag("project-header-search-input").performTextInput("승인 대화 3")
        compose.onNodeWithText("전체 대화에서 '승인 대화 3' 찾기").assertIsDisplayed().performClick()
        compose.runOnIdle {
            assertEquals(listOf("승인 대화 3"), searchQueries)
        }
        compose.onNodeWithTag("project-header-search-input").performImeAction()
        compose.runOnIdle {
            assertEquals(listOf("승인 대화 3", "승인 대화 3"), searchQueries)
        }
        compose.onNodeWithText("확인 필요").assertIsDisplayed()
        compose.onNodeWithTag("project-group-needs-you-toggle").assertDoesNotExist()

        compose.onNodeWithTag("project-p1").performClick()
        compose.onNodeWithContentDescription("프로젝트 목록").assertIsDisplayed()
        compose.onNodeWithContentDescription("뒤로").assertDoesNotExist()
        compose.onNodeWithContentDescription("프로젝트 도구").performClick()
        compose.onNodeWithText("전체 대화 검색").assertIsDisplayed()
        compose.onNodeWithText("전체 작업 · PR").assertIsDisplayed()
    }

    @Test
    fun lostConnectionShowsOneGreyHeaderLineEvenInSplitView() {
        val snapshot = DeskSnapshot(
            serverVersion = "1",
            generatedAt = "2026-12-26T00:00:00Z",
            estop = EstopState(false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
            projects = listOf(RegisteredProject("p1", "정산 앱")),
        )
        val workspace = WorkspaceViewModel(StubWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        var isReconnecting by mutableStateOf(true)
        var split by mutableStateOf(true)
        var retries = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspaceScreen(
                    host = host,
                    snapshot = snapshot,
                    splitProjects = split,
                    selected = "p1",
                    onSelectProject = {},
                    online = false,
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
                    lastReadEpochMs = 0L,
                    isReconnecting = isReconnecting,
                    onRetryConnection = { retries++ },
                )
            }
        }
        compose.onAllNodesWithTag("host-connection-line").assertCountEquals(1)
        compose.onNodeWithText("desk.tail9f.ts.net에 다시 연결하는 중").assertExists()
        compose.onNodeWithText("연결 오류").assertDoesNotExist()
        compose.onNodeWithText("다시 연결").assertDoesNotExist()

        compose.runOnIdle {
            isReconnecting = false
            split = false
        }
        compose.onAllNodesWithTag("host-connection-line").assertCountEquals(1)
        compose.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()
        compose.onNodeWithText("까지 받음", substring = true).assertIsDisplayed()
        compose.onNodeWithText("다시 연결").performClick()
        compose.runOnIdle { assertEquals(1, retries) }
    }

    @Test
    fun projectVisionSheetKeepsPrimarySaveButtonVisibleWithLongContent() {
        val longVision = (1..30).joinToString("\n") { "긴 비전 문장 $it: 프로젝트 목표와 기준을 기록합니다." }
        val snapshot = DeskSnapshot(
            serverVersion = "1",
            generatedAt = "",
            estop = EstopState(false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
            projects = listOf(RegisteredProject("p1", "정산 앱")),
        )
        val workspace = WorkspaceViewModel(StubWorkspace(longVision), DevicePrefs(RuntimeEnvironment.getApplication()))
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                WorkspaceScreen(
                    host = host,
                    snapshot = snapshot,
                    splitProjects = false,
                    selected = "p1",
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
                    lastReadEpochMs = 0L,
                )
            }
        }
        compose.onNodeWithTag("project-manage-toggle").performClick()
        compose.onNodeWithText("프로젝트 비전").performClick()
        compose.waitForIdle()
        val bounds = compose.onNode(hasText("저장") and hasClickAction()).assertIsDisplayed().getUnclippedBoundsInRoot()
        val height = bounds.bottom - bounds.top
        assertTrue("Expected save button >= 44.dp tall, got $height", height >= 44.dp)
    }

    @Test
    fun botFacesResolvePresetsAndFallbackHashLikeMac() {
        assertEquals(4, BotIdentity.resolvePreset("preset:4", "bot-1role"))
        for (i in 0..15) {
            assertEquals(i, BotIdentity.resolvePreset("preset:$i", "bot-1role"))
        }
        assertEquals(2, BotIdentity.resolvePreset("preset:16", "bot-1role"))
        val fallback = BotIdentity.resolvePreset(null, "bot-alpha")
        assertEquals(fallback, BotIdentity.resolvePreset("img:../etc/passwd.png", "bot-alpha"))
        assertEquals(fallback, BotIdentity.resolvePreset("preset:not-a-number", "bot-alpha"))
        assertEquals(fallback, BotIdentity.resolvePreset("  ", "bot-alpha"))
        assertEquals(5, fallback)
        assertEquals(8, BotIdentity.resolvePreset("preset:+8", "bot-alpha"))
        assertEquals(8, BotIdentity.resolvePreset("preset:08", "bot-alpha"))
        val identity = BotIdentity.of("preset:6")
        assertEquals(6, BotIdentity(identity.silhouette, identity.hue).preset)
        assertEquals("preset:4", BotIdentity.resolveSeed(" preset:4 ", "bot-alpha"))
        assertEquals("bot-alpha", BotIdentity.resolveSeed("img:custom.png", "bot-alpha"))
        assertEquals("bot-alpha", BotIdentity.resolveSeed(null, "bot-alpha"))
    }

    @Test
    fun botCatalogShowsRoleWithoutDuplicateStateTextAndDisablesActionsDuringEstop() {
        val bot = BotSummary(
            botId = "b1",
            slug = "helper",
            displayName = "정산 도우미",
            role = "finance",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                BotCatalogScreen(
                    state = BotCatalogUiState(errorMessage = "네트워크 오류"),
                    installedBots = persistentListOf(bot),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = true,
                    hostMode = HostMode.NORMAL,
                    onSelectCategory = {},
                    onRetry = {},
                    onOpenBot = {},
                    onBack = {},
                )
            }
        }

        compose.onNodeWithTag("nara-part-head").assertIsDisplayed()
        compose.onNodeWithText("정산 봇").assertIsDisplayed()
        compose.onAllNodesWithText(CardState.IDLE.labelKo).assertCountEquals(1)
        compose.onNode(
            SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, BotCharacterState.ESTOPPED.labelKo),
            useUnmergedTree = true,
        ).assertExists()
        compose.onNodeWithText("전체 봇 멈춤이 켜져 있습니다").assertIsDisplayed()
        compose.onNodeWithText("이 봇 멈추기").assertDoesNotExist()
        compose.onNodeWithText("삭제").assertDoesNotExist()
        compose.onNodeWithText("다시 시도").assertIsDisplayed()
    }

    @Test
    fun roomThreadDeduplicatesHeaderAndKeepsSubmitButtonTallWithTwelveBots() {
        val bots = (1..12).map { i ->
            BotSummary("b$i", "bot-$i", "협업 봇 $i", "worker", CardState.IDLE, BotCharacterState.IDLE, AgentHueSlot.SLOT_1, 1)
        }.toImmutableList()
        val room = RoomSummary(
            roomId = "r1",
            name = "영상 편집 방",
            mode = "pipeline",
            memberCount = 12,
            turnSeq = 1,
            maxHops = 4,
            chainStatus = "running",
            turnOwner = "b1",
            memberDetails = listOf(RoomMemberDetail(botId = "b1", state = "estopped"), RoomMemberDetail(botId = "b12", state = "paused")),
            members = bots.map { it.botId },
        )
        var stopped by mutableStateOf(false)
        var thread by mutableStateOf(RoomThreadUiState(roomId = "r1", room = room))
        var request = 0L
        var delayed = false
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                RoomThreadScreen(
                    state = thread,
                    installedBots = bots.dropLast(1).toImmutableList(),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = stopped,
                    hostMode = HostMode.NORMAL,
                    nowMs = 1_000L,
                    onEditInput = {},
                    onInsertMention = {},
                    onSendMessage = {},
                    onRetryDelivery = {},
                    onDiscardDelivery = {},
                    onEditMembers = { open ->
                        thread = if (open) {
                            val started = RoomThreadReducer.startMemberRead(thread, ++request)
                            if (delayed) started else RoomThreadReducer.finishMemberRead(started, request, thread.room)
                        } else {
                            thread.copy(memberRead = null)
                        }
                    },
                    onUpdateRoom = { edit ->
                        assertEquals(thread.memberRead?.request, edit.request)
                        assertEquals(thread.room!!.roomId, edit.source.roomId)
                        assertEquals(thread.room!!.turnSeq, edit.source.turnSeq)
                        assertEquals(thread.room!!.members, edit.source.members)
                        assertEquals(null, edit.botIds)
                        thread = RoomThreadReducer.updateStarted(thread)
                    },
                    onStopRoom = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }

        for (state in listOf(BotCharacterState.ESTOPPED, BotCharacterState.PAUSED)) {
            compose.onNode(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, state.labelKo), useUnmergedTree = true)
                .assertExists()
        }
        compose.onAllNodesWithText("영상 편집 방").assertCountEquals(1)
        compose.onNodeWithContentDescription("멤버 편집").performClick()
        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
        compose.onNodeWithText("그룹 멤버 편집").assertIsDisplayed()
        compose.onNode(
            SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, BotCharacterState.ESTOPPED.labelKo)
                and hasAnyAncestor(hasTestTag("nara-part-sheet")),
            useUnmergedTree = true,
        ).assertExists()
        val submit = compose.onNode(hasText("변경 사항 저장") and hasClickAction())
        compose.runOnIdle { stopped = true }
        submit.assertIsNotEnabled()
        compose.runOnIdle { stopped = false }
        val bounds = submit.assertIsEnabled().assertIsDisplayed().getUnclippedBoundsInRoot()
        val height = bounds.bottom - bounds.top
        assertTrue("Expected submit button >= 44.dp tall, got $height", height >= 44.dp)
        val draft = compose.onNode(hasSetTextAction() and hasAnyAncestor(hasTestTag("nara-part-sheet")))
        draft.performTextReplacement("이름 초안")
        val changed = room.copy(members = room.members.dropLast(1), memberCount = 11)
        compose.runOnIdle { thread = RoomThreadReducer.loaded(thread, changed) }
        submit.assertIsNotEnabled()
        compose.onNodeWithText("이름 초안").assertIsDisplayed()
        compose.onNodeWithText("편집 중 그룹 대화가 바뀌었어요").assertIsDisplayed()
        compose.runOnIdle { thread = RoomThreadReducer.loaded(thread, room) }
        submit.assertIsNotEnabled()
        compose.onNodeWithContentDescription("닫기").performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithContentDescription("멤버 편집").performClick()
        draft.performTextReplacement("이름 초안")
        submit.assertIsDisplayed().assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle { assertTrue(thread.isUpdating) }
        val updated = room.copy(name = "다른 이름", turnSeq = 2, members = room.members + "cron-13", memberCount = 13)
        compose.runOnIdle {
            thread = RoomThreadReducer.updateFailed(thread, "다른 기기에서 먼저 변경했어요", conflictingTurnSeq = room.turnSeq)
            thread = RoomThreadReducer.loadFailed(thread, "다시 확인해 주세요")
            thread = RoomThreadReducer.editInput(thread, "전송 전 초안")
        }
        compose.runOnIdle { assertEquals("다른 기기에서 먼저 변경했어요", thread.memberSaveError) }
        compose.onNodeWithText("그룹 대화를 저장하지 못했어요").assertExists().assertIsDisplayed()
        compose.onNodeWithText("이름 초안").assertIsDisplayed()
        submit.assertIsNotEnabled()
        fun reopen() {
            compose.onNodeWithContentDescription("닫기").assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
            compose.onNodeWithTag("nara-part-sheet").assertDoesNotExist()
            compose.onNodeWithContentDescription("멤버 편집").performSemanticsAction(SemanticsActions.OnClick)
        }
        delayed = true
        reopen()
        compose.onNodeWithText("최신 멤버를 확인하고 있어요.").assertIsDisplayed()
        val previous = request
        compose.runOnIdle {
            thread = RoomThreadReducer.loaded(thread, updated)
            thread = RoomThreadReducer.stopSucceeded(thread, room)
        }
        submit.assertDoesNotExist()
        compose.runOnIdle { thread = RoomThreadReducer.finishMemberRead(thread, request, null) }
        compose.onNodeWithText("멤버를 불러오지 못했어요.").assertIsDisplayed()
        val retry = compose.onNode(hasText("다시 시도") and hasClickAction() and hasAnyAncestor(hasTestTag("nara-part-sheet")))
        val retryBox = retry.assertIsEnabled().assertIsDisplayed().getUnclippedBoundsInRoot()
        val panel = compose.onNodeWithTag("nara-part-sheet").getUnclippedBoundsInRoot()
        assertTrue("retry $retryBox, panel $panel", retryBox.right <= panel.right && retryBox.left >= panel.left)
        assertTrue("retry $retryBox", retryBox.right - retryBox.left >= 48.dp && retryBox.bottom - retryBox.top >= 48.dp)
        retry.performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle {
            assertTrue("retry $retryBox, panel $panel, request $request after $previous", request > previous)
            thread = RoomThreadReducer.finishMemberRead(thread, previous, room)
        }
        submit.assertDoesNotExist()
        compose.runOnIdle {
            thread = RoomThreadReducer.finishMemberRead(thread, request, updated)
            assertEquals(updated, thread.memberRead?.source)
        }
        delayed = false
        compose.onNodeWithText("참여 봇 선택 (13명 선택됨 · 최소 2명)").assertExists()
        compose.onNode(hasText("cron-13") and hasAnyAncestor(hasTestTag("nara-part-sheet"))).assertExists()
        draft.performTextReplacement("이름 초안")
        submit.assertIsDisplayed().assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle { assertTrue(thread.isUpdating) }
        reopen()
        draft.assertIsDisplayed().performTextReplacement("새 창 초안")
        compose.onNodeWithText("새 창 초안").assertIsDisplayed()
        val saved = updated.copy(name = "이름 초안", turnSeq = 3)
        compose.runOnIdle { thread = RoomThreadReducer.updateSucceeded(thread, saved) }
        compose.onNodeWithText("새 창 초안").assertIsDisplayed()
        submit.assertIsNotEnabled()
        reopen()
        draft.performTextReplacement("새 창 초안")
        submit.assertIsDisplayed().assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle { assertTrue(thread.isUpdating) }
        draft.performTextReplacement("저장 뒤 추가한 내용")
        val next = saved.copy(name = "새 창 초안", turnSeq = 4)
        compose.runOnIdle { thread = RoomThreadReducer.updateSucceeded(thread, next) }
        compose.onNodeWithText("저장 뒤 추가한 내용").assertIsDisplayed()
        submit.assertIsNotEnabled()
        reopen()
        draft.performTextReplacement("저장 뒤 추가한 내용")
        submit.assertIsDisplayed().assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle {
            assertTrue(thread.isUpdating)
            stopped = true
            thread = RoomThreadReducer.updateSucceeded(thread, next.copy(name = "저장 뒤 추가한 내용", turnSeq = 5))
        }
        compose.onNodeWithTag("nara-part-sheet").assertDoesNotExist()
    }

    @Test
    fun createRoomSheetPreservesDraftShowsReconnectAndDisablesSubmitWhenAuthExpires() {
        val initialBots = listOf(
            BotSummary("b1", "bot-1", "작성 봇", "worker", CardState.IDLE, BotCharacterState.IDLE, AgentHueSlot.SLOT_1, 1),
            BotSummary("b2", "bot-2", "검토 봇", "worker", CardState.IDLE, BotCharacterState.IDLE, AgentHueSlot.SLOT_3, 1),
        ).toImmutableList()
        var bots by mutableStateOf(initialBots)
        var halted by mutableStateOf(false)
        var showSheet by mutableStateOf(true)
        var authExpired by mutableStateOf(false)
        var reconnectClicks = 0
        var createClicks = 0
        val controller = NaraSheetController()

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller) {
                    if (showSheet) {
                        CreateRoomSheet(
                            installedBots = bots,
                            isCreating = false,
                            allowEdit = true,
                            estopActive = halted,
                            onDismiss = { showSheet = false },
                            onCreate = { _, _, _ -> createClicks++ },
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

        compose.onNode(hasSetTextAction()).performTextInput("주간 릴리스 검토")
        val submit = compose.onNode(hasText("그룹 대화 만들기") and hasClickAction())
        submit.assertIsEnabled()
        compose.runOnIdle { halted = true }
        submit.assertIsNotEnabled()
        compose.onNodeWithText("주간 릴리스 검토").assertIsDisplayed()
        compose.runOnIdle { halted = false }
        submit.assertIsEnabled()
        compose.onNodeWithText("참여 봇 선택 (2명 선택됨 · 최소 2명)").assertIsDisplayed()
        compose.onNodeWithTag("nara-reconnection-note").assertDoesNotExist()
        compose.runOnIdle { bots = initialBots.take(1).toImmutableList() }
        compose.onNodeWithText("참여 봇 선택 (1명 선택됨 · 최소 2명)").assertExists()
        submit.assertIsNotEnabled()
        compose.runOnIdle { bots = initialBots }
        submit.assertIsEnabled()

        compose.runOnIdle {
            authExpired = true
            bots = emptyList<BotSummary>().toImmutableList()
        }
        compose.waitForIdle()

        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
        compose.onNodeWithTag("nara-reconnection-note").assertIsDisplayed()
        compose.onNodeWithText("주간 릴리스 검토").assertIsDisplayed()
        compose.onNodeWithText("참여 봇 선택 (2명 선택됨 · 최소 2명)").assertIsDisplayed()
        compose.onNode(hasText("그룹 대화 만들기") and hasClickAction()).assertIsNotEnabled()
        assertEquals(0, createClicks)

        compose.onNodeWithText("다시 연결").assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals(1, reconnectClicks)
        compose.onNodeWithTag("nara-part-sheet").assertDoesNotExist()

        compose.runOnIdle {
            authExpired = false
            bots = initialBots
        }
        compose.waitForIdle()
        compose.onNodeWithTag("nara-part-sheet").assertDoesNotExist()
    }

    @Test
    fun projectAddSheetPreservesDraftShowsReconnectAndHidesSubmitWhenAuthExpires() {
        val snapshot = DeskSnapshot(
            serverVersion = "1",
            generatedAt = "",
            estop = EstopState(false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
            projects = emptyList(),
        )
        val workspace = WorkspaceViewModel(StubWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        var authExpired by mutableStateOf(false)
        var online by mutableStateOf(true)
        var reconnectClicks = 0
        val visibilityEvents = mutableListOf<Boolean>()
        val controller = NaraSheetController()

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller) {
                    WorkspaceScreen(
                        host = host,
                        snapshot = snapshot,
                        splitProjects = false,
                        selected = null,
                        onSelectProject = {},
                        online = online,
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
                        lastReadEpochMs = 0L,
                        authExpired = authExpired,
                        onReconnect = { reconnectClicks++ },
                        onFormVisibilityChange = { visibilityEvents += it },
                    )
                }
            }
        }

        compose.onNodeWithTag("project-header-add-button").performClick()
        compose.waitForIdle()
        assertEquals(true, visibilityEvents.lastOrNull())

        compose.onNodeWithTag("empty-project-name-input").performTextInput("내 앱")
        compose.onNodeWithTag("local-project-path-input").performTextInput("/tmp/my-app")
        compose.onNodeWithTag("local-project-submit").assertIsEnabled()

        compose.runOnIdle {
            authExpired = true
            online = false
        }
        compose.waitForIdle()

        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
        compose.onNodeWithTag("nara-reconnection-note").assertIsDisplayed()
        compose.onNodeWithText("내 앱").assertIsDisplayed()
        compose.onNodeWithText("/tmp/my-app").assertIsDisplayed()
        compose.onNodeWithTag("local-project-submit").assertIsNotEnabled()

        compose.onNodeWithText("다시 연결").assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals(1, reconnectClicks)
        assertEquals(false, visibilityEvents.lastOrNull())
        compose.onNodeWithTag("nara-part-sheet").assertDoesNotExist()
    }

    @Test
    fun editingEmptyProjectNameClearsConflictWithoutShowingStaleErrorBanner() {
        val snapshot = DeskSnapshot(
            serverVersion = "1",
            generatedAt = "",
            estop = EstopState(false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
            projects = emptyList(),
        )
        val workspace = WorkspaceViewModel(StubWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        var selected by mutableStateOf<String?>(null)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspaceScreen(
                    host = host,
                    snapshot = snapshot,
                    splitProjects = false,
                    selected = selected,
                    onSelectProject = { selected = it },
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
                    onCreateEmptyProject = { _, _ ->
                        Result.success(
                            EmptyProjectOutcome.AlreadyExists(
                                message = "같은 이름의 폴더가 이미 있어요",
                                snapshotChecked = true,
                            ),
                        )
                    },
                    lastReadEpochMs = 0L,
                )
            }
        }

        compose.onNodeWithTag("project-header-add-button").performClick()
        compose.onNodeWithTag("local-project-path-input")
            .performSemanticsAction(SemanticsActions.SetText) { it(AnnotatedString("/tmp/existing")) }
        compose.onNodeWithTag("local-project-submit").assertIsEnabled()
        compose.onNodeWithTag("empty-project-submit").assertIsNotEnabled()

        compose.onNodeWithTag("empty-project-name-input")
            .performSemanticsAction(SemanticsActions.SetText) { it(AnnotatedString("dup")) }
        compose.onNodeWithTag("empty-project-submit")
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        compose.onNodeWithText("같은 이름의 폴더가 있어요").assertIsDisplayed()
        compose.onNodeWithText("이미 있는 프로젝트예요").assertDoesNotExist()
        compose.onNodeWithText("같은 이름의 폴더가 이미 있어요").assertIsDisplayed()
        compose.onNodeWithText("프로젝트를 추가하지 못했어요").assertDoesNotExist()

        compose.onNodeWithTag("empty-project-name-input")
            .performSemanticsAction(SemanticsActions.SetText) { it(AnnotatedString("dup-2")) }
        compose.waitForIdle()
        compose.onNodeWithText("같은 이름의 폴더가 있어요").assertDoesNotExist()
        compose.onNodeWithText("이미 있는 프로젝트예요").assertDoesNotExist()
        compose.onNodeWithText("같은 이름의 폴더가 이미 있어요").assertDoesNotExist()
        compose.onNodeWithText("프로젝트를 추가하지 못했어요").assertDoesNotExist()
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
    fun captureEmptyProjectSheetScreenshotsWhenRequested() {
        val dirPath = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val outDir = File(dirPath).apply { mkdirs() }
        var darkTheme by mutableStateOf(false)
        var conflict by mutableStateOf<EmptyProjectOutcome.AlreadyExists?>(null)
        var hostView: View? = null
        compose.setContent {
            CompositionLocalProvider(LocalCursorBlinkEnabled provides false) {
                AgentFlowTheme(darkTheme = darkTheme) {
                    val tokens = AgentFlowTokens.colors
                    hostView = LocalView.current.rootView
                    Surface(color = tokens.s1, modifier = Modifier.fillMaxWidth()) {
                        Column(
                            modifier = Modifier.padding(AgentFlowSpacing.s4u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                        ) {
                            Text(
                                text = "프로젝트 추가",
                                style = MaterialTheme.typography.titleMedium,
                                color = tokens.fg,
                            )
                            ProjectAddFormContent(
                                input = if (conflict != null) "demo" else "",
                                onInputChange = {},
                                path = "",
                                onPathChange = {},
                                writable = true,
                                busy = false,
                                busyEmptyProject = false,
                                validLocalPath = false,
                                error = null,
                                emptyProjectConflict = conflict,
                                onCreateEmptyProject = {},
                                onOpenExistingProject = {},
                                onAddLocalProject = {},
                            )
                            TextButton(onClick = {}, modifier = Modifier.fillMaxWidth()) {
                                Text("취소")
                            }
                        }
                    }
                }
            }
        }
        fun savePng(fileName: String) {
            compose.waitForIdle()
            val view = checkNotNull(hostView)
            val width = view.width.takeIf { it > 0 } ?: view.measuredWidth
            val height = view.height.takeIf { it > 0 } ?: view.measuredHeight
            if (width <= 0 || height <= 0) return
            val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            compose.runOnUiThread { view.draw(Canvas(bitmap)) }
            FileOutputStream(File(outDir, fileName)).use { stream ->
                bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream)
            }
        }
        val sampleConflict = EmptyProjectOutcome.AlreadyExists(
            message = "같은 이름의 폴더가 이미 있어 새로 만들지 않았어요. 목록에 \"demo\" (/sample/AgentFlow/demo) 프로젝트가 있어요.",
            existingProjectId = "p-demo",
            existingProjectName = "demo",
            existingProjectPath = "/sample/AgentFlow/demo",
            snapshotChecked = true,
        )
        savePng("empty-project-sheet-light-320.png")
        compose.runOnIdle { darkTheme = true }
        savePng("empty-project-sheet-dark-320.png")
        compose.runOnIdle {
            darkTheme = false
            conflict = sampleConflict
        }
        savePng("empty-project-sheet-conflict-light-320.png")
        compose.runOnIdle { darkTheme = true }
        savePng("empty-project-sheet-conflict-dark-320.png")
    }

    @Test
    fun projectListTopBarMatchesSharedTabHeightAndStartsAtTop() {
        val snapshot = DeskSnapshot(
            serverVersion = "1",
            generatedAt = "2026-12-10T00:00:00Z",
            estop = EstopState(false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
            projects = listOf(RegisteredProject("p1", "정산 앱", sessions = persistentListOf())),
        )
        val workspace = WorkspaceViewModel(StubWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspaceScreen(
                    host = host,
                    snapshot = snapshot,
                    splitProjects = false,
                    selected = null,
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
                    lastReadEpochMs = 0L,
                )
            }
        }
        compose.waitForIdle()
        val topBar = compose.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
        compose.onNodeWithTag("project-header-search-input").assertIsDisplayed()
        compose.onNodeWithTag("project-header-add-button").assertIsDisplayed()
        assertTrue(abs(topBar.top.value) <= 0.5f)
        assertTrue(abs((topBar.bottom - topBar.top).value - 48f) <= 0.5f)
    }

    @Test
    fun transcriptSearchScreenInitializesWithInitialQueryAndSearches() {
        val sessions = listOf(
            ProjectSessionSummary("s1", "p1", "승인 대화 1", "waiting", updatedAtEpochMs = 1L),
            ProjectSessionSummary("s3", "p1", "승인 대화 3", "waiting", updatedAtEpochMs = 3L),
        )
        val projects = listOf(RegisteredProject("p1", "정산 앱", sessions = sessions.toImmutableList()))
        val recordedQueries = mutableListOf<String>()
        val workspace = WorkspaceViewModel(
            StubWorkspace(onSearch = { recordedQueries += it }),
            DevicePrefs(RuntimeEnvironment.getApplication()),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                TranscriptSearchScreen(
                    host = host,
                    projects = projects,
                    workspace = workspace,
                    onBack = {},
                    onSession = { _, _ -> },
                    initialQuery = "승인 대화 3",
                )
            }
        }
        compose.onNodeWithTag("mobile-search-input").assertTextEquals("승인 대화 3")
        compose.onNode(hasText("승인 대화 3") and !hasSetTextAction()).assertIsDisplayed()
        compose.onAllNodesWithText("승인 대화 1").assertCountEquals(0)
        compose.waitUntil(timeoutMillis = 2_000L) { "승인 대화 3" in recordedQueries }
        assertEquals(listOf("승인 대화 3"), recordedQueries)
    }

    @Test
    fun generalProjectHidesCodingTabsAndRecordsAndRedirectsWithSingleNotice() {
        val (redirectedTasks, tasksNotice) = resolveProjectTabAccess(ProjectMode.GENERAL, ProjectTab.TASKS)
        assertEquals(ProjectTab.OVERVIEW, redirectedTasks)
        assertEquals(GENERAL_PROJECT_CHAT_REDIRECT_NOTICE, tasksNotice)

        val (redirectedRecords, recordsNotice) = resolveProjectTabAccess(ProjectMode.GENERAL, ProjectTab.RECORDS)
        assertEquals(ProjectTab.OVERVIEW, redirectedRecords)
        assertEquals(GENERAL_PROJECT_CHAT_REDIRECT_NOTICE, recordsNotice)

        val (redirectedGit, gitNotice) = resolveProjectTabAccess(ProjectMode.GENERAL, ProjectTab.GIT)
        assertEquals(ProjectTab.OVERVIEW, redirectedGit)
        assertEquals(GENERAL_PROJECT_CHAT_REDIRECT_NOTICE, gitNotice)

        val (codingRecords, codingNotice) = resolveProjectTabAccess(ProjectMode.CODING, ProjectTab.RECORDS)
        assertEquals(ProjectTab.RECORDS, codingRecords)
        assertEquals(null, codingNotice)

        val generalProject = RegisteredProject(
            projectId = "p-gen",
            name = "원고",
            path = "/Users/dev/AgentFlow/notes",
            projectMode = ProjectMode.GENERAL,
        )
        val snapshot = DeskSnapshot(
            serverVersion = "1.0.0",
            generatedAt = "2026-12-28T00:00:00Z",
            estop = EstopState(active = false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
            projects = listOf(generalProject),
            projectModesAvailable = true,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspaceScreen(
                    host = host,
                    snapshot = snapshot,
                    splitProjects = false,
                    selected = generalProject.projectId,
                    onSelectProject = {},
                    online = true,
                    scope = "mobile:owner",
                    workspace = WorkspaceViewModel(StubWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication())),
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
                    initialTab = ProjectTab.RECORDS,
                )
            }
        }
        compose.waitForIdle()
        compose.onNodeWithTag("general-project-redirect-notice").assertIsDisplayed()
        compose.onAllNodesWithText(GENERAL_PROJECT_CHAT_REDIRECT_NOTICE).assertCountEquals(1)
        compose.onAllNodesWithText("이슈 · PR").assertCountEquals(0)
        compose.onAllNodesWithText("열린 이슈").assertCountEquals(0)
        compose.onAllNodesWithText("열린 PR").assertCountEquals(0)
        compose.onNodeWithTag("project-manage-toggle").performClick()
        compose.onAllNodesWithText("Git · 터미널").assertCountEquals(0)
        compose.onAllNodesWithText("연결").assertCountEquals(0)
    }

    @Test
    fun projectAddFormShowsGeneralModeOnlyWhenCapabilityAvailable() {
        var createdMode: ProjectMode? = null
        var projectModesAvailable by mutableStateOf(true)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column {
                    ProjectAddFormContent(
                        input = "원고",
                        onInputChange = {},
                        path = "",
                        onPathChange = {},
                        writable = true,
                        busy = false,
                        busyEmptyProject = false,
                        validLocalPath = false,
                        error = null,
                        emptyProjectConflict = null,
                        onCreateEmptyProject = {},
                        onOpenExistingProject = null,
                        onAddLocalProject = {},
                        projectModesAvailable = projectModesAvailable,
                        onCreateEmptyProjectWithMode = { _, mode -> createdMode = mode },
                    )
                }
            }
        }
        compose.onNodeWithTag("empty-project-mode-section").assertIsDisplayed()
        compose.onNodeWithTag("empty-project-mode-general").performClick()
        compose.onNodeWithTag("empty-project-submit").performClick()
        assertEquals(ProjectMode.GENERAL, createdMode)

        compose.runOnIdle { projectModesAvailable = false }
        compose.onAllNodesWithTag("empty-project-mode-section").assertCountEquals(0)
    }

    private class StubWorkspace(
        private val visionText: String = "",
        private val onSearch: (String) -> Unit = {},
    ) : Workspace {
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
            Result.success(ProjectRecord.Note(""))
        override suspend fun catalog(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.CatalogTool>())
        override suspend fun installs(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.InstalledTool>())
        override suspend fun connectors(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.ConnectorHealthSummary>())
        override suspend fun tickets(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.ChannelTicket>())
        override suspend fun flowRuns(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.WorkflowRunSummary>())
        override suspend fun flows(host: HostProfile, bot: String) = Result.success(emptyList<com.agentflow.mobile.domain.repository.BotFlow>())
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> {
            onSearch(query)
            return Result.success(WorkspacePage(emptyList(), null))
        }
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success(visionText)
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> = Result.success("ok")
    }
}
