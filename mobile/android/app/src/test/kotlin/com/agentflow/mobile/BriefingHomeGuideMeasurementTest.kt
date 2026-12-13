package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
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

    @Test
    fun homeGuideOpensNonArchivedRecentSessionAndFillsExampleDraftWithoutAutoSend() {
        var dark by mutableStateOf(true)
        var draft by mutableStateOf("")
        var sendCount = 0
        val openedSessions = mutableListOf<Triple<String, String, String>>()
        val projects = listOf(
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
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = dark) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    BriefingScreen(
                        home = loadedHome(),
                        state = BriefingUiState(selectedProjectId = "proj-1", input = draft),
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
            composeRule.waitForIdle()

            val ex1 = composeRule.onNodeWithText("주요 폴더와 처음 읽을 파일을 알려 줘")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            val ex2 = composeRule.onNodeWithText("최근 변경에서 주의할 부분을 짚어 줘")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()

            assertTrue("Examples must sit side-by-side without overlap (isDark=$isDark)", ex1.right.value <= ex2.left.value)
            assertTrue("Example 2 must not clip past 360dp (isDark=$isDark)", ex2.right.value <= 360.5f)
        }

        composeRule.onNodeWithText("로그인 오류 확인").assertIsDisplayed().performClick()
        assertEquals(listOf(Triple("proj-1", "agentflow-desk", "sess-active")), openedSessions)

        composeRule.onNodeWithText("주요 폴더와 처음 읽을 파일을 알려 줘").performClick()
        composeRule.waitForIdle()
        assertEquals("주요 폴더와 처음 읽을 파일을 알려 줘", draft)
        assertEquals(0, sendCount)
    }
}
