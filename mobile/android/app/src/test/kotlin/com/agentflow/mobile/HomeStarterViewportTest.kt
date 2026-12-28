package com.agentflow.mobile

import android.content.res.Configuration
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.shellUiState
import com.agentflow.mobile.ui.ShellScreen
import com.agentflow.mobile.ui.screens.BriefingScreen
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w480dp-h960dp-xhdpi")
class HomeStarterViewportTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun lastStarterCardStaysAboveComposerOnShortPhones() {
        var size by mutableStateOf(360 to 740)
        var recent by mutableStateOf(false)
        val sessions = persistentListOf(ProjectSessionSummary("sess-1", "proj-1", "로그인 오류 확인", "idle", updatedAtEpochMs = 1L))
        val home = HomeUiState(
            activeHost = HostProfile(
                id = "host-1",
                displayName = "Studio Mac",
                baseUrl = "http://127.0.0.1:19129",
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
            ),
            snapshot = DeskSnapshot(
                serverVersion = "1",
                generatedAt = "2026-12-28T00:00:00Z",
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
        composeRule.setContent {
            val (width, height) = size
            val screen = Configuration(LocalConfiguration.current).apply {
                screenWidthDp = width
                screenHeightDp = height
            }
            CompositionLocalProvider(LocalConfiguration provides screen) {
                AgentFlowTheme(darkTheme = true) {
                    Box(Modifier.requiredSize(width.dp, height.dp).padding(top = 24.dp, bottom = 48.dp), Alignment.TopStart) {
                        ShellScreen(
                            state = shellUiState(AppDestination.Home, 0),
                            onAction = {},
                            snackbarHostState = remember { SnackbarHostState() },
                        ) {
                            BriefingScreen(
                                home = home,
                                state = BriefingUiState(sessionId = "sess-orch-1"),
                                unreadCount = 0,
                                pendingConfirmCount = 0,
                                estopActive = false,
                                nowMs = 1_765_000_000_000L,
                                onEdit = {},
                                onSend = {},
                                onRetry = {},
                                onOpenSettings = {},
                                onOpenNotifications = {},
                                onOpenHalt = {},
                                onOpenPairing = {},
                                onOpenApprovals = {},
                                activeScope = MobileScope.MOBILE_STANDARD.wire,
                                projects = listOf(
                                    RegisteredProject("proj-1", "atlas-api", sessions = if (recent) sessions else persistentListOf()),
                                ),
                            )
                        }
                    }
                }
            }
        }
        val failures = buildList {
            for ((screen, withRecent) in listOf(
                (360 to 740) to false,
                (360 to 740) to true,
                (360 to 640) to false,
                (320 to 640) to false,
                (390 to 844) to true,
                (430 to 932) to true,
            )) {
                size = screen
                recent = withRecent
                composeRule.waitForIdle()
                val card = composeRule.onNodeWithTag("home-starter-row-continue-project").getUnclippedBoundsInRoot()
                val composer = composeRule.onNodeWithTag("composer-container").getUnclippedBoundsInRoot()
                val line = "$screen recent=$withRecent card=${card.top}..${card.bottom} composer=${composer.top}"
                if (composer.top - card.bottom < 8.dp || card.bottom - card.top < 28.dp) add(line)
            }
        }
        assertTrue(failures.joinToString("\n"), failures.isEmpty())

        size = 320 to 568
        recent = true
        composeRule.waitForIdle()
        val card = composeRule.onNodeWithTag("home-starter-row-continue-project").performScrollTo().getUnclippedBoundsInRoot()
        val composer = composeRule.onNodeWithTag("composer-container").getUnclippedBoundsInRoot()
        assertTrue("card=$card composer=$composer", composer.top - card.bottom >= 8.dp)
    }
}
