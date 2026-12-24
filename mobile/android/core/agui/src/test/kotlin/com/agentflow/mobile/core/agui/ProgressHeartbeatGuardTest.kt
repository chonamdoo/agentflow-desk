package com.agentflow.mobile.core.agui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class ProgressHeartbeatGuardTest {
    @Test
    fun ignoresLateTurnProgressHeartbeatAfterRunFinishedOrRunError() {
        var state = AgUiStateReducer.reduce(
            AgUiStreamState(),
            AgUiEvent.RunStarted(threadId = "t1", runId = "turn-done", timestamp = 10_000L),
        )
        state = AgUiStateReducer.reduce(
            state,
            AgUiEvent.RunFinished(
                threadId = "t1",
                runId = "turn-done",
                outcome = AgUiRunOutcome.SUCCESS,
                timestamp = 25_000L,
            ),
        )
        assertFalse(state.isRunning)
        assertNull(state.liveProgressLabel)

        val afterLateDone = AgUiStateReducer.reduce(
            state,
            AgUiEvent.TurnProgress(
                sessionId = "s1",
                turnId = "turn-done",
                label = "뒤늦게 도착한 하트비트",
                phase = "thinking",
                heartbeat = true,
                hasOutput = false,
                timestamp = 35_000L,
            ),
        )
        assertEquals(25_000L, afterLateDone.lastEventTimestamp)
        assertNull(afterLateDone.liveProgressLabel)
        assertFalse(afterLateDone.isRunning)

        var failedState = AgUiStateReducer.reduce(
            AgUiStreamState(),
            AgUiEvent.RunStarted(threadId = "t1", runId = "turn-err", timestamp = 10_000L),
        )
        failedState = AgUiStateReducer.reduce(
            failedState,
            AgUiEvent.RunError(
                threadId = "t1",
                runId = "turn-err",
                message = "실행 실패",
                timestamp = 20_000L,
            ),
        )
        val afterLateErr = AgUiStateReducer.reduce(
            failedState,
            AgUiEvent.TurnProgress(
                sessionId = "s1",
                turnId = "turn-err",
                label = "실패 후 하트비트",
                phase = "thinking",
                heartbeat = true,
                hasOutput = false,
                timestamp = 30_000L,
            ),
        )
        assertEquals(20_000L, afterLateErr.lastEventTimestamp)
        assertNull(afterLateErr.liveProgressLabel)
        assertFalse(afterLateErr.isRunning)
    }

    @Test
    fun ignoresLateBotChatProgressHeartbeatAfterMessageEndOrTerminalRecord() {
        var state = AgUiStateReducer.reduce(
            AgUiStreamState(),
            AgUiEvent.RunStarted(threadId = "t1", runId = "run-1", timestamp = 1_000L),
        )
        state = AgUiStateReducer.reduce(
            state,
            AgUiEvent.TextMessageStart(messageId = "msg-1", role = AgUiRole.ASSISTANT, timestamp = 2_000L),
        )
        state = AgUiStateReducer.reduce(
            state,
            AgUiEvent.TextMessageEnd(messageId = "msg-1", timestamp = 5_000L),
        )
        val afterLateMsg = AgUiStateReducer.reduce(
            state,
            AgUiEvent.BotChatProgress(
                botId = "bot-1",
                conversationId = "conv-1",
                messageId = "msg-1",
                phase = "writing",
                label = "이미 끝난 메시지 하트비트",
                heartbeat = true,
                hasOutput = true,
                timestamp = 15_000L,
            ),
        )
        assertEquals(5_000L, afterLateMsg.lastEventTimestamp)
        assertNull(afterLateMsg.liveProgressLabel)

        val recorded = AgUiStateReducer.recordTerminalMessage(state, "msg-2")
        val afterRecordedTerminal = AgUiStateReducer.reduce(
            recorded,
            AgUiEvent.BotChatProgress(
                botId = "bot-1",
                conversationId = "conv-1",
                messageId = "msg-2",
                phase = "thinking",
                label = "종료 등록된 메시지 하트비트",
                heartbeat = true,
                hasOutput = false,
                timestamp = 25_000L,
            ),
        )
        assertEquals(5_000L, afterRecordedTerminal.lastEventTimestamp)
        assertNull(afterRecordedTerminal.liveProgressLabel)
    }
}
