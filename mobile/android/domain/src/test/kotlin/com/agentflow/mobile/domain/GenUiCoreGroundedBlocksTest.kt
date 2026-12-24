package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test

class GenUiCoreGroundedBlocksTest {
    private fun item(blocks: List<JsonObject>) =
        JsonObject(mapOf("text" to JsonPrimitive("원문"), "genuiBlocks" to JsonArray(blocks)))

    private fun entry(fenceIndex: Int, block: JsonObject) =
        JsonObject(mapOf("fenceIndex" to JsonPrimitive(fenceIndex), "block" to block))

    @Test
    fun optionIdIsCleanedOfControlBidiAndRustWhitespaceAndUsedAsTitleFallback() {
        val block = Json.parseToJsonElement(
            """{"kind":"choice_list","title":"T","content":{"options":[{"id":"\u0085a\u202E\u0085"},{"id":"b\u0007c","title":"B"},{"id":"\u0085\u00A0"}]}}""",
        ).jsonObject

        val result = GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item(listOf(entry(0, block))), 1L).single().result as GenUiGateResult.Allowed

        assertEquals(listOf("a", "bc"), result.payload.options.map { it.id })
        assertEquals(listOf("a", "B"), result.payload.options.map { it.displayName })
    }
}
