package com.agentflow.mobile.core.agui

import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AgUiEventParserAndReducerTest {

    @Test
    fun openingBotAcceptsHostSnapshotAndReplayedEvents() {
        val frames = listOf(
            """{"type":"STATE_SNAPSHOT","snapshot":{"bot":{"botId":"b"},"asOfRunRowId":1}}""",
            """{"type":"bot.run.created","runRowId":1,"runId":"r","seq":1,"payload":{"botId":"b"},"at":123}""",
            """{"type":"CUSTOM","name":"bot.chat.progress","seq":4,"value":{"botId":"b","messageId":"m"}}""",
        )
        val state = frames.fold(AgUiStreamState()) { state, frame ->
            AgUiStateReducer.reduce(state, AgUiEventParser.parse(frame))
        }
        assertNull(state.lastError)
        assertEquals("b", state.sharedState["bot"]!!.jsonObject["botId"]!!.jsonPrimitive.content)
    }

    @Test
    fun parsesAndReducesAllSeventeenAgUiEventTypes() {
        val frames = listOf(
            """{"type":"STATE_SNAPSHOT","snapshot":{"bot":{"state":"IDLE"},"pendingApprovalCount":0},"timestamp":100}""",
            """{"type":"RUN_STARTED","threadId":"bot-1","runId":"run-1","timestamp":101}""",
            """{"type":"STEP_STARTED","threadId":"bot-1","runId":"run-1","stepName":"plan","timestamp":102}""",
            """{"type":"TEXT_MESSAGE_START","messageId":"m-1","role":"assistant","timestamp":103}""",
            """{"type":"TEXT_MESSAGE_CONTENT","messageId":"m-1","delta":"Checking ","timestamp":104}""",
            """{"type":"TEXT_MESSAGE_CONTENT","messageId":"m-1","delta":"repository","timestamp":105}""",
            """{"type":"TEXT_MESSAGE_END","messageId":"m-1","timestamp":106}""",
            """{"type":"TOOL_CALL_START","toolCallId":"tc-1","toolCallName":"git.diff","parentMessageId":"m-1","timestamp":107}""",
            """{"type":"TOOL_CALL_ARGS","toolCallId":"tc-1","delta":"{\"path\":\"src\"}","timestamp":108}""",
            """{"type":"TOOL_CALL_END","toolCallId":"tc-1","timestamp":109}""",
            """{"type":"TOOL_CALL_RESULT","messageId":"m-tool-1","toolCallId":"tc-1","content":"+12 -3","role":"tool","timestamp":110}""",
            """{"type":"STATE_DELTA","delta":[{"op":"replace","path":"/bot/state","value":"NEEDS_YOU"},{"op":"replace","path":"/pendingApprovalCount","value":1}],"timestamp":111}""",
            """{"type":"ACTIVITY_SNAPSHOT","messageId":"approval:a-1","activityType":"NEEDS_YOU","content":{"approvalId":"a-1","status":"pending"},"replace":true,"timestamp":112}""",
            """{"type":"ACTIVITY_DELTA","messageId":"approval:a-1","activityType":"NEEDS_YOU","patch":[{"op":"replace","path":"/status","value":"waiting_biometric"}],"timestamp":113}""",
            """{"type":"CUSTOM","name":"agentflow.heartbeat","value":{"seq":7},"timestamp":114}""",
            """{"type":"STEP_FINISHED","threadId":"bot-1","runId":"run-1","stepName":"plan","timestamp":115}""",
            """{"type":"RUN_FINISHED","threadId":"bot-1","runId":"run-1","outcome":"interrupt","interrupt":{"id":"a-1","reason":"approval_required:financial","payload":{"amount":"420000"}},"timestamp":116}""",
        )

        var state = AgUiStreamState()
        for (raw in frames) {
            state = AgUiStateReducer.reduce(state, AgUiEventParser.parse(raw))
        }

        assertEquals("bot-1", state.threadId)
        assertEquals("run-1", state.activeRunId)
        assertFalse(state.isRunning)
        assertEquals(AgUiRunOutcome.INTERRUPT, state.lastOutcome)
        assertNotNull(state.activeInterrupt)
        assertEquals("a-1", state.activeInterrupt!!.id)
        assertTrue(state.activeSteps.isEmpty())
        assertEquals(listOf("plan"), state.completedSteps)
        assertEquals(1, state.messages.size)
        assertEquals("Checking repository", state.messages[0].content)
        assertTrue(state.messages[0].completed)
        assertEquals(1, state.toolCalls.size)
        assertEquals("+12 -3", state.toolCalls[0].resultContent)
        assertEquals("NEEDS_YOU", state.sharedState["bot"]!!.jsonObject["state"]!!.jsonPrimitive.content)
        assertEquals(
            "waiting_biometric",
            state.activities["approval:a-1"]!!.content["status"]!!.jsonPrimitive.content,
        )
        assertEquals(1, state.customEvents.size)
        assertEquals("agentflow.heartbeat", state.customEvents[0].name)

        val errEvent = AgUiEventParser.parse(
            """{"type":"RUN_ERROR","threadId":"bot-1","runId":"run-1","code":"runner_offline","message":"Runner disconnected","timestamp":117}""",
        )
        val errored = AgUiStateReducer.reduce(state, errEvent)
        assertEquals("runner_offline: Runner disconnected", errored.lastError)

        val resumed = AgUiStateReducer.reduce(
            errored,
            AgUiEventParser.parse("""{"type":"RUN_STARTED","threadId":"bot-1","runId":"run-2","timestamp":118}"""),
        )
        assertTrue(resumed.isRunning)
        assertNull(resumed.lastError)
        assertNull(resumed.activeInterrupt)
    }

    @Test
    fun stateSnapshotClearsStaleActivitiesInterruptActiveStepsAndLastErrorAcrossReconnects() {
        val frames = listOf(
            """{"type":"RUN_STARTED","threadId":"bot-1","runId":"run-1","timestamp":10}""",
            """{"type":"STEP_STARTED","threadId":"bot-1","runId":"run-1","stepName":"deploy","timestamp":11}""",
            """{"type":"ACTIVITY_SNAPSHOT","messageId":"approval:old-1","activityType":"NEEDS_YOU","content":{"approvalId":"old-1","status":"pending"},"replace":true,"timestamp":12}""",
            """{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:old-form","activityType":"GENUI","content":{"blockId":"old-form","status":"open"},"replace":true,"timestamp":13}""",
            """{"type":"RUN_FINISHED","threadId":"bot-1","runId":"run-1","outcome":"interrupt","interrupt":{"id":"old-1","reason":"approval_required"},"timestamp":14}""",
            """{"type":"RUN_ERROR","threadId":"bot-1","runId":"run-1","code":"stream_drop","message":"Disconnected","timestamp":15}""",
        )
        var state = AgUiStreamState()
        for (raw in frames) {
            state = AgUiStateReducer.reduce(state, AgUiEventParser.parse(raw))
        }
        assertEquals(2, state.activities.size)
        assertNotNull(state.activeInterrupt)
        assertEquals(listOf("deploy"), state.activeSteps)
        assertEquals("stream_drop: Disconnected", state.lastError)

        val reconnected = AgUiStateReducer.reduce(
            state,
            AgUiEventParser.parse(
                """{"type":"STATE_SNAPSHOT","snapshot":{"bot":{"state":"IDLE"},"pendingApprovalCount":0},"timestamp":20}""",
            ),
        )
        assertTrue(reconnected.activities.isEmpty())
        assertNull(reconnected.activeInterrupt)
        assertTrue(reconnected.activeSteps.isEmpty())
        assertNull(reconnected.lastError)
        assertEquals("IDLE", reconnected.sharedState["bot"]!!.jsonObject["state"]!!.jsonPrimitive.content)

        val freshActivity = AgUiStateReducer.reduce(
            reconnected,
            AgUiEventParser.parse(
                """{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:fresh-1","activityType":"GENUI","content":{"blockId":"fresh-1","status":"open"},"replace":true,"timestamp":21}""",
            ),
        )
        assertEquals(setOf("genui:fresh-1"), freshActivity.activities.keys)
    }

    @Test
    fun terminalRunsAndCompletedMessagesIgnoreDelayedOrOutOfOrderRevivalEvents() {
        var state = AgUiStreamState()
        for (raw in listOf(
            """{"type":"RUN_STARTED","threadId":"bot-1","runId":"run-c03","timestamp":10}""",
            """{"type":"STEP_STARTED","threadId":"bot-1","runId":"run-c03","stepName":"think","timestamp":11}""",
            """{"type":"TEXT_MESSAGE_START","messageId":"m-c03","role":"assistant","timestamp":12}""",
            """{"type":"TEXT_MESSAGE_CONTENT","messageId":"m-c03","delta":"partial","timestamp":13}""",
            """{"type":"TEXT_MESSAGE_END","messageId":"m-c03","timestamp":14}""",
            """{"type":"RUN_FINISHED","threadId":"bot-1","runId":"run-c03","outcome":"success","timestamp":15}""",
        )) {
            state = AgUiStateReducer.reduce(state, AgUiEventParser.parse(raw))
        }
        assertFalse(state.isRunning)
        assertTrue(state.activeSteps.isEmpty())
        assertEquals("partial", state.messages.single().content)
        assertTrue(state.messages.single().completed)

        for (stale in listOf(
            """{"type":"RUN_STARTED","threadId":"bot-1","runId":"run-c03","timestamp":16}""",
            """{"type":"STEP_STARTED","threadId":"bot-1","runId":"run-c03","stepName":"zombie-step","timestamp":17}""",
            """{"type":"TEXT_MESSAGE_START","messageId":"m-c03","role":"assistant","timestamp":18}""",
            """{"type":"TEXT_MESSAGE_CONTENT","messageId":"m-c03","delta":"-zombie","timestamp":19}""",
        )) {
            state = AgUiStateReducer.reduce(state, AgUiEventParser.parse(stale))
        }
        assertFalse(state.isRunning)
        assertTrue(state.activeSteps.isEmpty())
        assertEquals("partial", state.messages.single().content)
        assertTrue(state.messages.single().completed)
    }
}
