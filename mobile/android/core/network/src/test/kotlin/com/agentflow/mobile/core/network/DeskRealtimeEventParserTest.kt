package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.BotToolActivityKind
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DeskRealtimeEventParserTest {

    @Test
    fun parsesVerbatimR1RoomRealtimeEventsAndCanonicalPlusLegacyAliases() {
        val frame = """
            {
              "type": "events",
              "events": [
                {
                  "seq": 101,
                  "type": "room.message",
                  "ts": 1732901000000,
                  "payload": {
                    "roomId": "room-1",
                    "chainId": "chain-1",
                    "state": "TURN_ACTIVE",
                    "turnSeq": 2,
                    "message": {
                      "messageId": "rmsg-u1",
                      "msgId": "rmsg-u1",
                      "roomId": "room-1",
                      "senderRole": "user",
                      "originClass": "owner",
                      "senderBotId": null,
                      "authorRef": "owner",
                      "content": "@design-bot 시안을 검토해줘",
                      "bodyText": "@design-bot 시안을 검토해줘",
                      "hop": 0,
                      "turnSeq": 1,
                      "seqOrder": 1,
                      "status": "done",
                      "createdAt": 1732900999000
                    }
                  }
                },
                {
                  "seq": 102,
                  "type": "room.message",
                  "ts": 1732901005000,
                  "payload": {
                    "roomId": "room-1",
                    "chainId": "chain-1",
                    "state": "TURN_ACTIVE",
                    "turnSeq": 3,
                    "message": {
                      "messageId": "rmsg-b1",
                      "msgId": "rmsg-b1",
                      "roomId": "room-1",
                      "senderRole": "assistant",
                      "originClass": "bot",
                      "senderBotId": "bot-design",
                      "authorRef": "bot-design",
                      "content": "레이아웃 간격을 정리했습니다.",
                      "bodyText": "레이아웃 간격을 정리했습니다.",
                      "hop": 1,
                      "turnSeq": 2,
                      "seqOrder": 2,
                      "handoffTo": "bot-qa",
                      "handoffSummary": "회귀 확인 요청",
                      "inRoomHandoff": true,
                      "provider": "claude",
                      "model": "claude-sonnet-4",
                      "status": "done",
                      "createdAt": 1732901005000
                    }
                  }
                },
                {
                  "seq": 103,
                  "type": "room.updated",
                  "ts": 1732901010000,
                  "payload": {
                    "roomId": "room-1",
                    "name": "UI 점검 방",
                    "mode": "custom_consensus",
                    "state": "TURN_ACTIVE",
                    "turnOwner": "bot-qa",
                    "turnSeq": 4,
                    "hopCount": 2,
                    "hops": 2,
                    "maxHops": 6,
                    "activeChainId": "chain-1",
                    "members": ["bot-design", "bot-qa", "bot-review"]
                  }
                },
                {
                  "seq": 104,
                  "type": "room.progress",
                  "ts": 1732901015000,
                  "payload": {
                    "roomId": "room-1",
                    "chainId": "chain-1",
                    "botId": "bot-qa",
                    "displayName": "QA 봇",
                    "provider": "codex",
                    "model": "gpt-5.1",
                    "hop": 2,
                    "maxHops": 6,
                    "phase": "tool",
                    "label": "테스트 스위트를 실행하는 중",
                    "heartbeat": true,
                    "hasOutput": false
                  }
                },
                {
                  "seq": 105,
                  "type": "room.completed",
                  "ts": 1732901020000,
                  "payload": {
                    "roomId": "room-1",
                    "chainId": "chain-1",
                    "state": "COMPLETED",
                    "turnSeq": 5,
                    "hopCount": 2,
                    "hops": 2
                  }
                },
                {
                  "seq": 106,
                  "type": "room.halted_loop",
                  "ts": 1732901025000,
                  "payload": {
                    "roomId": "room-2",
                    "chainId": "chain-2",
                    "reason": "duplicate_edge:a->b",
                    "haltReason": "duplicate_edge:a->b"
                  }
                }
              ]
            }
        """.trimIndent()

        val events = DeskRealtimeEventParser.parseFrame(frame)
        assertEquals(6, events.size)

        val userMsg = (events[0] as DeskRealtimeEvent.RoomMessageReceived).message
        assertEquals("rmsg-u1", userMsg.messageId)
        assertTrue(userMsg.isUser)
        assertNull(userMsg.senderBotId)

        val botMsg = (events[1] as DeskRealtimeEvent.RoomMessageReceived).message
        assertEquals("rmsg-b1", botMsg.messageId)
        assertEquals("bot-design", botMsg.senderBotId)
        assertEquals("claude · claude-sonnet-4", botMsg.providerModelBadge)
        assertEquals("bot-qa", botMsg.handoffTo)
        assertTrue(botMsg.inRoomHandoff)

        val updated = events[2] as DeskRealtimeEvent.RoomUpdated
        assertEquals("custom_consensus", updated.mode)
        assertEquals(3, updated.members?.size)
        assertEquals(2, updated.hopCount)

        val progress = (events[3] as DeskRealtimeEvent.RoomProgressReceived).progress
        assertEquals("QA 봇", progress.displayName)
        assertEquals("codex · gpt-5.1", progress.providerModelBadge)
        assertEquals("테스트 스위트를 실행하는 중", progress.label)

        val completed = events[4] as DeskRealtimeEvent.RoomCompleted
        assertEquals("COMPLETED", completed.state)
        assertEquals("chain-1", completed.chainId)

        val halted = events[5] as DeskRealtimeEvent.RoomHalted
        assertEquals("room-2", halted.roomId)
        assertEquals("HALTED_LOOP", halted.state)
        assertEquals("duplicate_edge:a->b", halted.reason)
    }

    @Test
    fun parsesProgressAndTerminalEventsAndBuildsWsUrl() {
        val frame = """
            {
              "type": "events",
              "events": [
                {
                  "seq": 1,
                  "sessionId": "sess-9",
                  "type": "agent.turn.progress",
                  "ts": 1732902000000,
                  "payload": {
                    "sessionId": "sess-9",
                    "turnId": "turn-9",
                    "label": "코드 변경을 분석하는 중",
                    "phase": "thinking",
                    "heartbeat": true,
                    "hasOutput": false
                  }
                },
                {
                  "seq": 2,
                  "type": "agent.turn.completed",
                  "ts": 1732902010000,
                  "payload": { "sessionId": "sess-9", "turnId": "turn-9" }
                },
                {
                  "seq": 3,
                  "type": "bot.chat.progress",
                  "ts": 1732902020000,
                  "payload": {
                    "botId": "bot-1",
                    "conversationId": "c1",
                    "messageId": "m1",
                    "phase": "writing",
                    "label": "답변을 작성하는 중",
                    "heartbeat": true,
                    "hasOutput": true
                  }
                },
                {
                  "seq": 4,
                  "type": "bot.chat.message",
                  "ts": 1732902030000,
                  "payload": {
                    "botId": "bot-1",
                    "conversationId": "c1",
                    "messageId": "m1",
                    "phase": "done"
                  }
                }
              ]
            }
        """.trimIndent()

        val events = DeskRealtimeEventParser.parseFrame(frame)
        assertEquals(4, events.size)
        assertTrue(events[0] is DeskRealtimeEvent.AgentTurnProgress)
        assertEquals("completed", (events[1] as DeskRealtimeEvent.AgentTurnTerminal).status)
        assertTrue(events[2] is DeskRealtimeEvent.BotChatProgress)
        assertEquals("done", (events[3] as DeskRealtimeEvent.BotChatMessageTerminal).phase)

        val client = DeskRealtimeClient(OkHttpClient())
        assertEquals("wss://desk.tail9f.ts.net/ws", client.buildWebSocketUrl("https://desk.tail9f.ts.net/api"))
        assertEquals("ws://127.0.0.1:4310/ws", client.buildWebSocketUrl("http://127.0.0.1:4310"))
    }

    @Test
    fun parsesRoomMessageToolEventsAndLegacyToolCallsWithEnvelopeFilteringAndDedup() {
        val frame = """
            {
              "type": "events",
              "events": [
                {
                  "seq": 201,
                  "type": "room.message",
                  "ts": 1732903000000,
                  "payload": {
                    "roomId": "room-tools",
                    "message": {
                      "messageId": "rmsg-tools-1",
                      "senderRole": "assistant",
                      "senderBotId": "bot-dev",
                      "content": "검토 완료",
                      "toolEvents": [
                        null,
                        { "kind": "skill", "name": "qa-summary", "detail": "req-1" },
                        { "kind": "skill", "name": "qa-summary", "detail": "req-1" },
                        { "kind": "collaboration", "name": "design-bot", "detail": "UI 검토" },
                        { "tool": "bot_handoff", "summary": "{\"kind\":\"outgoing\",\"mode\":\"delegate\",\"peerBotName\":\"design-bot\"}" },
                        { "tool": "bot_call_delegate", "name": "bot_call_delegate" },
                        { "kind": "tool", "name": "read_file", "detail": "README.md" }
                      ]
                    }
                  }
                },
                {
                  "seq": 202,
                  "type": "room.message",
                  "ts": 1732903005000,
                  "payload": {
                    "roomId": "room-tools",
                    "message": {
                      "messageId": "rmsg-tools-2",
                      "senderRole": "assistant",
                      "senderBotId": "bot-legacy",
                      "content": "레거시 도구 호출",
                      "toolEvents": null,
                      "toolCalls": [
                        { "tool": "run_shell", "actionClass": "exec", "summary": "git status", "status": "done" },
                        { "tool": "run_shell", "actionClass": "exec", "summary": "git status", "status": "done" }
                      ]
                    }
                  }
                }
              ]
            }
        """.trimIndent()

        val events = DeskRealtimeEventParser.parseFrame(frame)
        assertEquals(2, events.size)

        val modern = (events[0] as DeskRealtimeEvent.RoomMessageReceived).message
        assertEquals(3, modern.toolEvents.size)
        assertEquals(BotToolActivityKind.SKILL, modern.toolEvents[0].kind)
        assertEquals("스킬 · qa-summary", modern.toolEvents[0].badgeLabelKo)
        assertEquals(BotToolActivityKind.BOT, modern.toolEvents[1].kind)
        assertEquals("협업 · @design-bot", modern.toolEvents[1].badgeLabelKo)
        assertEquals(BotToolActivityKind.TOOL, modern.toolEvents[2].kind)
        assertEquals("도구 · read_file", modern.toolEvents[2].badgeLabelKo)

        val legacy = (events[1] as DeskRealtimeEvent.RoomMessageReceived).message
        assertEquals(1, legacy.toolEvents.size)
        assertEquals(BotToolActivityKind.TOOL, legacy.toolEvents[0].kind)
        assertEquals("도구 · run_shell", legacy.toolEvents[0].badgeLabelKo)
        assertEquals("git status", legacy.toolEvents[0].detail)
    }
}
