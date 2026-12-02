package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.RoomMessageDto
import org.junit.Assert.assertEquals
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
}
