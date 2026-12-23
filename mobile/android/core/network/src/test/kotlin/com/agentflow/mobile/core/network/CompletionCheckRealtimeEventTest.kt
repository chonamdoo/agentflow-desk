package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class CompletionCheckRealtimeEventTest {
    private fun parse(type: String, kind: String) = DeskRealtimeEventParser.parseFrame(
        """{"type":"$type","seq":7,"payload":{"type":"$type","sessionId":"s-1","threadId":"th-1","turnId":"t-1",
            "item":{"id":"cc_1","kind":"$kind","state":"check_running","status":null,"originTurnId":"t-1"}}}""",
        fallbackNowMs = 1_000L,
    )

    @Test
    fun startedAndCompletedChecksAskForTheConversationAgain() {
        for (type in listOf("agent.item.started", "agent.item.completed")) {
            val event = parse(type, "completion_check").single() as DeskRealtimeEvent.SessionUpdated
            assertEquals(type, "s-1", event.sessionId)
            assertEquals(type, null, event.status)
        }
    }

    @Test
    fun otherUnknownKindsStayIgnored() {
        assertTrue(parse("agent.item.started", "something_new").isEmpty())
        assertTrue(parse("agent.item.completed", "something_new").isEmpty())
    }
}
