package com.agentflow.mobile

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.components.nara.NaraPhoneLock
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSilhouette
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.BotCatalogScreen
import com.agentflow.mobile.ui.screens.ConversationFilter
import com.agentflow.mobile.ui.screens.ProjectListFilter
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.ui.screens.naraBotHueSlot
import com.agentflow.mobile.ui.screens.naraBotSilhouette
import com.agentflow.mobile.ui.screens.projectWorkspaceSessions
import com.agentflow.mobile.ui.screens.resolveProjectNavigationDepth
import com.agentflow.mobile.viewmodel.BotCatalogUiState
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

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
    fun priorityGroupingSeparatesNeedsYouAndRunningAndExcludesClosedOrInfoNotifications() {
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

        val searched = projectWorkspaceSessions(
            projects = projects,
            notifications = notifications,
            approvals = approvals,
            query = "스키마",
            conversationFilter = ConversationFilter.ALL,
            projectFilter = ProjectListFilter.ALL,
            pins = emptySet(),
            lastReadEpochMs = 100L,
        )
        assertEquals(listOf("s-need-noti"), searched.needsYou.map { it.session.sessionId })
        assertTrue(searched.running.isEmpty())
    }

    @Test
    fun fourFilterCapsulesGroupByFiveExpandSearchAndResetFromEmptyState() {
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
                    onSession = { id, name -> opened += id to name },
                    onEvidence = {},
                    onModels = { Result.success(emptyList()) },
                    onBack = {},
                    onOpenDrawer = {},
                    onAllWork = {},
                )
            }
        }

        compose.onNodeWithTag("project-filter-all").assertIsDisplayed()
        compose.onNodeWithTag("project-filter-running").assertIsDisplayed()
        compose.onNodeWithTag("project-filter-waiting").assertIsDisplayed()
        compose.onNodeWithTag("project-filter-unread").assertIsDisplayed()
        compose.onNodeWithText("확인 필요 7").assertIsDisplayed()
        compose.onNodeWithTag("project-group-needs-you-toggle").assertIsDisplayed()
        compose.onNodeWithText("2개 더 보기").performClick()
        compose.onNodeWithText("접기").assertIsDisplayed()
        compose.onNodeWithTag("priority-need-need-7").performClick()
        compose.runOnIdle { assertEquals(listOf("need-7" to "정산 앱"), opened) }

        compose.onNodeWithTag("project-filter-running").performClick()
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("맞는 대화가 없어요."))
        compose.onNodeWithText("맞는 대화가 없어요.").assertIsDisplayed()
        compose.onNodeWithText("전체 보기").performClick()
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("확인 필요 7"))
        compose.onNodeWithText("확인 필요 7").assertIsDisplayed()

        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasSetTextAction())
        compose.onNode(hasSetTextAction()).performTextInput("승인 대화 3")
        compose.onNodeWithText("확인 필요 1").assertIsDisplayed()
    }

    @Test
    fun navigationDepthStaysWithinThreeLevelsAndBotFacesUseOnlyFourNaraSilhouettes() {
        assertEquals(1, resolveProjectNavigationDepth(selectedProjectId = null))
        assertEquals(2, resolveProjectNavigationDepth(selectedProjectId = "p1"))
        assertEquals(3, resolveProjectNavigationDepth(selectedProjectId = "p1", hasSubView = true))
        assertTrue(resolveProjectNavigationDepth("p1", hasSubView = true) <= NaraPhoneLock.MAX_PHONE_DEPTH)

        val allowedSilhouettes = setOf(
            BotSilhouette.CIRCLE,
            BotSilhouette.DROP,
            BotSilhouette.TRI,
            BotSilhouette.CLOUD,
        )
        val allowedHues = setOf(
            AgentHueSlot.SLOT_1,
            AgentHueSlot.SLOT_3,
            AgentHueSlot.SLOT_4,
            AgentHueSlot.SLOT_5,
        )
        val seeds = (0..64).map { "nara-bot-seed-$it" }
        val seenSilhouettes = seeds.map(::naraBotSilhouette).toSet()
        val seenHues = seeds.map(::naraBotHueSlot).toSet()
        assertEquals(allowedSilhouettes, seenSilhouettes)
        assertTrue(allowedHues.containsAll(seenHues))
    }

    @Test
    fun botCatalogShowsUnifiedListWithNaraHeadAndDisablesActionsDuringEstop() {
        val bot = BotSummary(
            botId = "b1",
            slug = "helper",
            displayName = "정산 봇",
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
                    onToggleBotPaused = { _, _ -> },
                    onOpenBot = {},
                    onBack = {},
                )
            }
        }

        compose.onNodeWithTag("nara-part-head").assertIsDisplayed()
        compose.onNodeWithText("전체 봇 멈춤이 켜져 있습니다").assertIsDisplayed()
        compose.onNodeWithText("이 봇 멈추기").assertIsNotEnabled()
        compose.onNodeWithText("삭제").assertIsNotEnabled()
        compose.onNodeWithText("다시 시도").assertIsDisplayed()
    }

    @Test
    fun roomThreadDeduplicatesHeaderTitleAndOpensSingleMemberEditSheet() {
        val bots = persistentListOf(
            BotSummary("b1", "a", "편집 봇", "worker", CardState.IDLE, BotCharacterState.IDLE, AgentHueSlot.SLOT_1, 1),
            BotSummary("b2", "b", "검토 봇", "worker", CardState.IDLE, BotCharacterState.IDLE, AgentHueSlot.SLOT_3, 1),
        )
        val room = RoomSummary(
            roomId = "r1",
            name = "영상 편집 방",
            mode = "pipeline",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 4,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("b1", "b2"),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                RoomThreadScreen(
                    state = RoomThreadUiState(roomId = "r1", room = room),
                    installedBots = bots,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = 1_000L,
                    onEditInput = {},
                    onInsertMention = {},
                    onSendMessage = {},
                    onRetryDelivery = {},
                    onDiscardDelivery = {},
                    onUpdateRoom = { _, _, _ -> },
                    onStopRoom = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }

        compose.onAllNodesWithText("영상 편집 방").assertCountEquals(1)
        compose.onNodeWithContentDescription("멤버 편집").performClick()
        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
        compose.onNodeWithText("그룹 멤버 편집").assertIsDisplayed()
        compose.onNodeWithText("변경 사항 저장").assertIsDisplayed()
    }

    private class StubWorkspace : Workspace {
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
            Result.success(ProjectRecord.Note(""))
        override suspend fun catalog(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.CatalogTool>())
        override suspend fun installs(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.InstalledTool>())
        override suspend fun connectors(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.ConnectorHealthSummary>())
        override suspend fun tickets(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.ChannelTicket>())
        override suspend fun flowRuns(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.WorkflowRunSummary>())
        override suspend fun flows(host: HostProfile, bot: String) = Result.success(emptyList<com.agentflow.mobile.domain.repository.BotFlow>())
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> = Result.success("ok")
    }
}
