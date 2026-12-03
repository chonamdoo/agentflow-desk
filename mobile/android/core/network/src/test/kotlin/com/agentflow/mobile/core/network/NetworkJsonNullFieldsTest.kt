package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.BotChatMessageDto
import com.agentflow.mobile.core.network.dto.BotChatMessagesResponseDto
import com.agentflow.mobile.core.network.dto.RoomMessageDto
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
}
