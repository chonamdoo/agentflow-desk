package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import java.io.File
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class A2UiRawBoundaryTest {
    private val cases: List<JsonObject> by lazy {
        val file = generateSequence(File(System.getProperty("user.dir")).canonicalFile) { it.parentFile }
            .map { File(it, "design/fixtures/a2ui-replay/raw-boundary.json") }
            .first { it.isFile }
        Json.parseToJsonElement(file.readText()).jsonArray.map { it.jsonObject }
    }

    private fun hydrate(vararg blocks: String): List<GenUiGateResult> {
        val guarded = A2UiRawJson.guardStoredBlocks("""{"blocks":[${blocks.joinToString(",")}]}""")
        val stored = Json.parseToJsonElement(guarded).jsonObject.getValue("blocks").jsonArray.map { it.jsonObject }
        return GenUiActivityMapper.evaluateStoredBlocks("봇", stored)
    }

    private fun choice(id: String, extra: String = ""): String =
        """{"blockId":"$id","kind":"choice_list","title":"고르기",$extra"options":[{"id":"a","title":"A"}]}"""

    private fun nested(depth: Int): String = "[".repeat(depth) + "]".repeat(depth)

    private fun nestedElement(depth: Int): JsonElement =
        (1 until depth).fold(JsonArray(emptyList()) as JsonElement) { inner, _ -> JsonArray(listOf(inner)) }

    @Test
    fun everyRawBlockHasTheSharedOutcome() {
        assertTrue(cases.any { it.getValue("accepted").jsonPrimitive.boolean })
        assertTrue(cases.any { !it.getValue("accepted").jsonPrimitive.boolean })
        for (case in cases) {
            val name = case.getValue("name").jsonPrimitive.content
            val raw = case.getValue("raw").jsonPrimitive.content
            if (case.getValue("accepted").jsonPrimitive.boolean) {
                val card = hydrate(raw).single() as GenUiGateResult.Allowed
                assertEquals(name, GenUiAllowedKind.SELECT_LIST, card.kind)
                assertEquals(name, "saved", card.blockId)
                assertEquals(name, "고르기", card.title)
                assertEquals(name, listOf("a"), card.payload.options.map { it.id })
            } else {
                val results = try {
                    hydrate(raw)
                } catch (malformed: SerializationException) {
                    emptyList()
                }
                assertTrue("$name: $results", results.none { it is GenUiGateResult.Allowed })
            }
        }
    }

    @Test
    fun oneMalformedBlockClosesItsOwnCardAndKeepsTheOthers() {
        val open = hydrate(choice("first"), choice("second"))
        val updated = hydrate(choice("first", "\"note\":01,"), choice("second"))
        val merged = GenUiActivityMapper.mergeMonotonic(open, updated, null)

        val closed = merged[0] as GenUiGateResult.DegradedToProse
        assertEquals("genui:first", closed.id)
        assertEquals("a2ui_rejected:malformed_json", closed.requestedType)
        assertEquals("second", (merged[1] as GenUiGateResult.Allowed).blockId)
    }

    @Test
    fun validResponseIsReturnedWithoutACopy() {
        val raw = """{"meta":{"seq":1,"seq":2},"blocks":[${choice("saved")}]}"""
        assertSame(raw, A2UiRawJson.guardStoredBlocks(raw))
    }

    @Test
    fun repeatedBlockListsAreRejected() {
        val raw = """{"blocks":[${choice("first")}],"block\u0073":[${choice("second")}]}"""
        val stored = Json.parseToJsonElement(A2UiRawJson.guardStoredBlocks(raw)).jsonObject.getValue("blocks").jsonArray
        assertTrue(stored.all { A2UiRawJson.isRejected(it.jsonObject) })
    }

    @Test
    fun depthIsBoundedBeforeDecodingOrMapping() {
        assertTrue(hydrate(choice("saved", "\"meta\":${nested(A2UiRawJson.MAX_DEPTH)},")).single() is GenUiGateResult.Allowed)
        for (depth in listOf(A2UiRawJson.MAX_DEPTH + 1, 100_000)) {
            val result = hydrate(choice("saved", "\"meta\":${nested(depth)},")).single()
            assertEquals("genui:saved", (result as GenUiGateResult.DegradedToProse).id)
        }
    }

    @Test
    fun workIsBounded() {
        val wide = "[" + "1,".repeat(A2UiRawJson.MAX_NODES) + "1]"
        assertFalse(A2UiRawJson.accepts(wide))
        assertFalse(A2UiRawJson.accepts(JsonArray(List(A2UiRawJson.MAX_NODES) { JsonPrimitive(1) })))
    }

    @Test
    fun predecodedBlocksAreCheckedOnEveryPath() {
        val valid = Json.parseToJsonElement(choice("saved")).jsonObject
        val unsafe = listOf(
            JsonObject(valid + ("meta" to nestedElement(100_000))),
            JsonObject(valid + ("note" to JsonPrimitive("\uD83D"))),
            JsonObject(valid + ("note" to JsonPrimitive(Double.NaN))),
        )
        assertTrue(GenUiActivityMapper.evaluateStoredBlocks("봇", listOf(valid)).single() is GenUiGateResult.Allowed)
        for (block in unsafe) {
            val entry = JsonObject(mapOf("fenceIndex" to JsonPrimitive(0), "block" to block))
            val item = JsonObject(mapOf("genuiBlocks" to JsonArray(listOf(entry))))
            val results = GenUiActivityMapper.evaluateStoredBlocks("봇", listOf(block)) +
                GenUiActivityMapper.evaluate("봇", listOf(AgUiActivity("genui:saved", "genui", block, 1L))) +
                GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item, 1L).map { it.result }
            assertEquals(3, results.size)
            assertTrue(results.all { it is GenUiGateResult.DegradedToProse })
        }
    }

    @Test
    fun deepInvalidBlockIdIsRejectedWithoutPrintingIt() {
        val block = Json.parseToJsonElement(choice("saved")).jsonObject
        val entry = JsonObject(mapOf("fenceIndex" to JsonPrimitive(0), "blockId" to nestedElement(100_000), "block" to block))
        val item = JsonObject(mapOf("genuiBlocks" to JsonArray(listOf(entry))))
        assertTrue(GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item, 1L).single().result is GenUiGateResult.DegradedToProse)
    }

    @Test
    fun streamedChoiceWithAnInvalidIdClosesTheCardOfItsMessage() {
        val valid = Json.parseToJsonElement(choice("saved")).jsonObject
        fun evaluate(id: JsonElement) = GenUiActivityMapper.evaluate(
            "봇",
            listOf(AgUiActivity("genui:saved", "genui", JsonObject(valid + ("blockId" to id)), 1L)),
        )

        val open = evaluate(JsonPrimitive("saved"))
        assertTrue(open.single() is GenUiGateResult.Allowed)
        for (id in listOf(JsonPrimitive("bot-\u212a"), JsonPrimitive(" "), JsonPrimitive(17), JsonObject(emptyMap()))) {
            val merged = GenUiActivityMapper.mergeMonotonic(open, evaluate(id), null)
            assertTrue("$id: $merged", merged.single() is GenUiGateResult.DegradedToProse)
        }
    }
}
