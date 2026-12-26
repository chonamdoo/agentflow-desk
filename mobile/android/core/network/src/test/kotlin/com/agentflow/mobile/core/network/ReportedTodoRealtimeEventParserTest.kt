package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ReportedTodoRealtimeEventParserTest {
    private fun frame(type: String, status: String) = """
        {"type":"events","events":[{"seq":7,"type":"$type","sessionId":"s1","payload":{
          "sessionId":"s1","threadId":"root","turnId":"t1",
          "item":{"id":"todo:t1","kind":"todo_list","status":"in_progress",
                  "todos":[{"id":"a","text":"조사하기","status":"$status"}]}}}]}
    """.trimIndent()

    @Test
    fun startedUpdatedAndCompletedTodoListsReachTheApp() {
        listOf(
            "agent.item.started" to "pending",
            "agent.item.updated" to "in_progress",
            "agent.item.completed" to "completed",
        ).forEach { (type, status) ->
            val event = DeskRealtimeEventParser.parseFrame(frame(type, status)).single() as DeskRealtimeEvent.ReportedTodoUpdated
            assertEquals("s1", event.sessionId)
            assertEquals("todo:t1", event.todoList.itemId)
            assertEquals(ReportedTodoStatus.fromWire(status), event.todoList.todos.single().status)
        }
    }

    @Test
    fun otherItemKindsAreNotReadAsATodoList() {
        val raw = """{"type":"agent.item.completed","sessionId":"s1","payload":{"sessionId":"s1","item":{"id":"a1","kind":"assistant_message","text":"끝"}}}"""
        assertTrue(DeskRealtimeEventParser.parseFrame(raw).single() is DeskRealtimeEvent.SessionUpdated)
    }

    @Test
    fun completedFollowupsItemReachesTheApp() {
        val raw = """
            {"type":"events","events":[{"seq":9,"type":"agent.item.completed","sessionId":"s1","payload":{
              "sessionId":"s1","threadId":"root","turnId":"t2",
              "item":{"id":"fu:t2","kind":"followups","status":"completed","source":"utility",
                      "suggestions":[
                        {"prompt":"테스트를 돌려줘","label":"테스트 실행"},
                        {"prompt":"요약해줘"}
                      ]}}}]}
        """.trimIndent()
        val event = DeskRealtimeEventParser.parseFrame(raw).single() as DeskRealtimeEvent.SessionFollowupsUpdated
        assertEquals("s1", event.sessionId)
        assertEquals("fu:t2", event.followups.itemId)
        assertEquals(2, event.followups.suggestions.size)
        assertEquals("테스트 실행", event.followups.suggestions[0].displayText)
        assertEquals("테스트를 돌려줘", event.followups.suggestions[0].prompt)
    }
}
