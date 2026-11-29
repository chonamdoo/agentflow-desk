package com.agentflow.mobile.core.agui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ProgressHeartbeatGuardTest {

    @Test
    fun parsesAgentTurnBotChatAndRoomProgressEvents() {
        val turnRaw = """
            {
              "type": "agent.turn.progress",
              "ts": 1732900010000,
              "payload": {
                "sessionId": "sess-1",
                "turnId": "turn-42",
                "label": "도구 출력 분석 중 (40초)",
                "phase": "tool",
                "heartbeat": true,
                "hasOutput": true
              }
            }
        """.trimIndent()
        val turnEvent = AgUiEventParser.parse(turnRaw) as AgUiEvent.TurnProgress
        assertEquals("sess-1", turnEvent.sessionId)
        assertEquals("turn-42", turnEvent.turnId)
        assertEquals("도구 출력 분석 중 (40초)", turnEvent.label)
        assertEquals("tool", turnEvent.phase)
        assertTrue(turnEvent.heartbeat)
        assertTrue(turnEvent.hasOutput)
        assertEquals(1732900010000L, turnEvent.timestamp)

        val botRaw = """
            {
              "type": "bot.chat.progress",
              "timestamp": 1732900020000,
              "botId": "bot-deep",
              "conversationId": "conv-1",
              "messageId": "msg-9",
              "phase": "thinking",
              "label": "요구사항을 재구성하는 중",
              "heartbeat": true,
              "hasOutput": false
            }
        """.trimIndent()
        val botEvent = AgUiEventParser.parse(botRaw) as AgUiEvent.BotChatProgress
        assertEquals("bot-deep", botEvent.botId)
        assertEquals("conv-1", botEvent.conversationId)
        assertEquals("msg-9", botEvent.messageId)
        assertEquals("요구사항을 재구성하는 중", botEvent.label)
        assertFalse(botEvent.hasOutput)

        val roomRaw = """
            {
              "type": "room.progress",
              "ts": 1732900030000,
              "payload": {
                "roomId": "room-1",
                "chainId": "chain-7",
                "botId": "bot-a",
                "displayName": "설계 봇",
                "provider": "claude",
                "model": "claude-sonnet-4",
                "hop": 2,
                "maxHops": 4,
                "phase": "writing",
                "label": "설계 봇이 결론을 정리하는 중",
                "heartbeat": true,
                "hasOutput": true
              }
            }
        """.trimIndent()
        val roomEvent = AgUiEventParser.parse(roomRaw) as AgUiEvent.RoomProgress
        assertEquals("room-1", roomEvent.roomId)
        assertEquals("chain-7", roomEvent.chainId)
        assertEquals("bot-a", roomEvent.botId)
        assertEquals("설계 봇", roomEvent.displayName)
        assertEquals("claude", roomEvent.provider)
        assertEquals("claude-sonnet-4", roomEvent.model)
        assertEquals(2, roomEvent.hop)
        assertEquals(4, roomEvent.maxHops)
        assertEquals("설계 봇이 결론을 정리하는 중", roomEvent.label)
    }

    @Test
    fun activeHeartbeatRefreshesActivityTimestampAndLiveLabel() {
        var state = AgUiStateReducer.reduce(
            AgUiStreamState(),
            AgUiEvent.RunStarted(threadId = "t1", runId = "turn-1", timestamp = 10_000L),
        )
        state = AgUiStateReducer.reduce(
            state,
            AgUiEvent.TurnProgress(
                sessionId = "s1",
                turnId = "turn-1",
                label = "테스트 결과를 검증하는 중 (50초)",
                phase = "tool",
                heartbeat = true,
                hasOutput = true,
                timestamp = 60_000L,
            ),
        )
        assertTrue(state.isRunning)
        assertEquals(60_000L, state.lastEventTimestamp)
        assertEquals("테스트 결과를 검증하는 중 (50초)", state.liveProgressLabel)
        assertEquals("tool", state.liveProgressPhase)
    }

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

    @Test
    fun ignoresHeartbeatsWhileIdleAndIgnoresDistinctTurnIdAfterRunFinishedOrError() {
        val idle = AgUiStreamState()
        val afterIdleTurn = AgUiStateReducer.reduce(
            idle,
            AgUiEvent.TurnProgress(
                sessionId = "s1",
                turnId = "turn-idle",
                label = "시작 전 하트비트",
                phase = "thinking",
                heartbeat = true,
                hasOutput = false,
                timestamp = 9_000L,
            ),
        )
        assertEquals(0L, afterIdleTurn.lastEventTimestamp)
        assertNull(afterIdleTurn.liveProgressLabel)
        assertFalse(afterIdleTurn.isRunning)

        val afterIdleBot = AgUiStateReducer.reduce(
            idle,
            AgUiEvent.BotChatProgress(
                botId = "bot-1",
                conversationId = "c1",
                messageId = "m-idle",
                phase = "thinking",
                label = "유휴 봇 하트비트",
                heartbeat = true,
                hasOutput = false,
                timestamp = 9_500L,
            ),
        )
        assertEquals(0L, afterIdleBot.lastEventTimestamp)
        assertNull(afterIdleBot.liveProgressLabel)

        val afterIdleRoom = AgUiStateReducer.reduce(
            idle,
            AgUiEvent.RoomProgress(
                roomId = "room-1",
                chainId = "chain-1",
                botId = "bot-a",
                displayName = "봇 A",
                label = "유휴 룸 하트비트",
                timestamp = 9_900L,
            ),
        )
        assertEquals(0L, afterIdleRoom.lastEventTimestamp)
        assertNull(afterIdleRoom.liveProgressLabel)

        var finished = AgUiStateReducer.reduce(
            AgUiStreamState(),
            AgUiEvent.RunStarted(threadId = "t1", runId = "run-agui-1", timestamp = 10_000L),
        )
        finished = AgUiStateReducer.reduce(
            finished,
            AgUiEvent.RunFinished(
                threadId = "t1",
                runId = "run-agui-1",
                outcome = AgUiRunOutcome.SUCCESS,
                timestamp = 20_000L,
            ),
        )
        val afterDistinctTurnLate = AgUiStateReducer.reduce(
            finished,
            AgUiEvent.TurnProgress(
                sessionId = "s1",
                turnId = "server-turn-different-id",
                label = "다른 turnId의 뒤늦은 하트비트",
                phase = "tool",
                heartbeat = true,
                hasOutput = true,
                timestamp = 35_000L,
            ),
        )
        assertEquals(20_000L, afterDistinctTurnLate.lastEventTimestamp)
        assertNull(afterDistinctTurnLate.liveProgressLabel)
        assertFalse(afterDistinctTurnLate.isRunning)

        var errored = AgUiStateReducer.reduce(
            AgUiStreamState(),
            AgUiEvent.RunStarted(threadId = "t1", runId = "run-agui-2", timestamp = 10_000L),
        )
        errored = AgUiStateReducer.reduce(
            errored,
            AgUiEvent.RunError(
                threadId = "t1",
                runId = "run-agui-2",
                message = "실패",
                timestamp = 22_000L,
            ),
        )
        val afterDistinctTurnErr = AgUiStateReducer.reduce(
            errored,
            AgUiEvent.TurnProgress(
                sessionId = "s1",
                turnId = "server-turn-err-other",
                label = "실패 후 다른 turnId 하트비트",
                phase = "thinking",
                heartbeat = true,
                hasOutput = false,
                timestamp = 40_000L,
            ),
        )
        assertEquals(22_000L, afterDistinctTurnErr.lastEventTimestamp)
        assertNull(afterDistinctTurnErr.liveProgressLabel)
        assertFalse(afterDistinctTurnErr.isRunning)
    }
}
