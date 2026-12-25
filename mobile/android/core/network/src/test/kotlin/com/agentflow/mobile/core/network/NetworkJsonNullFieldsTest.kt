package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.BotChatMessageDto
import com.agentflow.mobile.core.network.dto.BotChatMessagesResponseDto
import com.agentflow.mobile.core.network.dto.BotDto
import com.agentflow.mobile.core.network.dto.RoomDto
import com.agentflow.mobile.core.network.dto.RoomMessageDto
import com.agentflow.mobile.core.network.dto.RoomReplyTargetDto
import com.agentflow.mobile.core.network.dto.SendRoomMessageRequestDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkJsonNullFieldsTest {

    private val json = NetworkModule.provideJson()

    @Test
    fun roomMessageWithNullHopAndStatusFallsBackToDefaults() {
        val payload = """
            {"messageId":"msg-u1","roomId":"room-1","senderRole":"user","content":"hi",
             "hop":null,"seqOrder":0,"status":null,"taint":0,"toolEvents":[],"turnSeq":1}
        """.trimIndent()

        val dto = json.decodeFromString(RoomMessageDto.serializer(), payload)

        assertEquals(null, dto.hop)
        assertEquals(null, dto.status)
        assertEquals(1, dto.turnSeq)
        assertEquals("hi", dto.content)
    }

    @Test
    fun botChatMessageDtoParsesPhaseIsFinalAndIgnoresUnknownKeys() {
        val payload = """
            {
              "ok": true,
              "botId": "bot-1",
              "conversationId": "conv-1",
              "futureEnvelopeField": 42,
              "messages": [
                {
                  "messageId": "m-done",
                  "conversationId": "conv-1",
                  "botId": "bot-1",
                  "seq": 2,
                  "role": "assistant",
                  "content": "결과 실행 중…",
                  "contentRevision": 4,
                  "phase": "done",
                  "isFinal": true,
                  "unknownRowField": "ignored"
                },
                {
                  "messageId": "m-pass2",
                  "conversationId": "conv-1",
                  "botId": "bot-1",
                  "seq": 3,
                  "role": "assistant",
                  "content": "2단계 작성 중",
                  "contentRevision": 3,
                  "phase": "pass2",
                  "isFinal": false
                },
                {
                  "messageId": "m-legacy",
                  "conversationId": "conv-1",
                  "botId": "bot-1",
                  "seq": 4,
                  "role": "assistant",
                  "content": "구 서버 응답"
                }
              ]
            }
        """.trimIndent()

        val response = json.decodeFromString(BotChatMessagesResponseDto.serializer(), payload)
        assertEquals("conv-1", response.conversationId)
        assertEquals(3, response.messages.size)
        assertEquals("done", response.messages[0].phase)
        assertTrue(response.messages[0].isFinal == true)
        assertEquals("pass2", response.messages[1].phase)
        assertFalse(response.messages[1].isFinal == true)
        assertNull(response.messages[2].phase)
        assertNull(response.messages[2].isFinal)

        val single = json.decodeFromString(
            BotChatMessageDto.serializer(),
            """{"messageId":"m-x","conversationId":"c1","phase":"pending","isFinal":false,"extra":true}""",
        )
        assertEquals("pending", single.phase)
        assertEquals(false, single.isFinal)
    }

    @Test
    fun sendRoomMessageSerializesReplyTargetForBotAllAndOmitsAuto() {
        val botEncoded = json.encodeToString(
            SendRoomMessageRequestDto.serializer(),
            SendRoomMessageRequestDto(
                clientMessageId = "send-1",
                roomSendScope = "a".repeat(64),
                content = "설계 검토 부탁",
                replyTarget = RoomReplyTargetDto(mode = "bot", botId = "bot-design"),
            ),
        )
        val botObj = json.parseToJsonElement(botEncoded).jsonObject
        assertEquals("send-1", botObj["clientMessageId"]?.jsonPrimitive?.content)
        assertEquals("a".repeat(64), botObj["roomSendScope"]?.jsonPrimitive?.content)
        val botTarget = botObj["replyTarget"]!!.jsonObject
        assertEquals("bot", botTarget["mode"]?.jsonPrimitive?.content)
        assertEquals("bot-design", botTarget["botId"]?.jsonPrimitive?.content)

        val allEncoded = json.encodeToString(
            SendRoomMessageRequestDto.serializer(),
            SendRoomMessageRequestDto(
                clientMessageId = "send-1",
                roomSendScope = "a".repeat(64),
                content = "모두 의견 주세요",
                replyTarget = RoomReplyTargetDto(mode = "all"),
            ),
        )
        val allObj = json.parseToJsonElement(allEncoded).jsonObject
        val allTarget = allObj["replyTarget"]!!.jsonObject
        assertEquals("all", allTarget["mode"]?.jsonPrimitive?.content)
        assertFalse(allTarget.containsKey("botId"))

        val autoEncoded = json.encodeToString(
            SendRoomMessageRequestDto.serializer(),
            SendRoomMessageRequestDto(
                clientMessageId = "send-1",
                roomSendScope = "a".repeat(64),
                content = "자동 라우팅",
                replyTarget = null,
            ),
        )
        val autoObj = json.parseToJsonElement(autoEncoded).jsonObject
        assertFalse(autoObj.containsKey("replyTarget"))
    }

    @Test
    fun roomWorkspaceDurationMsAndBotWriteModeDecodeBackwardCompatibly() {
        val roomDto = json.decodeFromString(
            RoomDto.serializer(),
            """
            {
              "roomId": "room-w1",
              "name": "협업 룸",
              "workspacePath": "/tmp/workspaces/room-w1",
              "workspaceLabel": "room-w1",
              "messages": [
                {"messageId": "m1", "roomId": "room-w1", "senderRole": "assistant", "senderBotId": "bot-a", "content": "완료", "durationMs": 3400}
              ]
            }
            """.trimIndent(),
        )
        assertEquals("/tmp/workspaces/room-w1", roomDto.workspacePath)
        assertEquals("room-w1", roomDto.workspaceLabel)
        assertEquals(3400L, roomDto.messages.single().durationMs)

        val legacyRoom = json.decodeFromString(RoomDto.serializer(), """{"roomId":"room-old"}""")
        assertNull(legacyRoom.workspacePath)
        assertNull(legacyRoom.workspaceLabel)

        val writeBot = json.decodeFromString(BotDto.serializer(), """{"botId":"b1","writeMode":"workspace_write"}""")
        val readBot = json.decodeFromString(BotDto.serializer(), """{"botId":"b2","writeMode":"read_only"}""")
        val legacyBot = json.decodeFromString(BotDto.serializer(), """{"botId":"b3"}""")
        assertEquals("workspace_write", writeBot.writeMode)
        assertEquals("read_only", readBot.writeMode)
        assertNull(legacyBot.writeMode)

        val realtimeRaw = """
            {"type":"room.message","payload":{"roomId":"room-w1","message":{"messageId":"m2","senderRole":"assistant","senderBotId":"bot-a","content":"완료","durationMs":4800}}}
        """.trimIndent()
        val parsed = DeskRealtimeEventParser.parseFrame(realtimeRaw).single() as DeskRealtimeEvent.RoomMessageReceived
        assertEquals(4800L, parsed.message.durationMs)
    }

    @Test
    fun snapshotResponseDecodesProvidersWithNewDescriptorFieldsAndUnknownProvider() {
        val payload = """
            {
              "seq": 42,
              "serverVersion": "0.2.0",
              "generatedAt": "2026-12-22T00:00:00Z",
              "capabilities": {
                "schema": 1,
                "items": {
                  "providers.agy_read_only": { "state": "unavailable", "reason": "disabled" }
                }
              },
              "providers": [
                {
                  "id": "claude",
                  "displayName": "Claude",
                  "aliases": ["claude-code"],
                  "enabled": true,
                  "limitScope": "account_and_model",
                  "usageMode": "per_turn_delta",
                  "usageTokens": {
                    "inputIncludesCacheWrites": false,
                    "reasoningOutsideOutput": false
                  },
                  "minUsageIntervalSecs": 60,
                  "capabilities": {
                    "interactiveQuestion": true,
                    "subagentStop": true,
                    "historyHide": false,
                    "hooks": true,
                    "skillSwitches": true,
                    "visualDecision": "every_model"
                  },
                  "futureDescriptorFlag": true
                },
                {
                  "id": "never-seen-provider",
                  "displayName": "Never Seen",
                  "aliases": [],
                  "enabled": true,
                  "limitScope": "account",
                  "usageMode": "per_turn_delta",
                  "usageTokens": {
                    "inputIncludesCacheWrites": false,
                    "reasoningOutsideOutput": false
                  },
                  "minUsageIntervalSecs": 60,
                  "capabilities": {
                    "interactiveQuestion": false,
                    "subagentStop": false,
                    "historyHide": false,
                    "hooks": false,
                    "skillSwitches": false,
                    "visualDecision": "unsupported"
                  }
                }
              ],
              "runner": {
                "state": "connected",
                "providers": [
                  {
                    "id": "never-seen-provider",
                    "models": [
                      {
                        "id": "m-1",
                        "label": "M1",
                        "contextWindow": 1000000,
                        "family": "custom",
                        "visualDecision": false,
                        "futureModelTrait": "ignored"
                      }
                    ]
                  }
                ]
              }
            }
        """.trimIndent()

        val snapshot = json.decodeFromString(SnapshotResponseDto.serializer(), payload)
        assertEquals(42L, snapshot.seq)
        assertEquals("0.2.0", snapshot.serverVersion)
        assertEquals(1, snapshot.capabilities?.schema)
    }
}
