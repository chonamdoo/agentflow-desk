package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageTab
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.mvi.HomeReducer
import com.agentflow.mobile.domain.mvi.HomeUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.ui.components.localizedModelLabel
import com.agentflow.mobile.ui.screens.ConversationFilter
import com.agentflow.mobile.ui.screens.ConversationFilterCounts
import com.agentflow.mobile.ui.screens.NaraConversationFilterCapsules
import com.agentflow.mobile.ui.screens.PinnedSessionListRow
import com.agentflow.mobile.ui.screens.ProjectListFilter
import com.agentflow.mobile.ui.screens.collectPinnedSessions
import com.agentflow.mobile.ui.screens.filterTranscriptSearchHits
import com.agentflow.mobile.ui.screens.projectWorkspaceSessions
import com.agentflow.mobile.ui.screens.recentDrawerSessions
import com.agentflow.mobile.ui.screens.resolveDrawerPinnedState
import com.agentflow.mobile.ui.screens.shouldAutoExpandPinned
import com.agentflow.mobile.ui.screens.sortProjectDetailSessions
import com.agentflow.mobile.viewmodel.SessionPinCoordinator
import com.agentflow.mobile.viewmodel.applyPinOverridesToSnapshot
import com.agentflow.mobile.viewmodel.isPinEligible
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
        val generalIdle = ProjectSessionSummary(
            sessionId = "g-idle",
            projectId = "",
            title = "General idle",
            status = "idle",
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
            projectlessSessions = listOf(generalActive, generalIdle, generalPinned),
        )

        assertEquals(3, projection.counts.all)
        assertEquals(1, projection.counts.running)
        assertEquals(1, projection.counts.waiting)
        assertEquals(listOf("g-2"), projection.pinnedSessions.map { it.session.sessionId })
        assertTrue(projection.pinnedSessions.first().needsYou)
        assertEquals(listOf("g-1"), projection.running.map { it.session.sessionId })
        assertEquals(listOf("g-idle"), projection.generalSessions.map { it.sessionId })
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
        assertEquals("Model Alpha", localizedModelLabel("Model Alpha"))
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

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun sessionPinCoordinatorSerializesGenerationsRollsBackAuthoritativeAndSuppressesWsEcho() = runTest {
        val coordinator = SessionPinCoordinator(nowIso = { "2026-12-28T15:00:00Z" })
        val hostA = "host-a|https://a.local|1"
        var activeHost = hostA
        val target = ProjectSessionSummary("s1", "p1", "Chat", "idle", pinnedAt = null)
        val applied = mutableListOf<String?>()
        var refreshCount = 0
        var failureCount = 0
        val req1 = CompletableDeferred<Result<String?>>()
        val req2 = CompletableDeferred<Result<String?>>()
        var requestOrder = 0
        val receivedOrder = mutableListOf<Boolean>()

        coordinator.toggle(
            scope = this,
            hostKey = hostA,
            target = target,
            pinned = true,
            isCurrentHost = { activeHost == hostA },
            request = { pinned ->
                receivedOrder.add(pinned)
                if (++requestOrder == 1) req1.await() else req2.await()
            },
            onApplyPin = { applied.add(it) },
            onRefresh = { refreshCount++ },
            onFailureMessage = { failureCount++ },
        )
        assertTrue(coordinator.isInFlight(hostA, "s1"))
        assertFalse(coordinator.shouldApplyRealtimePin(hostA, "s1", null, "2026-12-28T14:59:00Z"))

        coordinator.toggle(
            scope = this,
            hostKey = hostA,
            target = target.copy(pinnedAt = "2026-12-28T15:00:00Z"),
            pinned = false,
            isCurrentHost = { activeHost == hostA },
            request = { pinned ->
                receivedOrder.add(pinned)
                if (++requestOrder == 1) req1.await() else req2.await()
            },
            onApplyPin = { applied.add(it) },
            onRefresh = { refreshCount++ },
            onFailureMessage = { failureCount++ },
        )
        assertEquals(listOf("2026-12-28T15:00:00Z", null), applied)

        req1.complete(Result.success("2026-12-28T14:58:00Z"))
        advanceUntilIdle()
        assertEquals(listOf("2026-12-28T15:00:00Z", null), applied)
        assertTrue(coordinator.isInFlight(hostA, "s1"))
        assertFalse(coordinator.shouldApplyRealtimePin(hostA, "s1", null, "2026-12-28T14:58:00Z"))

        req2.complete(Result.failure(IllegalStateException("boom")))
        advanceUntilIdle()
        assertEquals(listOf(true, false), receivedOrder)
        assertEquals(listOf("2026-12-28T15:00:00Z", null, "2026-12-28T14:58:00Z"), applied)
        assertEquals(0, refreshCount)
        assertEquals(1, failureCount)
        assertFalse(coordinator.isInFlight(hostA, "s1"))
        assertTrue(coordinator.shouldApplyRealtimePin(hostA, "s1", "2026-12-28T14:58:00Z", "2026-12-28T14:59:00Z"))

        val staleHostApplied = mutableListOf<String?>()
        val reqHostSwitch = CompletableDeferred<Result<String?>>()
        var staleFailures = 0
        coordinator.toggle(
            scope = this,
            hostKey = hostA,
            target = target,
            pinned = true,
            isCurrentHost = { activeHost == hostA },
            request = { reqHostSwitch.await() },
            onApplyPin = { staleHostApplied.add(it) },
            onRefresh = { refreshCount++ },
            onFailureMessage = { staleFailures++ },
        )
        activeHost = "host-b|https://b.local|2"
        reqHostSwitch.complete(Result.failure(IllegalStateException("offline")))
        advanceUntilIdle()
        assertEquals(listOf("2026-12-28T15:00:00Z"), staleHostApplied)
        assertEquals(0, staleFailures)

        assertFalse(isPinEligible(target.copy(archivedAt = "2026-12-28T10:00:00Z")))
        assertFalse(isPinEligible(target.copy(forkKind = "side_chat")))
        assertFalse(isPinEligible(target.copy(role = "orchestrator")))
        assertTrue(isPinEligible(target))
    }

    @Test
    fun filterTranscriptSearchHitsRetainsArchivedHitsOnlyWhenEnabled() {
        val active = ProjectSessionSummary("active-1", "p1", "Active", "idle", provider = "codex")
        val sessions = mapOf("active-1" to ("Desk" to active))
        val hits = listOf(
            TranscriptHit("active-1", "active match", "i1"),
            TranscriptHit("archived-1", "archived match", "i2"),
        )

        val kept = filterTranscriptSearchHits(
            hits = hits,
            sessions = sessions,
            includeArchived = true,
            provider = null,
            statusFilter = ConversationFilter.ALL,
            matchesStatus = { true },
        )
        assertEquals(listOf("active-1", "archived-1"), kept.map { it.sessionId })

        val droppedWhenExcluded = filterTranscriptSearchHits(
            hits = hits,
            sessions = sessions,
            includeArchived = false,
            provider = null,
            statusFilter = ConversationFilter.ALL,
            matchesStatus = { true },
        )
        assertEquals(listOf("active-1"), droppedWhenExcluded.map { it.sessionId })
    }

    @Test
    fun collectPinnedSessionsSkipsSideChatPreservesAllowedQueryAndIgnoresStaleLocalPins() {
        val sideChatPinned = ProjectSessionSummary(
            sessionId = "s-side",
            projectId = "p1",
            title = "Side chat",
            status = "idle",
            forkKind = "side_chat",
            pinnedAt = "2026-12-28T11:00:00Z",
        )
        val generalPinned = ProjectSessionSummary(
            sessionId = "g-pin",
            projectId = "",
            title = "Arbitrary Title",
            status = "idle",
            pinnedAt = "2026-12-28T10:00:00Z",
        )
        val staleLocalUnpinned = ProjectSessionSummary(
            sessionId = "u-stale",
            projectId = "p1",
            title = "Unpinned on server",
            status = "idle",
            pinnedAt = null,
        )
        val project = RegisteredProject(
            projectId = "p1",
            name = "Desk",
            sessions = persistentListOf(sideChatPinned, staleLocalUnpinned),
        )
        val needEntry = NotificationEntry(
            id = "n-1",
            title = "배포 승인",
            kindTag = "확인 필요",
            createdAtEpochMs = 100L,
            isOpen = true,
            isError = false,
            cardState = CardState.NEEDS_YOU,
            sessionId = "g-pin",
        )

        val matchedByNeed = projectWorkspaceSessions(
            projects = listOf(project),
            notifications = listOf(needEntry),
            approvals = emptyList(),
            query = "배포 승인",
            conversationFilter = ConversationFilter.ALL,
            projectFilter = ProjectListFilter.ALL,
            pins = setOf("u-stale"),
            projectlessSessions = listOf(generalPinned),
        )
        assertEquals(listOf("g-pin"), matchedByNeed.pinnedSessions.map { it.session.sessionId })
        assertEquals("배포 승인", matchedByNeed.pinnedSessions.first().requestTitle)
        assertTrue(matchedByNeed.pinnedSessions.first().needsYou)

        val matchedByGeneralLabel = projectWorkspaceSessions(
            projects = listOf(project),
            notifications = emptyList(),
            approvals = emptyList(),
            query = "일반",
            conversationFilter = ConversationFilter.ALL,
            projectFilter = ProjectListFilter.ALL,
            pins = setOf("u-stale"),
            projectlessSessions = listOf(generalPinned),
        )
        assertEquals(listOf("g-pin"), matchedByGeneralLabel.pinnedSessions.map { it.session.sessionId })

        val pinnedFilterOnlyServer = projectWorkspaceSessions(
            projects = listOf(project),
            notifications = emptyList(),
            approvals = emptyList(),
            query = "",
            conversationFilter = ConversationFilter.ALL,
            projectFilter = ProjectListFilter.PINNED,
            pins = setOf("u-stale"),
            projectlessSessions = emptyList(),
        )
        assertTrue(pinnedFilterOnlyServer.filteredProjects.isEmpty())
    }

    @Test
    fun drawerPinnedStateKeepsNonMatchingPinnedOutOfRecentAndDoesNotAutoExpandOnQueryClear() {
        val pinned = (1..5).map { idx ->
            ProjectSessionSummary(
                sessionId = "p-$idx",
                projectId = "proj",
                title = "Pinned item $idx",
                status = "idle",
                updatedAtEpochMs = 1000L + idx,
                pinnedAt = "2026-12-28T10:0$idx:00Z",
            )
        }
        val unpinned = ProjectSessionSummary(
            sessionId = "u-1",
            projectId = "proj",
            title = "Recent chat",
            status = "idle",
            updatedAtEpochMs = 500L,
        )
        val project = RegisteredProject("proj", "Desk", sessions = persistentListOf(*(pinned + unpinned).toTypedArray()))

        val filtered = resolveDrawerPinnedState(listOf(project), emptyList(), query = "item 1")
        assertEquals(listOf("p-1"), filtered.visiblePinnedEntries.map { it.session.sessionId })
        assertEquals(setOf("p-1", "p-2", "p-3", "p-4", "p-5"), filtered.allPinnedIds)

        val recent = recentDrawerSessions(listOf(project), emptyList(), excludeIds = filtered.allPinnedIds)
        assertEquals(listOf("u-1"), recent.map { it.second.sessionId })

        val cleared = resolveDrawerPinnedState(listOf(project), emptyList(), query = "")
        assertFalse(shouldAutoExpandPinned(filtered.allPinnedIds, cleared.allPinnedIds))
    }

    @Test
    fun pinnedPriorityRowRendersStatusAndRequestSubtitle() {
        compose.setContent {
            AgentFlowTheme {
                PinnedSessionListRow(
                    title = "Release check",
                    subtitle = "Desk · 배포 승인",
                    pinned = true,
                    trailing = "확인 필요",
                    trailingIsWaitingCount = true,
                    state = NaraLoadState.WAITING,
                    onOpen = {},
                    onTogglePin = {},
                    onOverflow = {},
                )
            }
        }
        compose.onNodeWithText("확인 필요").assertIsDisplayed()
        compose.onNodeWithText("Desk · 배포 승인").assertIsDisplayed()
        compose.onNodeWithTag("nara-pin-button").assertIsDisplayed()
        compose.onNodeWithTag("session-overflow-button").assertIsDisplayed()
    }

    @Test
    fun filterTranscriptSearchHitsBlocksProjectSessionsWhenProjectlessFilterActive() {
        val projectSession = ProjectSessionSummary("proj-s1", "p1", "Project chat", "idle")
        val generalSession = ProjectSessionSummary("gen-s1", "", "General chat", "idle")
        val sessions = mapOf("gen-s1" to ("일반" to generalSession))
        val hits = listOf(
            TranscriptHit("gen-s1", "general match", "i1"),
            TranscriptHit("proj-s1", "project match", "i2"),
            TranscriptHit("archived-1", "unknown archived match", "i3"),
        )

        val projectlessKept = filterTranscriptSearchHits(
            hits = hits,
            sessions = sessions,
            includeArchived = true,
            provider = null,
            statusFilter = ConversationFilter.ALL,
            matchesStatus = { true },
            allowUnknownAsArchived = false,
            knownActiveSessionIds = setOf(projectSession.sessionId, generalSession.sessionId),
        )
        assertEquals(listOf("gen-s1"), projectlessKept.map { it.sessionId })

        val knownActiveBlocked = filterTranscriptSearchHits(
            hits = hits,
            sessions = sessions,
            includeArchived = true,
            provider = null,
            statusFilter = ConversationFilter.ALL,
            matchesStatus = { true },
            allowUnknownAsArchived = true,
            knownActiveSessionIds = setOf(projectSession.sessionId, generalSession.sessionId),
        )
        assertEquals(listOf("gen-s1", "archived-1"), knownActiveBlocked.map { it.sessionId })
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun sessionPinCoordinatorPreservesInFlightOverridesOnSnapshotMergeAndReleasesBeforeErrorUi() = runTest {
        val coordinator = SessionPinCoordinator(nowIso = { "2026-12-28T16:00:00Z" })
        val hostKey = "host-a|https://a.local|1"
        val projSession = ProjectSessionSummary("s1", "p1", "Chat", "idle", pinnedAt = null)
        val genSession = ProjectSessionSummary("g1", "", "General", "idle", pinnedAt = "2026-12-28T10:00:00Z")
        val archivedSession = ProjectSessionSummary("a1", "p1", "Archived", "archived", archivedAt = "2026-12-28T11:00:00Z")
        val reqPin = CompletableDeferred<Result<String?>>()
        val reqUnpin = CompletableDeferred<Result<String?>>()
        val failureGate = CompletableDeferred<Unit>()
        var lockFreeDuringFailureUi = false
        var overridesEmptyDuringFailureUi = false
        var realtimeAllowedDuringFailureUi = false

        coordinator.toggle(
            scope = this,
            hostKey = hostKey,
            target = projSession,
            pinned = true,
            isCurrentHost = { true },
            request = { reqPin.await() },
            onApplyPin = {},
            onRefresh = {},
            onFailureMessage = {
                lockFreeDuringFailureUi = !coordinator.isInFlight(hostKey, "s1")
                overridesEmptyDuringFailureUi = coordinator.activePinOverrides(hostKey).containsKey("s1").not()
                realtimeAllowedDuringFailureUi = coordinator.shouldApplyRealtimePin(hostKey, "s1", null, "2026-12-28T17:00:00Z")
                failureGate.await()
            },
        )
        coordinator.toggle(
            scope = this,
            hostKey = hostKey,
            target = genSession,
            pinned = false,
            isCurrentHost = { true },
            request = { reqUnpin.await() },
            onApplyPin = {},
            onRefresh = {},
            onFailureMessage = {},
        )

        val staleSnapshot = DeskSnapshot(
            serverVersion = "test",
            generatedAt = "2026-12-28T15:59:00Z",
            bots = emptyList(),
            rooms = emptyList(),
            approvals = emptyList(),
            evidence = emptyList(),
            notifications = emptyList(),
            boardCards = emptyList(),
            estop = EstopState(active = false),
            orchestratorSessionId = null,
            projects = listOf(RegisteredProject("p1", "Desk", sessions = persistentListOf(projSession, archivedSession))),
            projectlessSessions = listOf(genSession),
        )
        val overrides = coordinator.activePinOverrides(hostKey) + ("a1" to "2026-12-28T16:00:00Z")
        val merged = applyPinOverridesToSnapshot(staleSnapshot, overrides)
        assertEquals("2026-12-28T16:00:00Z", merged.projects.first().sessions.first { it.sessionId == "s1" }.pinnedAt)
        assertNull(merged.projects.first().sessions.first { it.sessionId == "a1" }.pinnedAt)
        assertNull(merged.projectlessSessions.first { it.sessionId == "g1" }.pinnedAt)

        reqPin.complete(Result.failure(IllegalStateException("fail")))
        reqUnpin.complete(Result.success(null))
        advanceUntilIdle()
        assertTrue(lockFreeDuringFailureUi)
        assertTrue(overridesEmptyDuringFailureUi)
        assertTrue(realtimeAllowedDuringFailureUi)
        failureGate.complete(Unit)
        advanceUntilIdle()
        assertTrue(coordinator.activePinOverrides(hostKey).isEmpty())
    }

    @Test
    fun shouldRefreshForArchiveTransitionChecksHasArchivedFieldAndRemoteUnarchive() {
        val coordinator = SessionPinCoordinator()
        assertFalse(coordinator.shouldRefreshForArchiveTransition(currentArchived = false, incomingArchivedAt = "2026-12-28T10:00:00Z", hasArchivedField = false))
        assertFalse(coordinator.shouldRefreshForArchiveTransition(currentArchived = null, incomingArchivedAt = null, hasArchivedField = false))
        assertTrue(coordinator.shouldRefreshForArchiveTransition(currentArchived = null, incomingArchivedAt = null, hasArchivedField = true))
        assertFalse(coordinator.shouldRefreshForArchiveTransition(currentArchived = null, incomingArchivedAt = "2026-12-28T10:00:00Z", hasArchivedField = true))
        assertTrue(coordinator.shouldRefreshForArchiveTransition(currentArchived = false, incomingArchivedAt = "2026-12-28T10:00:00Z", hasArchivedField = true))
        assertTrue(coordinator.shouldRefreshForArchiveTransition(currentArchived = true, incomingArchivedAt = null, hasArchivedField = true))
        assertFalse(coordinator.shouldRefreshForArchiveTransition(currentArchived = false, incomingArchivedAt = null, hasArchivedField = true))
    }

    @Test
    fun recentDrawerSessionsExcludesSideChats() {
        val projectMain = ProjectSessionSummary("p-main", "proj", "Main", "idle", updatedAtEpochMs = 100L)
        val projectSide = ProjectSessionSummary("p-side", "proj", "Side", "idle", forkKind = "side_chat", updatedAtEpochMs = 200L)
        val generalMain = ProjectSessionSummary("g-main", "", "General", "idle", updatedAtEpochMs = 150L)
        val generalSide = ProjectSessionSummary("g-side", "", "General side", "idle", forkKind = "side_chat", updatedAtEpochMs = 250L)
        val project = RegisteredProject("proj", "Desk", sessions = persistentListOf(projectMain, projectSide))

        val recent = recentDrawerSessions(listOf(project), listOf(generalMain, generalSide))
        assertEquals(listOf("g-main", "p-main"), recent.map { it.second.sessionId })
    }
}
