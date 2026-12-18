package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.A2UiIdentity
import com.agentflow.mobile.domain.usecase.A2UiReplayLimits
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class A2UiReplayCorpusTest {
    private val corpus: JsonObject by lazy {
        val file = generateSequence(File(System.getProperty("user.dir")).canonicalFile) { it.parentFile }
            .map { File(it, "design/fixtures/a2ui-replay/hostile-corpus.json") }
            .first { it.isFile }
        Json.parseToJsonElement(file.readText()).jsonObject
    }
    private val templates: JsonObject by lazy { corpus.getValue("templates").jsonObject }

    private fun JsonObject.text(key: String): String = getValue(key).jsonPrimitive.content

    private fun expand(value: JsonElement): JsonElement = when (value) {
        is JsonNull -> value
        is JsonPrimitive -> if (value.isString && value.content.startsWith("$")) {
            expand(templates.getValue(value.content.drop(1)))
        } else {
            value
        }
        is JsonArray -> JsonArray(value.map(::expand))
        is JsonObject -> {
            val directive = value.entries.singleOrNull()?.takeIf { it.key.startsWith("$") }
            if (directive == null) JsonObject(value.mapValues { expand(it.value) }) else generate(directive.key, directive.value)
        }
    }

    private fun generate(key: String, argument: JsonElement): JsonElement = when (key.drop(1)) {
        "text" -> JsonPrimitive("a".repeat(argument.jsonPrimitive.int))
        "nest" -> (0 until argument.jsonPrimitive.int).fold(JsonPrimitive(true) as JsonElement) { inner, _ ->
            JsonObject(mapOf("n" to inner))
        }
        "keys" -> JsonObject((0 until argument.jsonPrimitive.int).associate { "k$it" to JsonPrimitive(1) })
        "join" ->JsonPrimitive(expand(argument).jsonArray.joinToString("") { it.jsonPrimitive.content })
        "concat" -> JsonArray(expand(argument).jsonArray.flatMap { it.jsonArray })
        "repeat" -> {
            val item = expand(argument.jsonObject.getValue("item"))
            JsonArray(List(argument.jsonObject.getValue("count").jsonPrimitive.int) { number(item, it) })
        }
        else -> error("unknown directive $key")
    }

    private fun number(value: JsonElement, index: Int): JsonElement = when (value) {
        is JsonNull -> value
        is JsonPrimitive -> if (value.isString) {
            JsonPrimitive(value.content.replace("#+", "${index + 1}").replace("#", "$index"))
        } else {
            value
        }
        is JsonArray -> JsonArray(value.map { number(it, index) })
        is JsonObject -> JsonObject(value.mapValues { number(it.value, index) })
    }

    private fun evaluate(content: JsonObject): GenUiGateResult =
        GenUiActivityMapper.evaluate("봇", listOf(AgUiActivity("genui:saved", "genui", content, 1L))).single()

    private fun history(vararg messages: String): JsonObject =
        JsonObject(mapOf("messages" to expand(JsonArray(messages.map { JsonPrimitive(it) }))))

    @Test
    fun limitsMatchTheSharedCorpus() {
        val expected = corpus.getValue("limits").jsonObject.mapValues { it.value.jsonPrimitive.int }
        val actual = mapOf(
            "messages" to A2UiReplayLimits.MESSAGES,
            "components" to A2UiReplayLimits.COMPONENTS,
            "children" to A2UiReplayLimits.CHILDREN,
            "dataEntries" to A2UiReplayLimits.DATA_ENTRIES,
            "dataDepth" to A2UiReplayLimits.DATA_DEPTH,
            "wireDepth" to A2UiReplayLimits.WIRE_DEPTH,
            "graphDepth" to A2UiReplayLimits.GRAPH_DEPTH,
            "graphVisits" to A2UiReplayLimits.GRAPH_VISITS,
            "identifierBytes" to A2UiReplayLimits.IDENTIFIER_BYTES,
            "pointerBytes" to A2UiReplayLimits.POINTER_BYTES,
            "stringBytes" to A2UiReplayLimits.STRING_BYTES,
            "replayCost" to A2UiReplayLimits.REPLAY_COST,
            "numberBytes" to A2UiReplayLimits.NUMBER_BYTES,
        )
        assertEquals(expected, actual)
    }

    @Test
    fun identitiesAreClassifiedLikeTheSharedCorpus() {
        val cases = corpus.getValue("identities").jsonArray.map { it.jsonObject }
        assertTrue(cases.isNotEmpty())
        for (case in cases) {
            val expected = when (case.text("expect")) {
                "absent" -> A2UiIdentity.Absent
                "null" -> A2UiIdentity.Null
                "blank" -> A2UiIdentity.Blank
                "malformed" -> A2UiIdentity.Malformed
                else -> A2UiIdentity.Exact(expand(case.getValue("value")).jsonPrimitive.content)
            }
            assertEquals(case.text("name"), expected, A2UiIdentity.classify(case["raw"]?.let(::expand)))
        }
    }

    @Test
    fun everyCaseHasTheSharedOutcome() {
        val cases = corpus.getValue("cases").jsonArray.map { it.jsonObject }
        assertTrue(cases.isNotEmpty())
        for (case in cases) {
            val name = case.text("name")
            val expected = expand(case.getValue("expect")).jsonObject
            val result = evaluate(expand(case.getValue("content")).jsonObject)
            if (expected.text("outcome") == "card") {
                assertTrue("$name: $result", result is GenUiGateResult.Allowed)
                val card = result as GenUiGateResult.Allowed
                assertEquals(name, GenUiAllowedKind.FORM, card.kind)
                assertEquals(name, expected.text("blockId"), card.blockId)
                assertEquals(name, expected.text("title"), card.title)
                assertEquals(name, expected.text("value"), card.payload.fields.first().value)
                if ("submitLabel" in expected) assertEquals(name, expected.text("submitLabel"), card.submitLabel)
            } else {
                assertTrue("$name: $result", result is GenUiGateResult.DegradedToProse)
                val prose = result as GenUiGateResult.DegradedToProse
                assertTrue("$name: ${prose.requestedType}", prose.requestedType.startsWith("a2ui_rejected:"))
            }
        }
    }

    @Test
    fun rawValuesHaveTheSharedOutcome() {
        val cases = corpus.getValue("rawValues").jsonArray.map { it.jsonObject }
        assertTrue(cases.isNotEmpty())
        val bundled = expand(JsonPrimitive("\$bundled"))
        for (case in cases) {
            val name = case.text("name")
            val raw = expand(case.getValue("raw")).jsonPrimitive.content
            val text = """{"messages":[$bundled,{"updateDataModel":{"surfaceId":"bot-form","value":$raw}}]}"""
            val result = evaluate(Json.parseToJsonElement(text).jsonObject)
            assertEquals("$name: $result", case.text("outcome") == "card", result is GenUiGateResult.Allowed)
        }
    }

    @Test
    fun nonFiniteNumbersAreRejected() {
        for (number in listOf(Double.NaN, Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY)) {
            val model = JsonObject(mapOf("n" to JsonPrimitive(number)))
            val content = JsonObject(mapOf("components" to expand(JsonPrimitive("\$nodes")), "dataModel" to model))
            assertTrue("$number", evaluate(content) is GenUiGateResult.DegradedToProse)
        }
    }

    @Test
    fun storedChoicesSurviveNestedSurfaceKeys() {
        val cases = corpus.getValue("storedChoices").jsonArray.map { it.jsonObject }
        assertTrue(cases.isNotEmpty())
        for (case in cases) {
            val name = case.text("name")
            val entry = JsonObject(mapOf("fenceIndex" to JsonPrimitive(0), "block" to expand(case.getValue("block"))))
            val item = JsonObject(mapOf("genuiBlocks" to JsonArray(listOf(entry))))
            val result = GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item, 1L).single().result
            assertTrue("$name: $result", result is GenUiGateResult.Allowed)
            val card = result as GenUiGateResult.Allowed
            assertEquals(name, GenUiAllowedKind.SELECT_LIST, card.kind)
            assertEquals(name, "고르기", card.title)
            assertEquals(name, listOf("a"), card.payload.options.map { it.id })
        }
    }

    @Test
    fun storedSurfacesReplayEvenWhenTheyDeclareAChoice() {
        val cases = corpus.getValue("storedSurfaces").jsonArray.map { it.jsonObject }
        assertTrue(cases.isNotEmpty())
        for (case in cases) {
            val name = case.text("name")
            val entry = JsonObject(
                mapOf("blockId" to JsonPrimitive("i:0"), "fenceIndex" to JsonPrimitive(0), "block" to expand(case.getValue("block"))),
            )
            val stored = Json.parseToJsonElement(JsonObject(mapOf("genuiBlocks" to JsonArray(listOf(entry)))).toString()).jsonObject
            val result = GenUiActivityMapper.evaluateCoreBlocks("봇", "i", stored, 1L).single().result
            if (case.text("outcome") == "card") {
                assertTrue("$name: $result", result is GenUiGateResult.Allowed)
                val card = result as GenUiGateResult.Allowed
                assertEquals(name, GenUiAllowedKind.SELECT_LIST, card.kind)
                assertEquals(name, "i:0", card.blockId)
                assertEquals(name, "고르기", card.title)
                assertEquals(name, listOf("a"), card.payload.options.map { it.id })
            } else {
                assertTrue("$name: $result", result is GenUiGateResult.DegradedToProse)
                val prose = result as GenUiGateResult.DegradedToProse
                assertTrue("$name: ${prose.requestedType}", prose.requestedType.startsWith("a2ui_rejected:"))
            }
        }
    }

    @Test
    fun rejectedIdentityIsNotReused() {
        val kelvin = "bot-\u212a"
        val fullwidth = "bot-\uff2b"
        val oversized = "a".repeat(A2UiReplayLimits.IDENTIFIER_BYTES + 1)
        val ids = listOf(kelvin, fullwidth, " ", oversized).map { raw ->
            val content = JsonObject(history("\$bundled") + ("blockId" to JsonPrimitive(raw)))
            val activity = AgUiActivity("genui:$raw", "genui", content, 1L)
            val result = GenUiActivityMapper.evaluate("봇", listOf(activity)).single()
            assertTrue("$raw: $result", result is GenUiGateResult.DegradedToProse)
            (result as GenUiGateResult.DegradedToProse).id
        }
        assertEquals(ids.size, ids.toSet().size)
        assertTrue("$ids", ids.all { Regex("genui:rejected-[0-9a-f]{1,16}").matches(it) })

        val stored = JsonObject(history("\$bundled") + ("blockId" to JsonPrimitive(kelvin)))
        val replayed = GenUiActivityMapper.evaluateStoredBlocks("봇", listOf(stored)).single()
        assertEquals(ids.first(), (replayed as GenUiGateResult.DegradedToProse).id)
    }

    @Test
    fun oversizedIdentityOrKindIsNeverInteractive() {
        val padding = " ".repeat(A2UiReplayLimits.IDENTIFIER_BYTES)
        val options = expand(corpus.getValue("storedChoices").jsonArray.first().jsonObject.getValue("block")).jsonObject
            .getValue("content").jsonObject.getValue("options")
        fun block(id: String, kind: String) =
            JsonObject(mapOf("blockId" to JsonPrimitive(id), "kind" to JsonPrimitive(kind), "options" to options))

        assertTrue(evaluate(block("saved", "choice_list")) is GenUiGateResult.Allowed)
        assertTrue(evaluate(block("saved$padding", "choice_list")) is GenUiGateResult.DegradedToProse)
        assertTrue(evaluate(block("saved", "choice_list$padding")) is GenUiGateResult.DegradedToProse)
        assertTrue(GenUiActivityMapper.evaluateStoredBlocks("봇", listOf(block("saved$padding", "choice_list"))).isEmpty())
    }

    @Test
    fun deletionReplacesTheOpenCardButKeepsTheSubmittedOne() {
        val blockId = "blockId" to JsonPrimitive("gen_1")
        val open = evaluate(JsonObject(history("\$bundled") + blockId))
        val submitted = evaluate(JsonObject(history("\$bundled") + blockId + ("status" to JsonPrimitive("submitted"))))
        val deleted = evaluate(JsonObject(history("\$bundled", "\$delete") + blockId))

        val afterOpen = GenUiActivityMapper.mergeMonotonic(listOf(open), listOf(deleted), null)
        assertEquals(listOf(deleted), afterOpen)
        assertEquals(listOf(submitted), GenUiActivityMapper.mergeMonotonic(listOf(submitted), listOf(deleted), null))
    }

    @Test
    fun structuredMetadataDoesNotCrashTheMapper() {
        val broken = JsonObject(emptyMap())
        val keys = listOf("blockId", "status", "conversationId", "approvalId", "title", "submitLabel", "componentType")
        val content = JsonObject(history("\$bundled") + keys.associateWith { broken })
        assertTrue(evaluate(content) is GenUiGateResult.DegradedToProse)
        assertTrue(GenUiActivityMapper.evaluateStoredBlocks("봇", listOf(content)).isEmpty())
    }
}
