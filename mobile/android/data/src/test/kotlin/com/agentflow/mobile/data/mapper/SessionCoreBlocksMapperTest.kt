package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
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
    fun reopenedSessionUsesOnlyTheStoredFormAndKeepsItsText() {
        val text = "앞<a2ui>root = Card(Column([TextField(\"안건\", \"전시\")]))</a2ui>뒤"
        val surface = """{"version":"1.0","surfaceId":"express-0","catalogId":"agentflow.a2ui.v1","root":"root","components":[
            {"id":"root","component":"Card","child":"col"},{"id":"col","component":"Column","children":["topic"]},
            {"id":"topic","component":"TextField","label":"안건","value":"전시"}],"dataModel":{}}"""
        val blocks = """[{"blockId":"i3:0","fenceIndex":0,"block":$surface,"a2ui":$surface}]"""
        val message = DeskMappers.mapSessionDetail(dtoFor(text, blocks), "s1").messages.single()
        assertTrue(message.genuiBlocks.single() is GenUiGateResult.Allowed)
        assertEquals(listOf(0), message.renderedFenceIndices)
        assertEquals("앞뒤", message.displayContent)
        assertEquals(text, message.content)
        assertEquals(text, DeskMappers.mapSessionDetail(dtoFor(text, "[]"), "s1").messages.single().displayContent)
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
