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
}
