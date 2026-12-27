package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.BotToolActivityKind
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.FailoverTimelineCopy
import com.agentflow.mobile.core.model.SecretRequestStatus
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import java.time.Instant
import java.time.ZoneId
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.OkHttpClient
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DeskRealtimeEventParserTest {

    @Test
    fun parsesTheGlobalStopEventInBothDirectionsAndIgnoresAMissingFlag() {
        fun frame(payload: String) = DeskRealtimeEventParser.parseFrame(
            """{"type":"events","events":[{"seq":7,"type":"bots.estop.updated","ts":1732901000000,"payload":$payload}]}""",
        )
        assertEquals(listOf(DeskRealtimeEvent.EstopChanged(true, 1732901000000)), frame("""{"estop":true}"""))
        assertEquals(listOf(DeskRealtimeEvent.EstopChanged(false, 1732901000000)), frame("""{"estop":false}"""))
        assertEquals(emptyList<DeskRealtimeEvent>(), frame("{}"))
    }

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
        assertEquals(BotMessagePhase.DONE, (events[3] as DeskRealtimeEvent.BotChatMessageTerminal).phase)
        assertTrue((events[3] as DeskRealtimeEvent.BotChatMessageTerminal).isTerminal)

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

    @Test
    fun parsesBotChatMessageWsPhasesIsFinalAndMissingPhaseFallback() {
        val frame = """
            {
              "type": "events",
              "events": [
                {
                  "seq": 1,
                  "type": "bot.chat.message",
                  "ts": 1732904000000,
                  "payload": {
                    "botId": "bot-1",
                    "conversationId": "conv-1",
                    "messageId": "m-user"
                  }
                },
                {
                  "seq": 2,
                  "type": "bot.chat.message",
                  "ts": 1732904001000,
                  "payload": {
                    "botId": "bot-1",
                    "conversationId": "conv-1",
                    "messageId": "m-asst",
                    "phase": "pass1",
                    "isFinal": false,
                    "contentRevision": 1
                  }
                },
                {
                  "seq": 3,
                  "type": "bot.chat.message",
                  "ts": 1732904002000,
                  "payload": {
                    "botId": "bot-1",
                    "conversationId": "conv-1",
                    "messageId": "m-asst",
                    "phase": "pass2",
                    "isFinal": false,
                    "contentRevision": 2
                  }
                },
                {
                  "seq": 4,
                  "type": "bot.chat.message",
                  "ts": 1732904003000,
                  "payload": {
                    "botId": "bot-1",
                    "conversationId": "conv-1",
                    "messageId": "m-asst",
                    "phase": "done",
                    "isFinal": true,
                    "contentRevision": 3
                  }
                },
                {
                  "seq": 5,
                  "type": "bot.chat.message",
                  "ts": 1732904004000,
                  "payload": {
                    "botId": "bot-1",
                    "conversationId": "conv-1",
                    "messageId": "m-future",
                    "phase": "future_phase",
                    "isFinal": true,
                    "contentRevision": 4
                  }
                }
              ]
            }
        """.trimIndent()

        val events = DeskRealtimeEventParser.parseFrame(frame)
            .map { it as DeskRealtimeEvent.BotChatMessageTerminal }
        assertEquals(5, events.size)

        assertEquals(BotMessagePhase.UNKNOWN, events[0].phase)
        assertNull(events[0].isFinal)
        assertFalse(events[0].isTerminal)

        assertEquals(BotMessagePhase.PASS1, events[1].phase)
        assertEquals(false, events[1].isFinal)
        assertEquals(1L, events[1].contentRevision)
        assertFalse(events[1].isTerminal)

        assertEquals(BotMessagePhase.PASS2, events[2].phase)
        assertEquals(false, events[2].isFinal)
        assertEquals(2L, events[2].contentRevision)
        assertFalse(events[2].isTerminal)

        assertEquals(BotMessagePhase.DONE, events[3].phase)
        assertEquals(true, events[3].isFinal)
        assertEquals(3L, events[3].contentRevision)
        assertTrue(events[3].isTerminal)

        assertEquals(BotMessagePhase.UNKNOWN, events[4].phase)
        assertEquals(true, events[4].isFinal)
        assertFalse(events[4].isTerminal)
    }

    @Test
    fun deskRealtimeClientResumesFromLastSeenSeqAndEmitsReconnectedAcrossDisconnects() = runBlocking {
        MockWebServer().use { server ->
            val subscribeFrames = CopyOnWriteArrayList<String>()

            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            webSocket.send("""{"type":"hello","protocolVersion":1,"seq":898}""")
                        }

                        override fun onMessage(webSocket: WebSocket, text: String) {
                            subscribeFrames.add(text)
                            webSocket.send(
                                """
                                {
                                  "type": "events",
                                  "events": [
                                    {
                                      "seq": 899,
                                      "type": "bot.chat.message",
                                      "ts": 1764755172000,
                                      "payload": {
                                        "botId": "bot-1",
                                        "conversationId": "conv-1",
                                        "messageId": "m-6",
                                        "phase": "done",
                                        "isFinal": true,
                                        "contentRevision": 1
                                      }
                                    }
                                  ]
                                }
                                """.trimIndent(),
                            )
                            webSocket.close(1000, "idle-drop")
                        }
                    },
                ),
            )
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            webSocket.send("""{"type":"hello","protocolVersion":1,"seq":901}""")
                        }

                        override fun onMessage(webSocket: WebSocket, text: String) {
                            subscribeFrames.add(text)
                            webSocket.send(
                                """
                                {
                                  "type": "events",
                                  "events": [
                                    {
                                      "seq": 900,
                                      "type": "bot.chat.message",
                                      "ts": 1764755180000,
                                      "payload": {
                                        "botId": "bot-1",
                                        "conversationId": "conv-1",
                                        "messageId": "m-8",
                                        "phase": "done",
                                        "isFinal": true,
                                        "contentRevision": 1
                                      }
                                    }
                                  ]
                                }
                                """.trimIndent(),
                            )
                            webSocket.send(
                                """{"type":"resync_required","reason":"retention_gap","requestedFromSeq":900,"minAvailableSeq":950,"headSeq":960}""",
                            )
                        }
                    },
                ),
            )

            val client = DeskRealtimeClient(
                httpClient = OkHttpClient(),
                initialReconnectDelayMs = 20L,
                maxReconnectDelayMs = 40L,
            )
            val baseUrl = server.url("/").toString().trimEnd('/')
            val collected = withTimeout(5_000L) {
                async { client.observeEvents(baseUrl, bearerToken = null).take(4).toList() }.await()
            }

            assertEquals(
                listOf(
                    """{"type":"subscribe","fromSeq":898}""",
                    """{"type":"subscribe","fromSeq":899}""",
                ),
                subscribeFrames.toList(),
            )
            assertEquals("m-6", (collected[0] as DeskRealtimeEvent.BotChatMessageTerminal).messageId)
            assertEquals("ws_reconnected", (collected[1] as DeskRealtimeEvent.Reconnected).reason)
            assertEquals("m-8", (collected[2] as DeskRealtimeEvent.BotChatMessageTerminal).messageId)
            assertEquals("retention_gap", (collected[3] as DeskRealtimeEvent.Reconnected).reason)
        }
    }

    @Test
    fun deskRealtimeClientAsksForARereadAndTakesTheServerSeqOnEveryResyncReason() = runBlocking {
        fun estop(seq: Long) =
            """{"type":"events","events":[{"seq":$seq,"type":"bots.estop.updated","ts":1764755172000,"payload":{"estop":true}}]}"""
        fun connection(
            helloSeq: Long,
            subscribeFrames: CopyOnWriteArrayList<String>,
            onSubscribe: (WebSocket) -> Unit,
        ) = MockResponse().withWebSocketUpgrade(
            object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) {
                    webSocket.send("""{"type":"hello","protocolVersion":1,"seq":$helloSeq}""")
                }

                override fun onMessage(webSocket: WebSocket, text: String) {
                    subscribeFrames.add(text)
                    onSubscribe(webSocket)
                }
            },
        )
        listOf(
            Triple(
                "gap",
                """{"type":"resync","reason":"gap","seq":140,"requestedFromSeq":100,"minAvailableSeq":120,"headSeq":140}""",
                140L,
            ),
            Triple("too_far_behind", """{"type":"resync","reason":"too_far_behind","seq":120}""", 120L),
            Triple(
                "server_restarted",
                """{"type":"resync","reason":"server_restarted","seq":10,"requestedFromSeq":100,"headSeq":10}""",
                10L,
            ),
        ).forEach { (reason, resync, serverSeq) ->
            MockWebServer().use { server ->
                val subscribeFrames = CopyOnWriteArrayList<String>()
                server.enqueue(
                    connection(100, subscribeFrames) { socket ->
                        socket.send(resync)
                        socket.send(estop(serverSeq + 1))
                        socket.close(1000, "idle-drop")
                    },
                )
                server.enqueue(connection(500, subscribeFrames) { socket -> socket.send(estop(501)) })
                val client = DeskRealtimeClient(
                    httpClient = OkHttpClient(),
                    initialReconnectDelayMs = 20L,
                    maxReconnectDelayMs = 40L,
                )

                val collected = withTimeout(5_000L) {
                    client.observeEvents(server.url("/").toString().trimEnd('/'), bearerToken = null).take(4).toList()
                }

                assertEquals(
                    listOf(reason, null, "ws_reconnected", null),
                    collected.map { (it as? DeskRealtimeEvent.Reconnected)?.reason },
                )
                assertEquals(
                    listOf(true, null, false, null),
                    collected.map { (it as? DeskRealtimeEvent.Reconnected)?.sameConnection },
                )
                assertEquals(
                    listOf("""{"type":"subscribe","fromSeq":100}""", """{"type":"subscribe","fromSeq":${serverSeq + 1}}"""),
                    subscribeFrames.toList(),
                )
            }
        }
        MockWebServer().use { server ->
            val subscribeFrames = CopyOnWriteArrayList<String>()
            server.enqueue(
                connection(100, subscribeFrames) { socket ->
                    socket.send("""{"type":"resync","reason":"projection_updated","seq":0}""")
                    socket.close(1000, "idle-drop")
                },
            )
            server.enqueue(connection(500, subscribeFrames) { socket -> socket.send(estop(501)) })
            val client = DeskRealtimeClient(
                httpClient = OkHttpClient(),
                initialReconnectDelayMs = 20L,
                maxReconnectDelayMs = 40L,
            )

            val collected = withTimeout(5_000L) {
                client.observeEvents(server.url("/").toString().trimEnd('/'), bearerToken = null).take(3).toList()
            }

            assertEquals(
                listOf("projection_updated", "ws_reconnected", null),
                collected.map { (it as? DeskRealtimeEvent.Reconnected)?.reason },
            )
            assertEquals(
                listOf(true, false, null),
                collected.map { (it as? DeskRealtimeEvent.Reconnected)?.sameConnection },
            )
            assertEquals(
                listOf("""{"type":"subscribe","fromSeq":100}""", """{"type":"subscribe","fromSeq":100}"""),
                subscribeFrames.toList(),
            )
        }
    }

    @Test
    fun parsesSessionUpdatedAgentItemCompletedAndNestedTurnIdOnAgentTurnCompleted() {
        val raw = """
            {
              "type": "events",
              "events": [
                {
                  "seq": 922,
                  "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                  "type": "agent.item.completed",
                  "ts": "2026-12-03T11:49:41.265305Z",
                  "payload": {
                    "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                    "item": {
                      "id": "4628b85a-1c3d-417e-a422-902c72c2bdf2",
                      "kind": "assistant_message",
                      "status": "completed",
                      "text": "완료",
                      "fileEvidence": { "files": [], "truncated": false }
                    }
                  }
                },
                {
                  "seq": 923,
                  "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                  "type": "agent.turn.completed",
                  "ts": "2026-12-03T11:49:41.265342Z",
                  "payload": {
                    "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                    "turn": {
                      "id": "72e5c2a4-f419-496c-8d53-ae80babd4c03",
                      "status": "completed"
                    }
                  }
                },
                {
                  "seq": 924,
                  "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                  "type": "session.updated",
                  "ts": "2026-12-03T11:49:41.265371Z",
                  "payload": {
                    "session": {
                      "id": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                      "status": "idle"
                    }
                  }
                }
              ]
            }
        """.trimIndent()

        val events = DeskRealtimeEventParser.parseFrame(raw, fallbackNowMs = 100L)
        assertEquals(3, events.size)

        val itemCompleted = events[0] as DeskRealtimeEvent.SessionUpdated
        assertEquals("ff9e4068-5639-4b2b-91d9-12c9cad17a65", itemCompleted.sessionId)
        assertEquals(null, itemCompleted.status)

        val turnCompleted = events[1] as DeskRealtimeEvent.AgentTurnTerminal
        assertEquals("ff9e4068-5639-4b2b-91d9-12c9cad17a65", turnCompleted.sessionId)
        assertEquals("72e5c2a4-f419-496c-8d53-ae80babd4c03", turnCompleted.turnId)
        assertEquals("completed", turnCompleted.status)

        val sessionUpdated = events[2] as DeskRealtimeEvent.SessionUpdated
        assertEquals("ff9e4068-5639-4b2b-91d9-12c9cad17a65", sessionUpdated.sessionId)
        assertEquals("idle", sessionUpdated.status)
        assertTrue(sessionUpdated.isTerminal)
    }

    @Test
    fun parsesSessionWorkItemsUpdatedFromPayloadAndEnvelope() {
        val raw = """
            {
              "type": "events",
              "events": [
                {
                  "seq": 930,
                  "type": "session.work_items.updated",
                  "ts": 1732902000000,
                  "payload": {
                    "sessionId": "sess-wi-1"
                  }
                },
                {
                  "seq": 931,
                  "sessionId": "sess-wi-2",
                  "type": "session.work_items.updated",
                  "ts": 1732902005000,
                  "payload": {}
                },
                {
                  "seq": 932,
                  "type": "session.work_items.updated",
                  "ts": 1732902006000,
                  "payload": {}
                }
              ]
            }
        """.trimIndent()

        val events = DeskRealtimeEventParser.parseFrame(raw, fallbackNowMs = 100L)
        assertEquals(2, events.size)
        val first = events[0] as DeskRealtimeEvent.SessionWorkItemsUpdated
        val second = events[1] as DeskRealtimeEvent.SessionWorkItemsUpdated
        assertEquals("sess-wi-1", first.sessionId)
        assertEquals("sess-wi-2", second.sessionId)
    }

    @Test
    fun parsesSecretRequestUpdatesAndIgnoresUnknownStatusesAndMissingIds() {
        fun frame(payload: String) = DeskRealtimeEventParser.parseFrame(
            """{"type":"events","events":[{"seq":9,"sessionId":"s1","type":"session.secret_request.updated","ts":1732901000000,"payload":$payload}]}""",
        )
        SecretRequestStatus.entries.forEach { status ->
            assertEquals(
                listOf(DeskRealtimeEvent.SessionSecretRequestUpdated("s1", "sr_1", status, 1732901000000)),
                frame("""{"sessionId":"s1","requestId":"sr_1","status":"${status.wire}","updatedAt":"x"}"""),
            )
        }
        assertEquals(emptyList<DeskRealtimeEvent>(), frame("""{"sessionId":"s1","requestId":"sr_1","status":"someday"}"""))
        assertEquals(emptyList<DeskRealtimeEvent>(), frame("""{"sessionId":"s1","status":"saved"}"""))
    }

    @Test
    fun parsesToolApprovalChangesFromPayloadAndEnvelope() {
        val raw = """
            {
              "type": "events",
              "events": [
                {
                  "seq": 940,
                  "sessionId": "sess-ta-1",
                  "type": "session.tool_approval.requested",
                  "ts": 1732902000000,
                  "payload": {
                    "approvalId": "ta-1",
                    "sessionId": "sess-ta-1",
                    "provider": "never-seen-provider",
                    "status": "pending"
                  }
                },
                {
                  "seq": 941,
                  "sessionId": "sess-ta-2",
                  "type": "session.tool_approval.resolved",
                  "ts": 1732902005000,
                  "payload": {}
                },
                {
                  "seq": 942,
                  "type": "session.tool_approval.resolved",
                  "ts": 1732902006000,
                  "payload": {}
                }
              ]
            }
        """.trimIndent()

        assertEquals(
            listOf(
                DeskRealtimeEvent.SessionToolApprovalsChanged("sess-ta-1", 1_732_902_000_000L),
                DeskRealtimeEvent.SessionToolApprovalsChanged("sess-ta-2", 1_732_902_005_000L),
            ),
            DeskRealtimeEventParser.parseFrame(raw, fallbackNowMs = 100L),
        )
    }

    @Test
    fun parsesCrossDeviceSyncEventsAndDropsEventsMissingRequiredIds() {
        val raw = """
            {
              "type": "events",
              "events": [
                {"type":"agent.item.started","ts":10,"payload":{"sessionId":"s-q","item":{"kind":"user_question"}}},
                {"type":"agent.item.completed","ts":11,"payload":{"sessionId":"s-q","item":{"kind":"user_question"}}},
                {"type":"session.request.responded","ts":12,"payload":{"sessionId":"s-q","requestId":"req-1"}},
                {"type":"session.deleted","ts":13,"payload":{"sessionId":"s-del","projectId":"p-1"}},
                {"type":"inbox.created","ts":14,"payload":{"item":{"id":"ib-1","status":"open"}}},
                {"type":"inbox.updated","ts":15,"payload":{"id":"ib-1","status":"resolved"}},
                {"type":"inbox.retried","ts":16,"payload":{"id":"ib-2","status":"open"}},
                {"type":"bot.memory.changed","ts":17,"payload":{"botId":"b-1","noteId":"n-1"}},
                {"type":"bot.dashboard.previewed","ts":18,"payload":{"botId":"b-1"}},
                {"type":"bot.dashboard.confirmed","ts":19,"payload":{}},
                {"type":"schedule.updated","ts":20,"payload":{"action":"routine_updated","botId":"b-1","routineId":"r-1"}},
                {"type":"bot.routine.deleted","ts":21,"payload":{"botId":"b-1","routineId":"r-1"}},
                {"type":"automation.updated","ts":22,"payload":{"automationId":"a-1","projectId":"p-1"}},
                {"type":"workflow.run.cancelled","ts":23,"payload":{"botId":"b-1","workflowId":"w-1","workflowRunId":"wr-1"}},
                {"type":"project.updated","ts":24,"payload":{"project":{"id":"p-1"}}},
                {"type":"settings.updated","ts":25,"payload":{}},
                {"type":"providers.updated","ts":26,"payload":{"reason":"never-seen-provider-added"}}
              ]
            }
        """.trimIndent()

        assertEquals(
            listOf(
                DeskRealtimeEvent.SessionUpdated("s-q", null, 10_000L),
                DeskRealtimeEvent.SessionUpdated("s-q", null, 11_000L),
                DeskRealtimeEvent.SessionUpdated("s-q", null, 12_000L),
                DeskRealtimeEvent.SessionDeleted("s-del", "p-1", 13_000L),
                DeskRealtimeEvent.InboxChanged("ib-1", "open", "inbox.created", 14_000L),
                DeskRealtimeEvent.InboxChanged("ib-1", "resolved", "inbox.updated", 15_000L),
                DeskRealtimeEvent.InboxChanged("ib-2", "open", "inbox.retried", 16_000L),
                DeskRealtimeEvent.BotMemoryChanged("b-1", "n-1", "bot.memory.changed", 17_000L),
                DeskRealtimeEvent.BotDashboardChanged("b-1", "bot.dashboard.previewed", 18_000L),
                DeskRealtimeEvent.ScheduleUpdated("routine_updated", "b-1", "r-1", null, 20_000L),
                DeskRealtimeEvent.BotRoutineChanged("b-1", "r-1", "bot.routine.deleted", 21_000L),
                DeskRealtimeEvent.AutomationChanged("a-1", null, "p-1", "automation.updated", 22_000L),
                DeskRealtimeEvent.WorkflowChanged("b-1", "w-1", "wr-1", "workflow.run.cancelled", 23_000L),
                DeskRealtimeEvent.ProjectUpdated("p-1", 24_000L),
                DeskRealtimeEvent.SettingsUpdated(25_000L),
                DeskRealtimeEvent.ProvidersUpdated("never-seen-provider-added", 26_000L),
            ),
            DeskRealtimeEventParser.parseFrame(raw, fallbackNowMs = 100L),
        )
    }

    @Test
    fun parsesBotApprovalLifecycleEvents() {
        val raw = """
            {
              "type": "events",
              "events": [
                { "seq": 950, "type": "bot.approval.created", "ts": 1732903000000, "payload": { "approvalId": "apr-1" } },
                { "seq": 951, "type": "bot.approval.approved", "ts": 1732903001000, "payload": { "approvalId": "apr-1" } },
                { "seq": 952, "type": "bot.approval.denied", "ts": 1732903002000, "payload": { "approvalId": "apr-2" } },
                { "seq": 953, "type": "bot.approval.consumed", "ts": 1732903003000, "payload": { "approvalId": "apr-3" } }
              ]
            }
        """.trimIndent()

        assertEquals(
            listOf(
                DeskRealtimeEvent.BotApprovalsChanged(1_732_903_000_000L),
                DeskRealtimeEvent.BotApprovalsChanged(1_732_903_001_000L),
                DeskRealtimeEvent.BotApprovalsChanged(1_732_903_002_000L),
                DeskRealtimeEvent.BotApprovalsChanged(1_732_903_003_000L),
            ),
            DeskRealtimeEventParser.parseFrame(raw, fallbackNowMs = 100L),
        )
    }

    @Test
    fun providerFailoverLinesFollowTheServerReasonAndFallBackToSafeNames() {
        val now = Instant.parse("2026-12-27T03:00:00Z").toEpochMilli()
        fun line(reason: String, from: String, to: String, resetsAt: String = "null"): String {
            val event = DeskRealtimeEventParser.parseFrame(
                """{"type":"events","events":[{"seq":1,"type":"provider.failover","ts":1,"payload":{"scope":"session","targetId":"s1","reason":"$reason","from":$from,"to":$to,"resetsAt":$resetsAt}}]}""",
            ).single() as DeskRealtimeEvent.ProviderFailover
            return FailoverTimelineCopy.line(event, now, ZoneId.of("Asia/Seoul"))
        }
        val home = """{"provider":"claude","accountId":"a1","accountLabel":"집 계정"}"""
        val work = """{"provider":"claude","accountId":"a2","accountLabel":"회사"}"""

        assertEquals("집 계정 한도 도달 → 회사로 이어서 실행", line("usage_limit_reached", home, work))
        assertEquals("집 계정 한도 도달 → 회사로 이어서 실행", line("usage_limit_reached_next_turn_reseed", home, work))
        assertEquals("회사 한도 임박 → 집 계정으로 이어서 실행", line("proactive_threshold", work, home))
        assertEquals("집 계정 사용 불가 → 회사로 이어서 실행", line("account_unavailable_fallback", home, work))
        assertEquals("집 계정 다시 확인 → 회사로 이어서 실행", line("reseed_target_revalidated", home, work))
        assertEquals("집 계정 → 회사로 이어서 실행", line("something_new", home, work))
        assertEquals(
            "a1 한도 도달 → claude로 이어서 실행",
            line("usage_limit_reached", """{"provider":"claude","accountId":"a1","accountLabel":"  "}""", """{"provider":"claude","accountId":" ","accountLabel":null}"""),
        )
        assertEquals("계정 한도 도달 → 계정으로 이어서 실행", line("usage_limit_reached", "{}", "{}"))

        assertEquals("집 계정 한도 도달 · 전환할 계정 없음 · 14:30 초기화", line("all_exhausted", home, "null", "\"2026-12-27T05:30:00Z\""))
        assertEquals("집 계정 한도 도달 · 전환할 계정 없음 · 12월 28일 00:10 초기화", line("all_exhausted", home, "null", "\"2026-12-27T15:10:00Z\""))
        assertEquals("집 계정 한도 도달 · 전환할 계정 없음", line("all_exhausted", home, "null", "\"soon\""))
    }
}
