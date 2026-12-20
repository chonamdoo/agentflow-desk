package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SubagentRealtimeEventParserTest {

    @Test
    fun parsesLiveSubagentStartedAndUpdatedWithControlId() {
        val startedRaw = """
            {
              "type": "agent.item.started",
              "sessionId": "sess-1",
              "payload": {
                "sessionId": "sess-1",
                "threadId": "thread-root",
                "item": {
                  "id": "sub-1",
                  "kind": "subagent",
                  "status": "in_progress",
                  "childThreadId": "child-1",
                  "agentType": "research",
                  "description": "코드 분석",
                  "controllable": true,
                  "controlId": "ctrl-opaque-1",
                  "stats": { "totalTokens": 420, "toolUses": 2, "durationMs": 1800 }
                }
              }
            }
        """.trimIndent()
        val events = DeskRealtimeEventParser.parseFrame(startedRaw, fallbackNowMs = 1_000L)
        assertEquals(1, events.size)
        val ev = events.single() as DeskRealtimeEvent.SubagentItemUpdated
        assertEquals("sess-1", ev.sessionId)
        assertEquals("agent.item.started", ev.eventType)
        assertEquals("sub-1", ev.item.itemId)
        assertEquals("child-1", ev.item.childThreadId)
        assertEquals("코드 분석", ev.item.title)
        assertEquals(SubagentStatus.IN_PROGRESS, ev.item.status)
        assertTrue(ev.item.controllable)
        assertEquals("ctrl-opaque-1", ev.item.controlId)
        assertTrue(ev.item.hasValidControlId)
        assertEquals(2, ev.item.stats?.toolUses)
    }

    @Test
    fun rejectsMalformedOrCompletedControlIdFailClosed() {
        val paddedControlRaw = """
            {
              "type": "agent.item.updated",
              "sessionId": "sess-1",
              "payload": {
                "item": {
                  "id": "sub-padded",
                  "kind": "subagent",
                  "status": "in_progress",
                  "childThreadId": "child-1",
                  "controllable": true,
                  "controlId": " ctrl-with-space "
                }
              }
            }
        """.trimIndent()
        val padded = DeskRealtimeEventParser.parseFrame(paddedControlRaw).single() as DeskRealtimeEvent.SubagentItemUpdated
        assertFalse(padded.item.controllable)
        assertNull(padded.item.controlId)
        assertFalse(padded.item.hasValidControlId)

        val completedRaw = """
            {
              "type": "agent.item.completed",
              "sessionId": "sess-1",
              "payload": {
                "item": {
                  "id": "sub-done",
                  "kind": "subagent",
                  "status": "cancelled",
                  "childThreadId": "child-1",
                  "controllable": true,
                  "controlId": "ctrl-should-strip"
                }
              }
            }
        """.trimIndent()
        val completed = DeskRealtimeEventParser.parseFrame(completedRaw).single() as DeskRealtimeEvent.SubagentItemUpdated
        assertEquals(SubagentStatus.CANCELLED, completed.item.status)
        assertFalse(completed.item.controllable)
        assertNull(completed.item.controlId)
    }
}
