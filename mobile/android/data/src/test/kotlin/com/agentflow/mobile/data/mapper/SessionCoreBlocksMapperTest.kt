package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionCoreBlocksMapperTest {

    private fun fixture(): JsonObject {
        var dir: File? = File(System.getProperty("user.dir")).canonicalFile
        while (dir != null) {
            val candidate = File(dir, "design/fixtures/decision-cards/core-a2ui/01-grounding-choice-list.json")
            if (candidate.isFile) return Json.parseToJsonElement(candidate.readText()).jsonObject
            dir = dir.parentFile
        }
        error("core-a2ui fixture not found")
    }

    private fun assistantItem(extra: Map<String, kotlinx.serialization.json.JsonElement>): SessionDetailResponseDto {
        val fx = fixture()
        val blocks = JsonArray(fx["expected"]!!.jsonObject["genuiBlocks"]!!.jsonArray.map { JsonObject(it.jsonObject + ("blockId" to JsonPrimitive("i1:0"))) })
        val item = JsonObject(
            mapOf(
                "id" to JsonPrimitive("i1"),
                "kind" to JsonPrimitive("assistant_message"),
                "text" to fx["assistantText"]!!,
            ) + extra + ("genuiBlocks" to blocks),
        )
        return SessionDetailResponseDto(items = listOf(SessionItemDto(sessionId = "s1", turnId = "t1", position = 1, item = item)))
    }

    @Test
    fun assistantMessageCarriesCoreBlockWithGroundingLabelsAndKeepsText() {
        val message = DeskMappers.mapSessionDetail(assistantItem(emptyMap()), "s1").messages.single()

        assertTrue(message.content.contains("```a2ui"))
        val block = message.genuiBlocks.single() as GenUiGateResult.Allowed
        assertEquals(listOf("없는 파일 근거", "줄 초과 근거"), block.payload.unverified.map { it.text })
        assertEquals(listOf("(파일 없음)", "(줄 범위 밖)"), block.payload.unverified.map { it.codeNoteKo })
        assertEquals(listOf(0), message.renderedFenceIndices)
        assertEquals("두 안 중 하나를 골라 주세요.", message.displayContent)
    }

    @Test
    fun assistantMessageWithoutCoreBlocksHasNone() {
        val dto = SessionDetailResponseDto(
            items = listOf(
                SessionItemDto(
                    turnId = "t1",
                    item = JsonObject(mapOf("id" to JsonPrimitive("i2"), "kind" to JsonPrimitive("assistant_message"), "text" to JsonPrimitive("안녕"))),
                ),
            ),
        )
        assertTrue(DeskMappers.mapSessionDetail(dto, "s1").messages.single().genuiBlocks.isEmpty())
    }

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

    @Test
    fun labelOnlyAndIdOnlyOptionsAreKeptAndGroundingSkippedIsMapped() {
        val blocks = """[
            {"fenceIndex":0,"block":{"kind":"choice_list","content":{
                "options":[{"id":"a","label":"안 A"},{"id":"b"}],
                "groundingSkipped":4
            }}}
        ]"""

        val block = DeskMappers.mapSessionDetail(dtoFor("```a2ui\n{}\n```", blocks), "s1").messages.single().genuiBlocks.single() as GenUiGateResult.Allowed

        assertEquals(listOf("안 A", "b"), block.payload.options.map { it.displayName })
        assertEquals(4, block.payload.groundingSkipped)
    }
}
