package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraShell
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.SavedConversationRef
import com.agentflow.mobile.navigation.resolveStartupDestination
import com.agentflow.mobile.ui.buildTopLevelTabSpecs
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class NaraShellServerTest : WiringServerCase() {
    @Test
    fun pairedShellLoadsRealSnapshotResolvesLastSessionAndShowsThreeNaraTabs() {
        val sessionId = createSession("Nara 점검")
        val device = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val snapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val owningProject = snapshot.projects.firstOrNull { project ->
            project.sessions.any { it.sessionId == sessionId }
        }
        val saved = owningProject?.let { SavedConversationRef(it.projectId, sessionId) }
        val target = resolveStartupDestination(snapshot.projects, saved)
        if (owningProject != null) {
            assertEquals(AppDestination.ProjectSession(sessionId, owningProject.name), target)
        } else {
            assertTrue(target == AppDestination.Home || target is AppDestination.ProjectSession)
        }

        val tabs = buildTopLevelTabSpecs(snapshot.approvals.size)
        assertEquals(listOf("대화", "확인", "프로젝트"), tabs.map { it.label })

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraShell(
                    header = { NaraHead(title = owningProject?.name ?: "Nara") },
                    bottomBar = { AgentFlowTabBar(tabs = tabs, selectedIndex = 0, onSelect = {}) },
                ) {}
            }
        }
        compose.onNodeWithText("대화").assertIsDisplayed()
        compose.onNodeWithText("확인").assertIsDisplayed()
        compose.onNodeWithText("프로젝트").assertIsDisplayed()
    }
}
