package com.agentflow.mobile

import com.agentflow.mobile.domain.repository.RecentProjectMaterial
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Density
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.repository.RecentSessionLogin
import com.agentflow.mobile.ui.components.ActivityDrawerHost
import com.agentflow.mobile.ui.screens.BriefingScreen
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class BriefingHomeGuideMeasurementTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun loadedHome(): HomeUiState =
        HomeUiState(
            activeHost = HostProfile(
                id = "host-1",
                displayName = "Studio Mac",
                baseUrl = "http://127.0.0.1:19129",
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = "mobile:standard",
            ),
            snapshot = DeskSnapshot(
                serverVersion = "0.7.14",
                generatedAt = "2026-12-13T00:00:00Z",
                estop = EstopState(active = false),
                bots = emptyList(),
                approvals = emptyList(),
                rooms = emptyList(),
                boardCards = emptyList(),
                notifications = emptyList(),
                evidence = emptyList(),
                orchestratorSessionId = "sess-orch-1",
            ),
        )

    private fun seededProjects(): List<RegisteredProject> = listOf(
        RegisteredProject(
            projectId = "proj-1",
            name = "agentflow-desk",
            sessions = persistentListOf(
                ProjectSessionSummary(
                    sessionId = "sess-archived",
                    projectId = "proj-1",
                    title = "보관된 대화",
                    status = "archived",
                    updatedAtEpochMs = 2_000L,
                ),
                ProjectSessionSummary(
                    sessionId = "sess-active",
                    projectId = "proj-1",
                    title = "로그인 오류 확인",
                    status = "failed",
                    updatedAtEpochMs = 1_500L,
                ),
            ),
        ),
        RegisteredProject(
            projectId = "proj-2",
            name = "mobile-qa",
            sessions = persistentListOf(
                ProjectSessionSummary(
                    sessionId = "sess-other-project",
                    projectId = "proj-2",
                    title = "다른 프로젝트 최신 대화",
                    status = "idle",
                    updatedAtEpochMs = 5_000L,
                ),
            ),
        ),
    )

    @Test
    fun menuSurvivesRestorationButClosesOnHostChangeOrExpiredAuth() {
        var home by mutableStateOf(loadedHome())
        val restoration = StateRestorationTester(composeRule)
        restoration.setContent {
            AgentFlowTheme(darkTheme = false) {
                ActivityDrawerHost(blocked = false) {
                    BriefingScreen(
                        home = home,
                        state = BriefingUiState(),
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_734_000_000_000L,
                        onEdit = {},
                        onSend = {},
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                    )
                }
            }
        }
        val open = composeRule.onNodeWithContentDescription("빠른 메뉴 열기")
        val close = composeRule.onNodeWithContentDescription("메뉴 닫기")
        open.performClick()
        close.assertIsDisplayed()
        restoration.emulateSavedInstanceStateRestore()
        close.assertIsDisplayed()
        composeRule.runOnIdle { home = home.copy(activeHost = home.activeHost?.copy(id = "host-2")) }
        close.assertDoesNotExist()
        open.performClick()
        close.assertIsDisplayed()
        composeRule.runOnIdle { home = home.copy(authExpired = true) }
        close.assertDoesNotExist()
    }

    @Test
    fun homeGuideIsolatesSelectedProjectChecksTouchTargetsAndFillsBothExamplesWithFocusAndNoSend() {
        var dark by mutableStateOf(true)
        var draft by mutableStateOf("")
        var canReadMaterials by mutableStateOf(false)
        var materialKind = "code"
        var materialReads = 0
        var snapshotTime by mutableStateOf("2026-12-13T00:00:00Z")
        var selectedProjectId by mutableStateOf<String?>("proj-1")
        var sendCount = 0
        val openedSessions = mutableListOf<Triple<String, String, String>>()
        val projects = seededProjects()
        val home = loadedHome()
        val example1 = "첫 문장 써 보기"
        val example2 = "순서 정하기"

        composeRule.setContent {
            val density = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(density.density, if (dark) 1f else 1.5f)) {
                AgentFlowTheme(darkTheme = dark) {
                    BriefingScreen(
                        modifier = Modifier.width(360.dp).height(740.dp),
                        home = home.copy(snapshot = home.snapshot?.copy(projectMaterialsAvailable = canReadMaterials, generatedAt = snapshotTime)),
                        state = BriefingUiState(
                            selectedProjectId = selectedProjectId,
                            input = draft,
                        ),
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_734_000_000_000L,
                        onEdit = { draft = it },
                        onSend = { sendCount += 1 },
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = "mobile:standard",
                        projects = projects,
                        onReadMaterial = { _, id ->
                            materialReads++
                            if (id == "proj-1") RecentProjectMaterial(materialKind, if (materialKind == "notes") "낭독회" else "자료") else null
                        },
                        onOpenProjectSession = { pid, name, sid ->
                            openedSessions.add(Triple(pid, name, sid))
                        },
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            dark = isDark
            draft = ""
            selectedProjectId = "proj-1"
            composeRule.waitForIdle()

            composeRule.onAllNodesWithText("보관된 대화").assertCountEquals(0)
            composeRule.onAllNodesWithText("다른 프로젝트 최신 대화").assertCountEquals(0)
            val recentBounds = composeRule.onNodeWithTag("home-recent-session-row")
                .performScrollTo()
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            assertTrue("Recent row width >= 44dp (isDark=$isDark)", (recentBounds.right - recentBounds.left).value >= 44f)
            assertTrue("Recent row height >= 44dp (isDark=$isDark)", (recentBounds.bottom - recentBounds.top).value >= 44f)

            val rows = listOf(example1, example2, "아이디어 모으기").map {
                composeRule.onNodeWithText(it).getUnclippedBoundsInRoot()
            }
            assertTrue(rows.zipWithNext().all { (a, b) -> a.bottom <= b.top && a.left == b.left })
            for (label in listOf(example1, example2, "아이디어 모으기")) {
                val row = composeRule.onNodeWithText(label).performScrollTo().assertIsDisplayed().getUnclippedBoundsInRoot()
                assertTrue(row.bottom - row.top >= 48.dp && row.right <= 360.5.dp)
            }
            composeRule.onNode(hasSetTextAction()).assertIsDisplayed()
        }

        composeRule.onNodeWithText("로그인 오류 확인").performScrollTo().performClick()
        assertEquals(listOf(Triple("proj-1", "agentflow-desk", "sess-active")), openedSessions)
        composeRule.onNodeWithText(example1).performScrollTo().performClick()
        composeRule.onNode(hasSetTextAction()).assertIsFocused()
        assertEquals("어떤 내용부터 시작하면 좋을지 질문해 주세요.", draft)
        composeRule.onNodeWithText(example2).performScrollTo().performClick()
        composeRule.onNodeWithTag("starter-conflict-cancel").performScrollTo().performClick()
        assertEquals("어떤 내용부터 시작하면 좋을지 질문해 주세요.", draft)
        draft = ""
        composeRule.onNodeWithText(example2).performScrollTo().performClick()
        assertEquals("우선순위를 정할 수 있도록 핵심 기준을 정리해 주세요.", draft)
        assertEquals(0, materialReads)
        val variants = mapOf("document" to "paragraph", "notes" to "check-preparations", "code" to "review-change",
            "data" to "summarize-data", "other" to "neutral-first-line")
        for ((kind, tag) in variants) {
            materialKind = kind
            canReadMaterials = true
            composeRule.onNodeWithTag("home-starter-row-$tag").performScrollTo().assertIsDisplayed()
            if (kind == "document") composeRule.onNodeWithText("제목 제안받기").performScrollTo().assertIsDisplayed()
            if (kind == "notes") composeRule.onNodeWithText("초대 문구 쓰기").performScrollTo().assertIsDisplayed()
            canReadMaterials = false
            composeRule.onNodeWithTag("home-starter-row-neutral-first-line").performScrollTo().assertIsDisplayed()
        }
        assertEquals(variants.size, materialReads)
        materialKind = "code"
        canReadMaterials = true
        composeRule.onNodeWithTag("home-starter-row-review-change").performScrollTo().assertIsDisplayed()
        materialKind = "other"
        snapshotTime = "2026-12-13T00:00:15Z"
        composeRule.onNodeWithTag("home-starter-row-neutral-first-line").performScrollTo().assertIsDisplayed()
        selectedProjectId = "proj-2"
        composeRule.onNodeWithTag("home-starter-row-neutral-first-line").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("변경 내용 검토").assertCountEquals(0)
        selectedProjectId = null
        composeRule.onNodeWithText("프로젝트 이어가기").performScrollTo().performClick()
        composeRule.onNodeWithText("닫기").performClick()
        assertEquals("우선순위를 정할 수 있도록 핵심 기준을 정리해 주세요.", draft)
        assertEquals(0, sendCount)
    }

    @Test
    fun homeGuideInvalidatesPreviousMaterialStarterWhileRefreshingAndDropsSlowStaleRead() {
        var canReadMaterials by mutableStateOf(true)
        var snapshotTime by mutableStateOf("2026-12-13T00:00:00Z")
        var selectedProjectId by mutableStateOf<String?>("proj-1")
        var draft by mutableStateOf("")
        val projects = seededProjects()
        val home = loadedHome()
        val pendingReads = mutableListOf<CompletableDeferred<String?>>()
        val readProjectIds = mutableListOf<String>()
        var cancelledReads = 0

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                BriefingScreen(
                    modifier = Modifier.width(360.dp).height(740.dp),
                    home = home.copy(
                        snapshot = home.snapshot?.copy(
                            projectMaterialsAvailable = canReadMaterials,
                            generatedAt = snapshotTime,
                        ),
                    ),
                    state = BriefingUiState(
                        selectedProjectId = selectedProjectId,
                        input = draft,
                    ),
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = false,
                    nowMs = 1_734_000_000_000L,
                    onEdit = { draft = it },
                    onSend = {},
                    onRetry = {},
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenPairing = {},
                    onOpenApprovals = {},
                    activeScope = "mobile:standard",
                    projects = projects,
                    onReadMaterial = { _, id ->
                        val deferred = CompletableDeferred<String?>()
                        readProjectIds.add(id)
                        pendingReads.add(deferred)
                        try {
                            deferred.await()?.let { RecentProjectMaterial(it, "행사") }
                        } catch (e: CancellationException) {
                            cancelledReads++
                            throw e
                        }
                    },
                )
            }
        }

        composeRule.waitForIdle()
        assertEquals(1, pendingReads.size)
        composeRule.onNodeWithText("자료에 맞는 예시를 불러오는 중").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("변경 내용 검토").assertCountEquals(0)

        pendingReads[0].complete("code")
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-starter-row-review-change").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("자료에 맞는 예시를 불러오는 중").assertCountEquals(0)

        composeRule.onNodeWithTag("project-start-material").assertExists()
        snapshotTime = "2026-12-13T00:00:15Z"
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("project-start-material").assertDoesNotExist()
        assertEquals(2, pendingReads.size)
        composeRule.onAllNodesWithTag("home-starter-row-review-change").assertCountEquals(0)
        composeRule.onAllNodesWithText("변경 내용 검토").assertCountEquals(0)
        composeRule.onNodeWithText("자료에 맞는 예시를 불러오는 중").performScrollTo().assertIsDisplayed()

        snapshotTime = "2026-12-13T00:00:30Z"
        composeRule.waitForIdle()
        assertEquals(3, pendingReads.size)
        assertEquals(1, cancelledReads)
        composeRule.onAllNodesWithText("변경 내용 검토").assertCountEquals(0)
        composeRule.onNodeWithText("자료에 맞는 예시를 불러오는 중").performScrollTo().assertIsDisplayed()

        pendingReads[2].complete("data")
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-starter-row-summarize-data").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("자료에 맞는 예시를 불러오는 중").assertCountEquals(0)

        pendingReads[1].complete("notes")
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-starter-row-summarize-data").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("빠진 준비 확인").assertCountEquals(0)
        composeRule.onAllNodesWithText("변경 내용 검토").assertCountEquals(0)

        snapshotTime = "2026-12-13T00:00:45Z"
        composeRule.waitForIdle()
        assertEquals(4, pendingReads.size)
        composeRule.onAllNodesWithTag("home-starter-row-summarize-data").assertCountEquals(0)
        composeRule.onNodeWithText("자료에 맞는 예시를 불러오는 중").performScrollTo().assertIsDisplayed()

        selectedProjectId = "proj-2"
        composeRule.waitForIdle()
        assertEquals(5, pendingReads.size)
        assertEquals(listOf("proj-1", "proj-1", "proj-1", "proj-1", "proj-2"), readProjectIds)
        assertEquals(2, cancelledReads)
        composeRule.onNodeWithText("자료에 맞는 예시를 불러오는 중").performScrollTo().assertIsDisplayed()

        pendingReads[4].complete("notes")
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-starter-row-check-preparations").performScrollTo().assertIsDisplayed()

        pendingReads[3].complete("code")
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-starter-row-check-preparations").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("변경 내용 검토").assertCountEquals(0)

        composeRule.onNodeWithTag("home-starter-row-check-preparations").performScrollTo().performClick()
        assertEquals("메모를 바탕으로 빠진 준비가 있는지 확인할 점을 정리해 주세요.", draft)

        composeRule.onNodeWithTag("project-start-material").performScrollTo().performClick()
        composeRule.onNodeWithText("미리 볼 내용이 없어요.").assertExists()
        snapshotTime = "2026-12-13T00:00:59Z"
        composeRule.waitForIdle()
        composeRule.onNodeWithText("최근 자료를 확인하고 있어요.").assertExists()
        pendingReads[5].complete("notes")
        composeRule.waitForIdle()
        composeRule.onNodeWithText("미리 볼 내용이 없어요.").assertExists()
        draft = ""
        snapshotTime = "2026-12-13T00:01:00Z"
        composeRule.waitForIdle()
        assertEquals(7, pendingReads.size)
        composeRule.onAllNodesWithTag("home-starter-row-check-preparations").assertCountEquals(0)
        composeRule.onNodeWithText("자료에 맞는 예시를 불러오는 중").performScrollTo().assertIsDisplayed()

        canReadMaterials = false
        composeRule.waitForIdle()
        composeRule.onNodeWithText("최근 자료를 확인하고 있어요.").assertDoesNotExist()
        assertEquals(3, cancelledReads)
        composeRule.onNodeWithTag("home-starter-row-neutral-first-line").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("자료에 맞는 예시를 불러오는 중").assertCountEquals(0)

        pendingReads[6].complete("code")
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-starter-row-neutral-first-line").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("변경 내용 검토").assertCountEquals(0)
    }

    @Test
    fun homeComposerPlacesProjectAndPermissionBelowCardAndTopChromeUsesDeviceControl() {
        assertEquals(24f, DsIcons.Checklist.viewportWidth)
        assertEquals(24f, DsIcons.Device.viewportWidth)

        var selectedProjectId by mutableStateOf<String?>("proj-ro")
        var activeScope by mutableStateOf("mobile:standard")
        var settingsOpened = 0
        var projectsOpened = 0
        val projects = listOf(
            RegisteredProject(
                projectId = "proj-ro",
                name = "agentflow-desk",
                autonomy = "read_only",
                sessions = persistentListOf(
                    ProjectSessionSummary(
                        sessionId = "sess-auth-1",
                        projectId = "proj-ro",
                        title = "로그인 오류 확인",
                        status = "idle",
                        updatedAtEpochMs = 3_000L,
                    ),
                ),
            ),
            RegisteredProject(
                projectId = "proj-supervised",
                name = "atlas-api",
                autonomy = "supervised",
            ),
            RegisteredProject(
                projectId = "proj-auto",
                name = "auto-service",
                autonomy = "auto",
            ),
            RegisteredProject(
                projectId = "proj-full",
                name = "full-service",
                autonomy = "full",
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = loadedHome(),
                        state = BriefingUiState(
                            selectedProjectId = selectedProjectId,
                        ),
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_734_000_000_000L,
                        onEdit = {},
                        onSend = {},
                        onRetry = {},
                        onOpenSettings = { settingsOpened += 1 },
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        onOpenProjects = { projectsOpened += 1 },
                        activeScope = activeScope,
                        projects = projects,
                        onSelectProjectTarget = { selectedProjectId = it },
                        onRecentSessionLogin = { _, _ -> RecentSessionLogin.EXPIRED },
                    )
                }
            }
        }

        val cardBounds = composeRule.onNodeWithTag("composer-container")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        val pickerBounds = composeRule.onNodeWithTag("home-project-target-picker")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        val permBounds = composeRule.onNodeWithTag("home-composer-permission-mode")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()

        assertTrue("Project switcher must sit in the header above the composer", pickerBounds.bottom <= cardBounds.top)
        assertTrue("Permission control must sit below composer card", permBounds.top >= cardBounds.bottom)
        assertTrue("Picker touch height >= 48dp", (pickerBounds.bottom - pickerBounds.top).value >= 48f)
        assertTrue("Permission touch height >= 48dp", (permBounds.bottom - permBounds.top).value >= 48f)

        composeRule.onNodeWithTag("home-status-pill").assertIsDisplayed().performClick()
        assertEquals(1, settingsOpened)
        composeRule.onNodeWithContentDescription("빠른 메뉴 열기").assertIsDisplayed()

        composeRule.onNodeWithContentDescription("읽기 전용").assertIsDisplayed()
        composeRule.onNodeWithText("로그인 만료로 중단 · 이전 대화 열기").performScrollTo().assertIsDisplayed()

        selectedProjectId = "proj-supervised"
        composeRule.waitForIdle()
        composeRule.onNodeWithText("승인 후 실행").assertIsDisplayed()

        selectedProjectId = "proj-auto"
        composeRule.waitForIdle()
        composeRule.onNodeWithText("자동").assertIsDisplayed()

        selectedProjectId = "proj-full"
        composeRule.waitForIdle()
        composeRule.onNodeWithText("전체 허용").assertIsDisplayed()
        composeRule.onNodeWithTag("home-composer-permission-mode").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("묻지 않고 모두 실행해요.").assertIsDisplayed()

        selectedProjectId = null
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-project-target-picker").assertIsDisplayed()
        composeRule.onNodeWithText("서버 정책").assertDoesNotExist()
        composeRule.onNodeWithTag("home-composer-permission-mode").assertDoesNotExist()

        activeScope = "mobile:readonly"
        composeRule.waitForIdle()
        composeRule.onNodeWithContentDescription("읽기 전용").assertIsDisplayed()

        composeRule.onNodeWithTag("home-composer-permission-mode").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("파일 변경 권한").assertIsDisplayed()
        composeRule.onNodeWithText("프로젝트 목록").performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        assertEquals(1, projectsOpened)
    }
}
