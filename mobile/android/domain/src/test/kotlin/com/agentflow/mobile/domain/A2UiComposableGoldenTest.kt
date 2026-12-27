package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.A2UiComposer
import com.agentflow.mobile.core.model.A2UiPolicyText
import com.agentflow.mobile.core.model.A2UiSurface
import com.agentflow.mobile.core.model.A2UiSurfaceReader
import com.agentflow.mobile.core.model.ComposedCard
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
        val refusal = golden.text("refusalMessage")
        val failures = listOf("wireRefusedCards", "wireUnknownCards").flatMap { group ->
            cards(group).mapNotNull { card ->
                val id = card.text("id")
                val block = JsonObject(mapOf("messages" to card.getValue("messages")))
                val entry = JsonObject(mapOf("fenceIndex" to JsonPrimitive(0), "block" to block))
                val result = evaluate(JsonArray(listOf(entry)))
                val prose = result as? GenUiGateResult.DegradedToProse ?: return@mapNotNull "$id: $result"
                val held = group == "wireUnknownCards" || prose.plainText == refusal
                if (held) null else "$id: '${prose.plainText}'"
            }
        }
        assertEquals(emptyList<String>(), failures)
    }

    @Test
    fun serverFunctionCallsAreDrawnWithTheirValues() {
        val card = (shown("comp-28-expression-pluralize-and-trim") as GenUiGateResult.Allowed).payload.composed!!
        assertEquals(listOf("대기 목록", "2 items", "목록 보기"), card.nodes.map { it.text }.filter { it.isNotEmpty() })
    }

    @Test
    fun aReplayedMessageSurfaceIsShownClosed() {
        val entry = JsonObject(mapOf("fenceIndex" to JsonPrimitive(0), "block" to history("card.reply")))
        val result = evaluate(JsonArray(listOf(entry))) as GenUiGateResult.Allowed
        assertEquals(GenUiAllowedKind.COMPOSED, result.kind)
        assertEquals(false, result.isOpen)
    }

    @Test
    fun passwordFieldsAndSecretNamesAreRefusedOnEveryInput() {
        val refused = listOf(
            """{"component":"ChoicePicker","label":"PINNumber","options":[{"id":"a","label":"A"}]}""",
            """{"component":"DateTimeInput","type":"password"}""",
            """{"component":"Slider","value":{"@path":"/userPin"}}""",
            """{"component":"CheckBox","label":"OTPValue 저장"}""",
            """{"component":"TextField","label":"SSNNumber"}""",
            """{"component":"TextField","label":"API key"}""",
            """{"component":"TextField","label":"<script>"}""",
        ).filterNot { compose(it) == ComposedVerdict.Refused }
        assertEquals(emptyList<String>(), refused)
        assertTrue(compose("""{"component":"TextField","label":"shipping address"}""") is ComposedVerdict.Rendered)
    }

    @Test
    fun typedValuesReevaluateTextEnabledAndButtonWords() {
        val named = surface(
            """{"id":"root","component":"Card","child":"col"}""",
            """{"id":"col","component":"Column","children":["name","echo","go"]}""",
            """{"id":"name","component":"TextField","label":"이름","value":{"@path":"/name"}}""",
            """{"id":"echo","component":"Text","text":{"@call":"formatString","args":{"value":"${'$'}{/name} 님"}}}""",
            """{"id":"go","component":"Button","action":{"event":{"name":"card.reply"}},"child":"label",""" +
                """"enabled":{"@call":"required","args":{"value":{"@path":"/name"}}}}""",
            """{"id":"label","component":"Text","text":"보내기"}""",
        ).let(A2UiComposer::compose) as ComposedVerdict.Rendered
        assertEquals("false", named.card.buttons.single().value)
        val typed = A2UiComposer.live(named.card, mapOf("/name" to "남두")) as ComposedVerdict.Rendered
        assertEquals("true", typed.card.buttons.single().value)
        assertTrue(typed.card.nodes.any { it.text == "남두 님" })
    }

    @Test
    fun aNestedFormIsSplitAndTheButtonStaysOnTheLastPage() {
        val id = cards("composableCards").map { it.text("id") }.first { it.startsWith("comp-30") }
        val card = (shown(id) as GenUiGateResult.Allowed).payload.composed!!
        val pages = card.pages().map { page -> page.flatMap { it.flatten() } }
        assertEquals(2, pages.size)
        assertEquals(card.inputs, pages.flatten().filter { it.type.isInput })
        assertEquals(card.buttons, pages.last().filter { it.type == ComposedType.BUTTON })
    }

    @Test
    fun aMultipleSelectionPickerKeepsAnOrderedListInTheModelAndSendsEveryPick() {
        val options = """"options":[{"id":"a","label":"가"},{"id":"b","label":"나"},{"id":"c","label":"다"}]"""
        fun card(model: String, variant: String) = A2UiComposer.compose(
            surfaceWith(
                model,
                """{"id":"root","component":"Card","child":"col"}""",
                """{"id":"col","component":"Column","children":["pick","go"]}""",
                """{"id":"pick","component":"ChoicePicker","label":"대상","value":{"@path":"/picks"},$variant$options}""",
                """{"id":"go","component":"Button","text":"보내기","enabled":{"@call":"required","args":{"value":{"@path":"/picks"}}},""" +
                    """"action":{"event":{"name":"form.submit","context":{"picks":{"@path":"/picks"}}}}}""",
            ),
        ).let { (it as ComposedVerdict.Rendered).card }
        val multiple = """"variant":"multipleSelection","""
        val single = """"variant":"mutuallyExclusive","""

        val parsed = listOf(
            card("""{"picks":["b","b","a"]}""", ""),
            card("""{"picks":"b"}""", multiple),
            card("{}", multiple),
            card("""{"picks":"b"}""", single),
        ).map { it.inputs.single().multiple to it.inputs.single().picked() }
        assertEquals(listOf(true to listOf("b", "a"), true to listOf("b"), true to emptyList(), false to listOf("b")), parsed)

        val start = card("""{"picks":["b"]}""", multiple)
        fun toggle(from: ComposedCard, id: String): ComposedCard {
            val input = from.inputs.single()
            return (A2UiComposer.live(start, mapOf(input.key to input.toggled(input.value, id))) as ComposedVerdict.Rendered).card
        }
        val added = toggle(start, "a")
        assertEquals(listOf("b", "a"), added.surface?.dataModel?.get("picks"))
        assertEquals("대상: 나, 가", added.reply(added.buttons.single(), emptyMap()))
        val removed = toggle(added, "b")
        assertEquals(listOf("a"), removed.surface?.dataModel?.get("picks"))
        val emptied = toggle(removed, "a")
        assertEquals(emptyList<String>(), emptied.surface?.dataModel?.get("picks"))
        assertEquals("false", emptied.buttons.single().value)

        val restored = listOf("""{"picks":"b"}""", """{"picks":["b","b"]}""").map { model ->
            val card = card(model, multiple)
            val input = card.inputs.single()
            val back = input.toggled(input.toggled(input.value, "a"), "a")
            (A2UiComposer.live(card, mapOf(input.key to back)) as ComposedVerdict.Rendered).card.surface?.dataModel?.get("picks")
        }
        assertEquals(listOf(listOf("b"), listOf("b")), restored)
    }

    @Test
    fun requiredInputsAndChecksCloseTheButtonUntilTheyAreMet() {
        fun open(field: String, model: String, typed: Map<String, String> = emptyMap(), button: String = ""): Boolean {
            val composed = A2UiComposer.compose(
                surfaceWith(
                    model,
                    """{"id":"root","component":"Card","child":"col"}""",
                    """{"id":"col","component":"Column","children":["go","field"]}""",
                    """{"id":"field",$field}""",
                    """{"id":"go","component":"Button","text":"보내기",$button"action":{"event":{"name":"form.submit"}}}""",
                ),
            ) as ComposedVerdict.Rendered
            val live = A2UiComposer.live(composed.card, typed) as ComposedVerdict.Rendered
            return live.card.buttons.single().value == "true"
        }
        val pick = """"component":"ChoicePicker","variant":"multipleSelection","required":true,"options":[{"id":"a","label":"가"}]"""
        val bound = """$pick,"value":{"@path":"/v"}"""
        val text = """"component":"TextField","label":"이름","value":{"@path":"/v"}"""
        val rule = """[{"condition":{"@call":"required","args":{"value":{"@path":"/v"}}},"message":"고르세요"}]"""
        val cases = listOf(
            "empty list" to open(bound, """{"v":[]}"""),
            "blank entry" to open(bound, """{"v":[""]}"""),
            "unknown option" to open(bound, """{"v":["gone"]}"""),
            "picked" to open(bound, "{}", mapOf("/v" to """["a"]""")),
            "unbound empty" to open(pick, "{}"),
            "unbound picked" to open(pick, "{}", mapOf("field" to """["a"]""")),
            "blank text" to open("""$text,"required":true""", """{"v":" "}"""),
            "typed text" to open("""$text,"required":true""", "{}", mapOf("/v" to "남두")),
            "unchecked box" to open(""""component":"CheckBox","label":"동의","required":true,"value":{"@path":"/v"}""", """{"v":false}"""),
            "input check unmet" to open("""$text,"checks":$rule""", "{}"),
            "input check met" to open("""$text,"checks":$rule""", """{"v":"x"}"""),
            "button check unmet" to open(text, "{}", button = """"@checks":$rule,"""),
            "button check met" to open(text, """{"v":"x"}""", button = """"@checks":$rule,"""),
            "broken checks" to open("""$text,"checks":true""", """{"v":"x"}"""),
        )
        assertEquals(
            listOf("picked", "unbound picked", "typed text", "input check met", "button check met"),
            cases.filter { it.second }.map { it.first },
        )
    }

    @Test
    fun splitLabelsAreJudgedAsOnePhraseAndUnreadableConditionsStayClosed() {
        fun button(first: String, second: String, enabled: String = "true") = surface(
            """{"id":"root","component":"Card","child":"go"}""",
            """{"id":"go","component":"Button","children":["a","b"],"enabled":$enabled,"action":{"event":{"name":"card.reply"}}}""",
            """{"id":"a","component":"Text","text":"$first"}""",
            """{"id":"b","component":"Text","text":"$second"}""",
        ).let(A2UiComposer::compose)

        val allowed = button("확인", "후 계속") as ComposedVerdict.Rendered
        assertEquals("확인 후 계속", allowed.card.buttons.single().text)
        assertEquals(ComposedVerdict.Refused, button("승", "인"))
        val closed = listOf(
            """{"@call":"regex","args":{"value":"a","pattern":"a"}}""",
            """{"@call":"eq","args":{"a":1}}""",
            """{"@path":"/missing"}""",
        ).map { (button("보", "내기", it) as ComposedVerdict.Rendered).card.buttons.single().value }
        assertEquals(listOf("false", "false", "false"), closed)
    }

    private fun history(action: String): JsonObject = Json.parseToJsonElement(
        """{"messages":[{"version":"1.0","createSurface":{"surfaceId":"s","catalogId":"agentflow.a2ui.v1","root":"root",""" +
            """"components":[{"id":"root","component":"Card","child":"go"},""" +
            """{"id":"go","component":"Button","text":"보내기","action":{"event":{"name":"$action"}}}],"dataModel":{}}}]}""",
    ).jsonObject

    private fun surface(vararg components: String): A2UiSurface {
        return surfaceWith("{}", *components)
    }

    private fun surfaceWith(model: String, vararg components: String): A2UiSurface {
        val content = Json.parseToJsonElement("""{"components":[${components.joinToString(",")}],"dataModel":$model}""").jsonObject
        return requireNotNull(A2UiSurfaceReader.unlinked(content, "local"))
    }

    private fun compose(field: String): ComposedVerdict = A2UiComposer.compose(
        surface("""{"id":"root","component":"Card","child":"field"}""", """{"id":"field",${field.drop(1)}"""),
    )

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
