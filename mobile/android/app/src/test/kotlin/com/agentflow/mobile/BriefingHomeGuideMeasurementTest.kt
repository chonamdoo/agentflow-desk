package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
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
import com.agentflow.mobile.domain.mvi.RecentSessionFailureKind
import com.agentflow.mobile.ui.screens.BriefingScreen
import kotlinx.collections.immutable.persistentListOf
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
    fun homeGuideIsolatesSelectedProjectChecksTouchTargetsAndFillsBothExamplesWithFocusAndNoSend() {
        var dark by mutableStateOf(true)
        var draft by mutableStateOf("")
        var isSending by mutableStateOf(false)
        var selectedProjectId by mutableStateOf<String?>("proj-1")
        var sendCount = 0
        val openedSessions = mutableListOf<Triple<String, String, String>>()
        val projects = seededProjects()
        val example1 = "주요 폴더와 처음 읽을 파일을 알려 줘"
        val example2 = "최근 변경에서 주의할 부분을 짚어 줘"

        composeRule.setContent {
            AgentFlowTheme(darkTheme = dark) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = loadedHome(),
                        state = BriefingUiState(
                            selectedProjectId = selectedProjectId,
                            input = draft,
                            isSending = isSending,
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
            isSending = false
            selectedProjectId = "proj-1"
            composeRule.waitForIdle()

            composeRule.onAllNodesWithText("보관된 대화").assertCountEquals(0)
            composeRule.onAllNodesWithText("다른 프로젝트 최신 대화").assertCountEquals(0)
            val allConversationsBounds = composeRule.onNodeWithText("전체 대화")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            assertTrue("All conversations width >= 44dp (isDark=$isDark)", (allConversationsBounds.right - allConversationsBounds.left).value >= 44f)
            assertTrue("All conversations height >= 44dp (isDark=$isDark)", (allConversationsBounds.bottom - allConversationsBounds.top).value >= 44f)

            val recentBounds = composeRule.onNodeWithText("로그인 오류 확인")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            assertTrue("Recent row width >= 44dp (isDark=$isDark)", (recentBounds.right - recentBounds.left).value >= 44f)
            assertTrue("Recent row height >= 44dp (isDark=$isDark)", (recentBounds.bottom - recentBounds.top).value >= 44f)

            val ex1 = composeRule.onNodeWithText(example1)
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            val ex2 = composeRule.onNodeWithText(example2)
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            val hintBounds = composeRule.onNodeWithText("누르면 입력창에서 수정할 수 있어요.")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            val pickerBounds = composeRule.onNodeWithTag("home-project-target-picker")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()

            assertTrue("Example 1 width >= 44dp (isDark=$isDark)", (ex1.right - ex1.left).value >= 44f)
            assertTrue("Example 1 height >= 44dp (isDark=$isDark)", (ex1.bottom - ex1.top).value >= 44f)
            assertTrue("Example 2 width >= 44dp (isDark=$isDark)", (ex2.right - ex2.left).value >= 44f)
            assertTrue("Example 2 height >= 44dp (isDark=$isDark)", (ex2.bottom - ex2.top).value >= 44f)
            assertTrue("Examples must sit side-by-side without overlap (isDark=$isDark)", ex1.right.value <= ex2.left.value)
            assertTrue("Example 2 must not clip past 360dp (isDark=$isDark)", ex2.right.value <= 360.5f)
            assertTrue(
                "Helper hint must remain completely above picker bar (hintBottom=${hintBounds.bottom.value}, pickerTop=${pickerBounds.top.value}, isDark=$isDark)",
                hintBounds.bottom.value <= pickerBounds.top.value,
            )
        }

        composeRule.onNodeWithText("로그인 오류 확인").assertIsDisplayed().performClick()
        assertEquals(listOf(Triple("proj-1", "agentflow-desk", "sess-active")), openedSessions)

        composeRule.onNodeWithText(example1).performClick()
        composeRule.waitForIdle()
        assertEquals(example1, draft)
        assertEquals(0, sendCount)
        composeRule.onNode(hasSetTextAction()).assertIsFocused()
        composeRule.onAllNodesWithText(example1).assertCountEquals(1)
        composeRule.onAllNodesWithText(example2).assertCountEquals(0)

        draft = ""
        composeRule.waitForIdle()
        composeRule.onNodeWithText(example2).assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        assertEquals(example2, draft)
        assertEquals(0, sendCount)
        composeRule.onNode(hasSetTextAction()).assertIsFocused()
        composeRule.onAllNodesWithText(example1).assertCountEquals(0)

        draft = "기존 작성 중인 초안"
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText(example1).assertCountEquals(0)
        composeRule.onAllNodesWithText(example2).assertCountEquals(0)
        assertEquals("기존 작성 중인 초안", draft)
        assertEquals(0, sendCount)

        draft = ""
        isSending = true
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText(example1).assertCountEquals(0)
        composeRule.onAllNodesWithText(example2).assertCountEquals(0)
    }

    @Test
    fun homeComposerIntegratesProjectAndPermissionInsideCardAndTopChromeUsesDeviceControl() {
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
                            recentSessionFailures = mapOf("sess-auth-1" to RecentSessionFailureKind.AUTH_EXPIRED),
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
                    )
                }
            }
        }

        val cardBounds = composeRule.onNodeWithTag("unified-composer-card")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        val pickerBounds = composeRule.onNodeWithTag("home-project-target-picker")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        val permBounds = composeRule.onNodeWithTag("home-composer-permission-mode")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()

        assertTrue("Project picker must sit inside composer card", pickerBounds.top.value >= cardBounds.top.value && pickerBounds.bottom.value <= cardBounds.bottom.value)
        assertTrue("Permission control must sit inside composer card", permBounds.top.value >= cardBounds.top.value && permBounds.bottom.value <= cardBounds.bottom.value)
        assertTrue("Picker touch height >= 48dp", (pickerBounds.bottom - pickerBounds.top).value >= 48f)
        assertTrue("Permission touch height >= 48dp", (permBounds.bottom - permBounds.top).value >= 48f)

        composeRule.onNodeWithTag("home-device-button").assertIsDisplayed().performClick()
        assertEquals(1, settingsOpened)
        composeRule.onNodeWithContentDescription("빠른 메뉴 열기").assertIsDisplayed()

        composeRule.onNodeWithText("읽기 전용").assertIsDisplayed()
        composeRule.onNodeWithText("이어서 확인할 일").assertIsDisplayed()
        composeRule.onNodeWithText("로그인 만료로 중단 · 이전 대화 열기").assertIsDisplayed()

        selectedProjectId = "proj-supervised"
        composeRule.waitForIdle()
        composeRule.onNodeWithText("승인 후 수정").assertIsDisplayed()

        selectedProjectId = "proj-auto"
        composeRule.waitForIdle()
        composeRule.onNodeWithText("자동 수정").assertIsDisplayed()

        selectedProjectId = "proj-full"
        composeRule.waitForIdle()
        composeRule.onNodeWithText("전체 허용").assertIsDisplayed()

        selectedProjectId = null
        composeRule.waitForIdle()
        composeRule.onNodeWithText("서버 정책").assertIsDisplayed()

        activeScope = "mobile:readonly"
        composeRule.waitForIdle()
        composeRule.onNodeWithText("읽기 전용").assertIsDisplayed()

        composeRule.onNodeWithTag("home-composer-permission-mode").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("파일 변경 권한").assertIsDisplayed()
        composeRule.onNodeWithText("프로젝트 목록").performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        assertEquals(1, projectsOpened)
    }
}
