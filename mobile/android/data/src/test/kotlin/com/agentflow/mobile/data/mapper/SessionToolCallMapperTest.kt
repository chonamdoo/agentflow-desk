package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.SessionToolStatus
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Test

class SessionToolCallMapperTest {
    @Test
    fun everyServerStatusKeepsItsMeaning() {
        val shown = listOf("in_progress", "completed", "failed", "declined", "cancelled").map { status ->
            val item = JsonObject(mapOf("kind" to JsonPrimitive("tool_call"), "status" to JsonPrimitive(status)))
            SessionToolCallMapper.map(item, "call")?.status
        }
        assertEquals(
            listOf(
                SessionToolStatus.RUNNING,
                SessionToolStatus.SUCCEEDED,
                SessionToolStatus.FAILED,
                SessionToolStatus.DECLINED,
                SessionToolStatus.CANCELLED,
            ),
            shown,
        )
    }
}
