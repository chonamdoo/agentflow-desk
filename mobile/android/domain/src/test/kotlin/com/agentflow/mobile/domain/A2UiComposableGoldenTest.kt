package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.A2UiComposer
import com.agentflow.mobile.core.model.A2UiPolicyText
import com.agentflow.mobile.core.model.A2UiSurfaceReader
import com.agentflow.mobile.core.model.ComposedType
import com.agentflow.mobile.core.model.ComposedVerdict
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class A2UiComposableGoldenTest {
    private val golden: JsonObject by lazy {
        val file = generateSequence(File(System.getProperty("user.dir") ?: ".").canonicalFile) { it.parentFile }
            .map { File(it, "design/fixtures/a2ui_v1_composable_golden.json") }
            .first { it.isFile }
        Json.parseToJsonElement(file.readText()).jsonObject
    }
    private val served: JsonObject by lazy {
        val stream = requireNotNull(javaClass.getResourceAsStream("/a2ui-composable-server-blocks.json"))
        Json.parseToJsonElement(stream.bufferedReader().readText()).jsonObject
    }

    private fun cards(group: String): List<JsonObject> = golden.getValue(group).jsonArray.map { it.jsonObject }

    private fun JsonObject.text(key: String): String = getValue(key).jsonPrimitive.content

    private fun evaluate(entries: JsonArray): GenUiGateResult =
        GenUiActivityMapper.evaluateCoreBlocks("Nara", "item", JsonObject(mapOf("genuiBlocks" to entries)), 0L)
            .single()
            .result

    private fun shown(id: String): GenUiGateResult = evaluate(served.getValue(id).jsonArray)

    @Test
    fun everyFreeCompositionTheServerAcceptsIsDrawn() {
        val failures = cards("composableCards").mapNotNull { card ->
            val id = card.text("id")
            val result = shown(id)
            val allowed = result as? GenUiGateResult.Allowed ?: return@mapNotNull "$id: $result"
            val composed = allowed.payload.composed
            if (composed == null) {
                return@mapNotNull if (allowed.payload.sessionInput) null else "$id: neither composed nor session input"
            }
            val drawn = composed.nodes.map { it.type.component }.toSet()
            val declared = card.getValue("components").jsonArray.map { it.jsonPrimitive.content }.toSet()
            (declared - drawn - ComposedType.TEXT.component).takeIf { it.isNotEmpty() }?.let { "$id: missing $it" }
        }
        assertEquals(emptyList<String>(), failures)
    }

    @Test
    fun refusedCardsBecomeOneLineAndUnknownOrBrokenCardsBecomeTextWithoutButtons() {
        val refusal = golden.text("refusalMessage")
        val failures = listOf(
            "refusedCards",
            "wireRefusedCards",
            "unknownComponentCards",
            "wireUnknownCards",
            "malformedCards",
        ).flatMap { group ->
            cards(group).mapNotNull { card ->
                val id = card.text("id")
                val expected = card.getValue("expected").jsonObject
                val result = shown(id)
                val prose = result as? GenUiGateResult.DegradedToProse ?: return@mapNotNull "$id: $result"
                val wanted = if (group.contains("efused")) refusal else expected["textContains"]?.jsonPrimitive?.content.orEmpty()
                val matches = if (group.contains("efused")) prose.plainText == wanted else prose.plainText.contains(wanted)
                if (matches && prose.reasonKo.isEmpty()) null else "$id: '${prose.plainText}' (${prose.reasonKo})"
            }
        }
        assertEquals(emptyList<String>(), failures)
    }

    @Test
    fun theAppRefusesAForgedSurfaceEvenWhenNoServerFilteredIt() {
        val failures = listOf("wireRefusedCards", "wireUnknownCards").flatMap { group ->
            cards(group).mapNotNull { card ->
                val id = card.text("id")
                val content = JsonObject(mapOf("messages" to card.getValue("messages")))
                val verdict = A2UiSurfaceReader.surface(content, "forged")?.let(A2UiComposer::compose)
                val held = if (group == "wireRefusedCards") {
                    verdict == null || verdict == ComposedVerdict.Refused
                } else {
                    verdict == null || verdict is ComposedVerdict.TextOnly
                }
                if (held) null else "$id: $verdict"
            }
        }
        assertEquals(emptyList<String>(), failures)
    }

    @Test
    fun approvalWordsAreBlockedInTwoTiers() {
        val failures = cards("buttonLabelChecks").mapNotNull { check ->
            val label = check.text("label")
            val blocked = check.getValue("blocked").jsonPrimitive.boolean
            if (A2UiPolicyText.isApprovalLabel(label) == blocked) null else "$label: expected blocked=$blocked"
        }
        assertEquals(emptyList<String>(), failures)
    }

    @Test
    fun theSixLegacyKindsStillDraw() {
        cards("legacyCards").forEach { card ->
            val entry = JsonObject(mapOf("fenceIndex" to JsonPrimitive(0), "block" to card.getValue("record")))
            val result = evaluate(JsonArray(listOf(entry)))
            val kind = card.getValue("expected").jsonObject.text("legacyKind")
            assertTrue("${card.text("id")}: $result", result is GenUiGateResult.Allowed)
            assertEquals(GenUiAllowedKind.fromWire(kind), (result as GenUiGateResult.Allowed).kind)
        }
    }

    @Test
    fun aComposedCardRepliesWithChosenValuesAndRunsNothing() {
        val card = (shown("comp-24-multiple-checkboxes") as GenUiGateResult.Allowed).payload.composed!!
        val button = card.buttons.single()
        val untouched = card.reply(button, emptyMap())
        val changed = card.reply(button, mapOf(card.inputs[1].key to "true"))
        assertEquals("포함할 항목\n요약: 예\n표: 아니요\n링크 목록: 예", untouched)
        assertEquals("포함할 항목\n요약: 예\n표: 예\n링크 목록: 예", changed)
    }
}
