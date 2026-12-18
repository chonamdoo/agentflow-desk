package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.GenUiAllowedKind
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

    private val model = """"dataModel":{"form":{"topic":"전시 일정"}}"""
    private val nodes = """
        [{"id":"root","component":"Card","child":"col"},
         {"id":"col","component":"Column","children":["title","topic","send"]},
         {"id":"title","component":"Text","text":"회의 준비"},
         {"id":"topic","component":"TextField","label":"안건","value":{"@path":"/form/topic"}},
         {"id":"send","component":"Button","label":"보내기"}]
    """.trimIndent()
    private val stripped = block("""{"kind":"form","title":"회의 준비",$model}""")
    private val emptyFields = block("""{"kind":"form","title":"회의 준비","fields":[]}""")
    private val surface = block("""{"kind":"form","title":"회의 준비",$model,"components":$nodes}""")
    private val blankField = block("""{"kind":"form","title":"회의 준비","fields":[{"id":"topic","label":"안건"}]}""")

    private fun block(raw: String): JsonObject = Json.parseToJsonElement(raw).jsonObject

    private fun withId(index: Int, block: JsonObject) = JsonObject(block + ("blockId" to JsonPrimitive("card-$index")))

    private fun session(blocks: List<JsonObject>): List<GenUiGateResult> {
        val entries = blocks.mapIndexed { index, block ->
            JsonObject(
                mapOf("blockId" to JsonPrimitive("item:$index"), "fenceIndex" to JsonPrimitive(index), "block" to block),
            )
        }
        val item = JsonObject(mapOf("genuiBlocks" to JsonArray(entries)))
        return GenUiActivityMapper.evaluateCoreBlocks("봇", "item", item, 1L).map { it.result }
    }

    private fun stored(blocks: List<JsonObject>) =
        GenUiActivityMapper.evaluateStoredBlocks("봇", blocks.mapIndexed(::withId))

    private fun live(blocks: List<JsonObject>) = GenUiActivityMapper.evaluate(
        "봇",
        blocks.mapIndexed { index, block -> AgUiActivity("genui:card-$index", "genui", withId(index, block), index.toLong()) },
    )

    @Test
    fun aFormLeftWithoutInputsIsProseOnEveryPathWhileItsNeighboursStayOpen() {
        for (path in listOf(::session, ::stored, ::live)) {
            val results = path(listOf(surface, stripped, emptyFields, blankField))
            assertEquals(listOf(true, false, false, true), results.map { it is GenUiGateResult.Allowed })
            val forms = results.filterIsInstance<GenUiGateResult.Allowed>()
            assertTrue(forms.all { it.isOpen && it.kind == GenUiAllowedKind.FORM })
            assertEquals(listOf("전시 일정", ""), forms.map { it.payload.fields.single().value })
            val prose = results.filterIsInstance<GenUiGateResult.DegradedToProse>()
            assertEquals(listOf("회의 준비", "회의 준비"), prose.map { it.plainText })
        }
    }

    private val topic = """"fields":[{"id":"topic","label":"안건","value":"전시"}]"""
    private val other = """"fields":[{"id":"place","label":"장소","value":"서울"}]"""

    private fun sessionForms(layouts: List<String>) =
        layouts.zip(session(layouts.map { block("""{"kind":"form","title":"회의 준비",$it}""") }))

    @Test
    fun aStoredSessionFormKeepsItsInputsFromAnyLayoutThatAgrees() {
        val layouts = listOf(
            topic,
            """"payload":{$topic}""",
            """"content":{$topic}""",
            """"content":{"payload":{$topic}}""",
            """$topic,"content":{"note":"c"}""",
            """$topic,"payload":{"note":"p"}""",
            """"payload":{$topic},"content":{"note":"c","payload":{"note":"cp"}}""",
            """$topic,"payload":{$topic},"content":{"fields":[],"payload":{"fields":null}}""",
        )
        val results = sessionForms(layouts)
        assertEquals(layouts.size, results.size)
        for ((layout, result) in results) {
            assertTrue(layout, result is GenUiGateResult.Allowed)
            val fields = (result as GenUiGateResult.Allowed).payload.fields
            assertEquals(layout, listOf("topic" to "전시"), fields.map { it.id to it.value })
        }
    }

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

    @Test
    fun anAlreadySubmittedFormWithInputsKeepsItsStatus() {
        val submitted = JsonObject(blankField + ("status" to JsonPrimitive("submitted")))
        assertTrue((stored(listOf(submitted)).single() as GenUiGateResult.Allowed).isSubmitted)
    }
}
