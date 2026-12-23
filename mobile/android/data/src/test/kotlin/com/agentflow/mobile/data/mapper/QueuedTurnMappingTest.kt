package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.MessageDelivery
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class QueuedTurnMappingTest {
    private val json = Json { ignoreUnknownKeys = true }

    @Test
    fun aMessageKeptAfterArchivingCarriesTheServersQueueIdAndADeletedOneIsGone() {
        val messages = DeskMappers.mapSessionDetail(
            json.decodeFromString<SessionDetailResponseDto>(
                """{"session":{"id":"s1","status":"idle","provider":"a-provider-from-later"},
                "turns":[{"id":"t1","status":"running"},{"id":"t2","status":"queued"},{"id":"t3","status":"interrupted"}],
                "items":[
                {"sessionId":"s1","turnId":"t2","position":1,"item":{"id":"kept","kind":"user_message","status":"completed","input":{"text":"남은 말"}}},
                {"sessionId":"s1","turnId":"t3","position":2,"item":{"id":"gone","kind":"user_message","status":"cancelled","input":{}}},
                {"sessionId":"s1","position":3,"item":{"id":"old","kind":"user_message","status":"completed","input":{"text":"예전 말"}}}]}""",
            ),
            "s1",
        ).messages

        assertEquals(listOf("old", "kept"), messages.map { it.messageId })
        assertEquals(MessageDelivery.HELD, messages.last().delivery)
        assertEquals("turn-t2", messages.last().queueId)
        assertNull(messages.first().queueId)
    }
}
