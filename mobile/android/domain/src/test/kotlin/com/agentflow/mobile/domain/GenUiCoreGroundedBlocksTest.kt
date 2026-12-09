package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test

class GenUiCoreGroundedBlocksTest {

    private fun fixtureBlocks(): JsonArray {
        var dir: File? = File(System.getProperty("user.dir")).canonicalFile
        while (dir != null) {
            val candidate = File(dir, "design/fixtures/decision-cards/core-a2ui/01-grounding-choice-list.json")
            if (candidate.isFile) {
                return Json.parseToJsonElement(candidate.readText()).jsonObject["expected"]!!.jsonObject["genuiBlocks"]!!.jsonArray
            }
            dir = dir.parentFile
        }
        error("core-a2ui fixture not found")
    }

    @Test
    fun rendersCoreNormalizedBlockWithGroundingCodesUnderUnverified() {
        val blocks = JsonArray(
            fixtureBlocks().map { entry ->
                JsonObject(entry.jsonObject + ("blockId" to JsonPrimitive("item-1:0")))
            },
        )
        val activity = AgUiActivity(
            "genui:item-1",
            "genui",
            JsonObject(mapOf("text" to JsonPrimitive("원문 ```a2ui``` 생략"), "genuiBlocks" to blocks)),
            1L,
        )

        val result = GenUiActivityMapper.evaluate("설계 봇", listOf(activity)).single() as GenUiGateResult.Allowed

        assertEquals(GenUiAllowedKind.SELECT_LIST, result.kind)
        assertEquals(listOf("a", "b"), result.payload.options.map { it.id })
        assertEquals("lib.rs 한 곳", result.payload.options[0].impact.single().text)
        assertEquals("a", result.payload.recommendation?.optionId)
        assertEquals(listOf("없는 파일 근거", "줄 초과 근거"), result.payload.unverified.map { it.text })
        assertEquals(listOf("(파일 없음)", "(줄 범위 밖)"), result.payload.unverified.map { it.codeNoteKo })
        assertNotNull(result.blockId)
    }
}
