package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiStrippedFormRecoveryTest {

    private fun block(raw: String): JsonObject = Json.parseToJsonElement(raw).jsonObject

    private fun session(blocks: List<JsonObject>): List<GenUiGateResult> {
        val entries = blocks.mapIndexed { index, block ->
            JsonObject(
                mapOf("blockId" to JsonPrimitive("item:$index"), "fenceIndex" to JsonPrimitive(index), "block" to block),
            )
        }
        val item = JsonObject(mapOf("genuiBlocks" to JsonArray(entries)))
        return GenUiActivityMapper.evaluateCoreBlocks("봇", "item", item, 1L).map { it.result }
    }

    private val topic = """"fields":[{"id":"topic","label":"안건","value":"전시"}]"""
    private val other = """"fields":[{"id":"place","label":"장소","value":"서울"}]"""

    private fun sessionForms(layouts: List<String>) =
        layouts.zip(session(layouts.map { block("""{"kind":"form","title":"회의 준비",$it}""") }))

    @Test
    fun aStoredSessionFormWithConflictingOrUnreadableInputsIsRejected() {
        val layouts = listOf(
            """$topic,"payload":{$other}""",
            """$topic,"content":{$other}""",
            """"payload":{$topic},"content":{"payload":{$other}}""",
            """"content":{$topic,"payload":{$other}}""",
            """$topic,"payload":{"fields":"x"}""",
            """"fields":{"id":"topic","label":"안건"}""",
            """"fields":[{"id":"topic","label":"안건"},{"id":"place"}]""",
        )
        val results = sessionForms(layouts)
        assertEquals(layouts.size, results.size)
        for ((layout, result) in results) {
            assertTrue(layout, result is GenUiGateResult.DegradedToProse)
            val prose = result as GenUiGateResult.DegradedToProse
            assertEquals(layout, "a2ui_rejected:invalid_form_fields", prose.requestedType)
            assertEquals(layout, "회의 준비", prose.plainText)
        }
    }
}
