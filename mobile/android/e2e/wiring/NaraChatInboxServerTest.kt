package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationFilter
import com.agentflow.mobile.ui.screens.NaraInboxSiftPolicy
import com.agentflow.mobile.ui.screens.NaraStoppedWorkCopy
import com.agentflow.mobile.ui.screens.NotificationsScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class NaraChatInboxServerTest : WiringServerCase() {
    @Test
    fun realServerMissingSessionShowsUnifiedNoteAndInboxSnapshotUsesNaraRows() {
        val workDir = File(root, "work-nara-chat")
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

        val device = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val snapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val owningProject = snapshot.projects.first { it.projectId == projectId }
        val liveSession = owningProject.sessions.first { it.sessionId == sessionId }
        assertEquals("Live chat", liveSession.title)

        val missingResult = runBlocking { device.sessions.loadSession("nonexistent-nara-session") }
        assertTrue(missingResult.isFailure)
        val missingError = missingResult.exceptionOrNull()?.message.orEmpty()

        val partition = NaraInboxSiftPolicy.partition(snapshot.notifications)
        assertEquals(snapshot.notifications.size, partition.protected.size + partition.siftable.size)

        var wentBack = 0
        var showSession by mutableStateOf(true)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                if (showSession) {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = liveSession.sessionId,
                            projectName = owningProject.name,
                            session = liveSession,
                            errorMessage = missingError,
                        ),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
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
        compose.onNodeWithTag("nara-inaccessible-session-note").assertIsDisplayed()
        compose.onNodeWithText(NaraStoppedWorkCopy.INACCESSIBLE_TITLE).assertIsDisplayed()
        compose.onNodeWithTag("nara-input-meta").assertIsDisplayed()
        compose.onNodeWithText("목록으로").performClick()
        assertEquals(1, wentBack)

        compose.runOnIdle { showSession = false }
        compose.onNodeWithText("알림함").assertIsDisplayed()
    }
}
