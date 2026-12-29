package com.agentflow.mobile.e2e

import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.SavedConversationRef
import com.agentflow.mobile.navigation.resolveStartupDestination
import com.agentflow.mobile.navigation.shellUiState
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.ShellScreen
import com.agentflow.mobile.ui.buildTopLevelTabSpecs
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class NaraShellServerTest : WiringServerCase() {
    @Test
    fun realServerProjectSessionPersistsInDevicePrefsRestoresOnRelaunchAndShowsReconnectNotice() {
        val workDir = File(root, "work")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"nara-live","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Nara live"}""",
        ).text("sessionId")
        val device = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val snapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val owningProject = snapshot.projects.firstOrNull { project ->
            project.projectId == projectId && project.sessions.any { it.sessionId == sessionId }
        } ?: snapshot.projects.firstOrNull { project ->
            project.sessions.any { it.sessionId == sessionId }
        }
        assertNotNull(owningProject)
        val project = checkNotNull(owningProject)

        val prefs = DevicePrefs(RuntimeEnvironment.getApplication())
        prefs.setLastConversation(device.host.id, project.projectId, sessionId)
        val loaded = checkNotNull(prefs.lastConversation(device.host.id))
        val target = resolveStartupDestination(snapshot.projects, SavedConversationRef(loaded.first, loaded.second))
        assertEquals(AppDestination.ProjectSession(sessionId, project.name), target)

        val tabs = buildTopLevelTabSpecs(snapshot.approvals.size)
        assertEquals(listOf("대화", "확인", "프로젝트"), tabs.map { it.label })

        var authExpired by mutableStateOf(true)
        var reconnected = false
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ShellScreen(
                    state = shellUiState(AppDestination.Home, snapshot.approvals.size),
                    onAction = {},
                    snackbarHostState = remember { SnackbarHostState() },
                    topNotice = if (authExpired) {
                        {
                            NaraReconnectionNote(
                                draftCleared = false,
                                onReconnect = {
                                    reconnected = true
                                    authExpired = false
                                },
                            )
                        }
                    } else {
                        null
                    },
                ) {}
            }
        }
        compose.onNodeWithContentDescription("대화").assertIsDisplayed()
        compose.onNodeWithContentDescription("확인").assertIsDisplayed()
        compose.onNodeWithContentDescription("프로젝트").assertIsDisplayed()
        compose.onNodeWithText(NaraReconnectionCopy.DEFAULT_EXPIRED).assertIsDisplayed()
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        assertEquals(true, reconnected)
    }
}
