package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageTab
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.mvi.HomeReducer
import com.agentflow.mobile.domain.mvi.HomeUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.components.localizedModelLabel
import com.agentflow.mobile.ui.screens.ConversationFilter
import com.agentflow.mobile.ui.screens.ConversationFilterCounts
import com.agentflow.mobile.ui.screens.NaraConversationFilterCapsules
import com.agentflow.mobile.ui.screens.PinnedSessionListRow
import com.agentflow.mobile.ui.screens.ProjectListFilter
import com.agentflow.mobile.ui.screens.collectPinnedSessions
import com.agentflow.mobile.ui.screens.projectWorkspaceSessions
import com.agentflow.mobile.ui.screens.sortProjectDetailSessions
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w390dp-h844dp-xhdpi")
class ConversationPinAndParityAuditTest {

    @get:Rule
    val compose = createComposeRule()

    @Test
    fun collectPinnedSessionsSortsUtcDescTieBreaksIdDedupsAndSkipsArchived() {
        val projectSessionOlder = ProjectSessionSummary(
            sessionId = "s-b",
            projectId = "p1",
            title = "Older pin",
            status = "idle",
            pinnedAt = "2026-12-28T09:00:00Z",
        )
        val projectSessionTieA = ProjectSessionSummary(
            sessionId = "s-a",
            projectId = "p1",
            title = "Tie A",
            status = "idle",
            pinnedAt = "2026-12-28T09:00:00Z",
        )
        val archivedPinned = ProjectSessionSummary(
            sessionId = "s-archived",
            projectId = "p1",
            title = "Archived pin",
            status = "archived",
            archivedAt = "2026-12-28T10:00:00Z",
            pinnedAt = "2026-12-28T11:00:00Z",
        )
        val generalNewest = ProjectSessionSummary(
            sessionId = "s-general",
            projectId = "",
            title = "General chat",
            status = "idle",
            pinnedAt = "2026-12-28T10:30:00Z",
        )
        val project = RegisteredProject(
            projectId = "p1",
            name = "Desk",
            sessions = persistentListOf(projectSessionOlder, projectSessionTieA, archivedPinned),
        )
        val collected = collectPinnedSessions(
            projects = listOf(project),
            projectlessSessions = listOf(generalNewest, generalNewest),
        )

        assertEquals(listOf("s-general", "s-a", "s-b"), collected.map { it.session.sessionId })
        assertNull(collected[0].projectName)
        assertEquals("Desk", collected[1].projectName)
    }

    @Test
    fun sortProjectDetailSessionsMovesPinnedAboveUnpinned() {
        val unpinnedNewer = ProjectSessionSummary(
            sessionId = "u1",
            projectId = "p1",
            title = "Newer unpinned",
            status = "idle",
            updatedAtEpochMs = 5000L,
        )
        val pinnedOlder = ProjectSessionSummary(
            sessionId = "p-old",
            projectId = "p1",
            title = "Pinned",
            status = "idle",
            updatedAtEpochMs = 1000L,
            pinnedAt = "2026-12-28T08:00:00Z",
        )
        val sorted = sortProjectDetailSessions(listOf(unpinnedNewer, pinnedOlder))
        assertEquals(listOf("p-old", "u1"), sorted.map { it.sessionId })
    }

    @Test
    fun projectWorkspaceSessionsIncludesProjectlessAndDeduplicatesPinned() {
        val generalActive = ProjectSessionSummary(
            sessionId = "g-1",
            projectId = "",
            title = "General running",
            status = "running",
        )
        val generalPinned = ProjectSessionSummary(
            sessionId = "g-2",
            projectId = "",
            title = "General pinned",
            status = "waiting",
            pinnedAt = "2026-12-28T09:00:00Z",
        )
        val projection = projectWorkspaceSessions(
            projects = emptyList(),
            notifications = emptyList(),
            approvals = emptyList(),
            query = "",
            conversationFilter = ConversationFilter.ALL,
            projectFilter = ProjectListFilter.ALL,
            pins = emptySet(),
            projectlessSessions = listOf(generalActive, generalPinned),
        )

        assertEquals(2, projection.counts.all)
        assertEquals(1, projection.counts.running)
        assertEquals(1, projection.counts.waiting)
        assertEquals(listOf("g-2"), projection.pinnedSessions.map { it.session.sessionId })
        assertEquals(listOf("g-1"), projection.generalSessions.map { it.sessionId })
        assertTrue(projection.needsYou.isEmpty())
    }

    @Test
    fun homeReducerUpdatesPinnedAtAcrossProjectsAndProjectless() {
        val projectSession = ProjectSessionSummary("s1", "p1", "Title", "idle")
        val generalSession = ProjectSessionSummary("g1", "", "General", "idle")
        val snapshot = DeskSnapshot(
            serverVersion = "test",
            generatedAt = "2026-12-28T09:00:00Z",
            bots = emptyList(),
            rooms = emptyList(),
            approvals = emptyList(),
            evidence = emptyList(),
            notifications = emptyList(),
            boardCards = emptyList(),
            estop = EstopState(active = false),
            orchestratorSessionId = null,
            projects = listOf(RegisteredProject("p1", "Desk", sessions = persistentListOf(projectSession))),
            projectlessSessions = listOf(generalSession),
        )
        val initial = HomeUiState(snapshot = snapshot)
        val afterPinProject = HomeReducer.reduce(
            initial,
            HomeUiIntent.SessionPinChanged("s1", "2026-12-28T12:00:00Z"),
        ).state
        assertEquals(
            "2026-12-28T12:00:00Z",
            afterPinProject.snapshot?.projects?.first()?.sessions?.first()?.pinnedAt,
        )
        val afterPinGeneral = HomeReducer.reduce(
            afterPinProject,
            HomeUiIntent.SessionPinChanged("g1", "2026-12-28T12:01:00Z"),
        ).state
        assertEquals(
            "2026-12-28T12:01:00Z",
            afterPinGeneral.snapshot?.projectlessSessions?.first()?.pinnedAt,
        )
    }

    @Test
    fun usageTabOrderAndModelLabelLocalizationMatchParityAudit() {
        assertEquals(
            listOf(NaraUsageTab.LIMITS, NaraUsageTab.COST, NaraUsageTab.TOKENS),
            NaraUsageTab.entries,
        )
        assertEquals("기본 (권장)", localizedModelLabel("Default (recommended)"))
        assertEquals("Claude Opus", localizedModelLabel("Claude Opus"))
    }

    @Test
    fun filterCapsulesFitInside390DpAndPinTargetMeets48Dp() {
        compose.setContent {
            AgentFlowTheme {
                Box(modifier = Modifier.width(358.dp)) {
                    NaraConversationFilterCapsules(
                        selectedFilter = ConversationFilter.ALL,
                        counts = ConversationFilterCounts(all = 12, running = 3, waiting = 2, unread = 5),
                        onSelect = {},
                    )
                }
            }
        }
        val rowBounds = compose.onNodeWithTag("project-filter-capsules").getUnclippedBoundsInRoot()
        listOf("all", "running", "waiting", "unread").forEach { suffix ->
            val bounds = compose.onNodeWithTag("project-filter-$suffix").assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("Chip $suffix clipped: chip=$bounds row=$rowBounds", bounds.right <= rowBounds.right + 0.5.dp)
        }
    }

    @Test
    fun pinIconButtonMeets48DpTouchTarget() {
        compose.setContent {
            AgentFlowTheme {
                PinnedSessionListRow(
                    title = "Pinned chat",
                    subtitle = "Desk",
                    pinned = true,
                    onOpen = {},
                    onTogglePin = {},
                    onOverflow = {},
                )
            }
        }
        val pinBounds = compose.onNodeWithTag("nara-pin-button").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("Pin button width >= 48dp: ${pinBounds.width}", pinBounds.width >= 48.dp)
        assertTrue("Pin button height >= 48dp: ${pinBounds.height}", pinBounds.height >= 48.dp)
    }
}
