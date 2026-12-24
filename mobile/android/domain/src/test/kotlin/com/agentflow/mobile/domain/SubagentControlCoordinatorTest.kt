package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.SubagentItem
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.core.model.SubagentStopErrorKind
import com.agentflow.mobile.core.model.SubagentStopException
import com.agentflow.mobile.core.model.SubagentStopOutcomeStatus
import com.agentflow.mobile.domain.subagent.SubagentControlCoordinator
import com.agentflow.mobile.domain.subagent.SubagentStopBeginResult
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SubagentControlCoordinatorTest {

    private fun runningChild(
        itemId: String,
        childThreadId: String,
        controlId: String? = null,
    ) = SubagentItem(
        itemId = itemId,
        sessionId = "sess-1",
        parentThreadId = "root-1",
        childThreadId = childThreadId,
        title = "작업 $itemId",
        status = SubagentStatus.IN_PROGRESS,
        controllable = controlId != null,
        controlId = controlId,
    )

    @Test
    fun stripsDuplicateOrSessionMatchingControlIdsFailClosed() {
        val coordinator = SubagentControlCoordinator()
        val state = coordinator.reconcileSnapshot(
            targetSessionId = "sess-1",
            snapshotItems = listOf(
                runningChild("sub-1", "c1", "dup-ctrl"),
                runningChild("sub-2", "c2", "dup-ctrl"),
                runningChild("sub-3", "c3", "sess-1"),
                runningChild("sub-4", "c4", "valid-ctrl"),
            ),
        )
        assertNull(state.items.first { it.itemId == "sub-1" }.controlId)
        assertNull(state.items.first { it.itemId == "sub-2" }.controlId)
        assertNull(state.items.first { it.itemId == "sub-3" }.controlId)
        assertEquals("valid-ctrl", state.items.first { it.itemId == "sub-4" }.controlId)
    }

    @Test
    fun clearsControlIdsOnDisconnectAndRejectsStaleControlIdReplay() {
        val coordinator = SubagentControlCoordinator()
        coordinator.reconcileSnapshot(
            targetSessionId = "sess-1",
            snapshotItems = listOf(runningChild("sub-1", "c1", "ctrl-old")),
        )
        val cleared = coordinator.clearAllControlIds()
        assertFalse(cleared.items.single().controllable)
        assertNull(cleared.items.single().controlId)

        val replayed = coordinator.reconcileSnapshot(
            targetSessionId = "sess-1",
            snapshotItems = listOf(runningChild("sub-1", "c1", "ctrl-old")),
        )
        assertNull(replayed.items.single().controlId)

        val fresh = coordinator.reconcileSnapshot(
            targetSessionId = "sess-1",
            snapshotItems = listOf(runningChild("sub-1", "c1", "ctrl-fresh")),
        )
        assertEquals("ctrl-fresh", fresh.items.single().controlId)
    }

    @Test
    fun stop202RequestedAndUnknownPreserveSiblingAndAvoidOptimisticCancel() {
        val coordinator = SubagentControlCoordinator()
        coordinator.reconcileSnapshot(
            targetSessionId = "sess-1",
            snapshotItems = listOf(
                runningChild("sub-1", "c1", "ctrl-1"),
                runningChild("sub-2", "c2", "ctrl-2"),
            ),
        )

        val deniedReadonly = coordinator.beginStop(
            itemId = "sub-1",
            canWrite = false,
            isOffline = false,
            authExpired = false,
            isArchived = false,
        )
        assertTrue(deniedReadonly is SubagentStopBeginResult.Denied)

        val proceed = coordinator.beginStop(
            itemId = "sub-1",
            canWrite = true,
            isOffline = false,
            authExpired = false,
            isArchived = false,
        ) as SubagentStopBeginResult.Proceed
        assertEquals("ctrl-1", proceed.controlId)
        assertTrue("sub-1" in proceed.uiState.stoppingItemIds)

        val accepted = coordinator.onStopAccepted("sub-1", "ctrl-1", SubagentStopOutcomeStatus.REQUESTED)
        val child1 = accepted.items.first { it.itemId == "sub-1" }
        val child2 = accepted.items.first { it.itemId == "sub-2" }
        assertEquals(SubagentStatus.IN_PROGRESS, child1.status)
        assertNull(child1.controlId)
        assertTrue("sub-1" in accepted.stopRequestedItemIds)
        assertEquals("ctrl-2", child2.controlId)
        assertEquals(SubagentStatus.IN_PROGRESS, child2.status)

        val completedEv = DeskRealtimeEvent.SubagentItemUpdated(
            sessionId = "sess-1",
            eventType = "agent.item.completed",
            item = child1.copy(status = SubagentStatus.CANCELLED),
            timestampEpochMs = 2_000L,
        )
        val afterTerminal = coordinator.applyRealtimeEvent(completedEv)!!
        assertEquals(SubagentStatus.CANCELLED, afterTerminal.items.first { it.itemId == "sub-1" }.status)
        assertFalse("sub-1" in afterTerminal.stopRequestedItemIds)
        assertEquals("ctrl-2", afterTerminal.items.first { it.itemId == "sub-2" }.controlId)
    }

    @Test
    fun handles409StaleNotControllableAnd503CleanlyWithoutAffectingSibling() {
        val coordinator = SubagentControlCoordinator()
        coordinator.reconcileSnapshot(
            targetSessionId = "sess-1",
            snapshotItems = listOf(
                runningChild("sub-1", "c1", "ctrl-1"),
                runningChild("sub-2", "c2", "ctrl-2"),
            ),
        )

        val p503 = coordinator.beginStop("sub-1", canWrite = true, isOffline = false, authExpired = false, isArchived = false)
            as SubagentStopBeginResult.Proceed
        val f503 = coordinator.onStopFailed(
            "sub-1",
            p503.controlId,
            SubagentStopException(SubagentStopErrorKind.RUNNER_UNAVAILABLE, 503, "runner_unavailable", "실행기 단절"),
        )
        assertFalse(f503.shouldRefreshSnapshot)
        assertEquals("ctrl-1", f503.uiState.items.first { it.itemId == "sub-1" }.controlId)
        assertEquals("ctrl-2", f503.uiState.items.first { it.itemId == "sub-2" }.controlId)
        assertTrue(f503.uiState.noticesByItemId["sub-1"]?.isError == true)

        val p409 = coordinator.beginStop("sub-1", canWrite = true, isOffline = false, authExpired = false, isArchived = false)
            as SubagentStopBeginResult.Proceed
        val f409 = coordinator.onStopFailed(
            "sub-1",
            p409.controlId,
            SubagentStopException(SubagentStopErrorKind.STALE, 409, "subagent_stale", "만료"),
        )
        assertTrue(f409.shouldRefreshSnapshot)
        assertNull(f409.uiState.items.first { it.itemId == "sub-1" }.controlId)
        assertEquals("ctrl-2", f409.uiState.items.first { it.itemId == "sub-2" }.controlId)
    }

    @Test
    fun alternatingHttpAndWsControlIdsForSameRunningChildNeverFlickers() {
        val coordinator = SubagentControlCoordinator()
        val s1 = coordinator.reconcileSnapshot(
            targetSessionId = "sess-1",
            snapshotItems = listOf(runningChild("sub-1", "c1", "ctrl-http")),
        )
        assertEquals("ctrl-http", s1.items.single().controlId)

        val w1 = coordinator.applyRealtimeEvent(
            DeskRealtimeEvent.SubagentItemUpdated(
                sessionId = "sess-1",
                eventType = "agent.item.updated",
                item = runningChild("sub-1", "c1", "ctrl-ws"),
                timestampEpochMs = 1_000L,
            ),
        )!!
        assertEquals("ctrl-ws", w1.items.single().controlId)

        val s2 = coordinator.reconcileSnapshot(
            targetSessionId = "sess-1",
            snapshotItems = listOf(runningChild("sub-1", "c1", "ctrl-http")),
        )
        assertEquals("ctrl-http", s2.items.single().controlId)

        val w2 = coordinator.applyRealtimeEvent(
            DeskRealtimeEvent.SubagentItemUpdated(
                sessionId = "sess-1",
                eventType = "agent.item.updated",
                item = runningChild("sub-1", "c1", "ctrl-ws"),
                timestampEpochMs = 2_000L,
            ),
        )!!
        assertEquals("ctrl-ws", w2.items.single().controlId)
    }

    @Test
    fun disconnectDuringInFlightStopMarksItemStopUnknownInsteadOfObserveOnly() {
        val coordinator = SubagentControlCoordinator()
        coordinator.reconcileSnapshot(
            targetSessionId = "sess-1",
            snapshotItems = listOf(runningChild("sub-1", "c1", "ctrl-1")),
        )
        val proceed = coordinator.beginStop("sub-1", canWrite = true, isOffline = false, authExpired = false, isArchived = false)
            as SubagentStopBeginResult.Proceed
        assertTrue("sub-1" in proceed.uiState.stoppingItemIds)

        val afterDisconnect = coordinator.clearAllControlIds()
        assertFalse("sub-1" in afterDisconnect.stoppingItemIds)
        assertTrue("sub-1" in afterDisconnect.stopUnknownItemIds)
        assertNull(afterDisconnect.items.single().controlId)
        assertTrue(afterDisconnect.noticesByItemId["sub-1"]?.isError == true)
    }
}
