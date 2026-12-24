package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Test

class SessionCoreBlocksMapperTest {
    private fun dtoFor(text: String, blocksJson: String): SessionDetailResponseDto {
        val item = JsonObject(
            mapOf(
                "id" to JsonPrimitive("i3"),
                "kind" to JsonPrimitive("assistant_message"),
                "text" to JsonPrimitive(text),
                "genuiBlocks" to Json.parseToJsonElement(blocksJson),
            ),
        )
        return SessionDetailResponseDto(items = listOf(SessionItemDto(sessionId = "s1", turnId = "t1", position = 1, item = item)))
    }

    @Test
    fun onlyFencesOfActuallyRenderedBlocksAreStrippedFromDisplayText() {
        val text = "앞\n~~~a2ui\n{\"x\":1}\n~~~\n중간\n```a2ui\n{\"y\":2}\n```\n뒤"
        val blocks = """[
            {"fenceIndex":0,"block":{"title":"렌더 불가","content":{"options":[{"id":"a"}]}}},
            {"fenceIndex":1,"block":{"kind":"choice_list","content":{"options":[{"id":"a","title":"안 A"}]}}}
        ]"""

        val message = DeskMappers.mapSessionDetail(dtoFor(text, blocks), "s1").messages.single()

        assertEquals(1, message.genuiBlocks.size)
        assertEquals(listOf(1), message.renderedFenceIndices)
        assertEquals("앞\n~~~a2ui\n{\"x\":1}\n~~~\n중간\n뒤", message.displayContent)
    }
}
