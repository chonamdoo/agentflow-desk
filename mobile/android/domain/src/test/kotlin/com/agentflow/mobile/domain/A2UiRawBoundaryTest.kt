package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.agui.AgUiEventParser
import com.agentflow.mobile.core.agui.AgUiParseException
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import java.io.File
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class A2UiRawBoundaryTest {
    private val cases: List<JsonObject> by lazy { fixture("raw-boundary.json") }

    private fun fixture(name: String): List<JsonObject> {
        val file = generateSequence(File(System.getProperty("user.dir")).canonicalFile) { it.parentFile }
            .map { File(it, "design/fixtures/a2ui-replay/$name") }
            .first { it.isFile }
        return Json.parseToJsonElement(file.readText()).jsonArray.map { it.jsonObject }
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
    fun identityOfAStructurallyBrokenBlockIsNotSalvaged() {
        for (broken in listOf("""{"blockId":"saved","kind" "form"}""", """{"blockId":"saved",}""")) {
            val results = hydrate(broken, choice("second"))
            assertTrue((results[0] as GenUiGateResult.DegradedToProse).id.startsWith("genui:rejected-"))
            assertEquals("second", (results[1] as GenUiGateResult.Allowed).blockId)
        }
    }

    @Test
    fun mismatchedBracketsFailTheWholeResponse() {
        for (broken in listOf("""{"blockId":"saved","options":[}]""", """{"blockId":"saved","options":{"a":[1}]}""")) {
            assertThrows(SerializationException::class.java) { hydrate(broken, choice("second")) }
        }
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

    private fun stream(vararg frames: String): List<GenUiGateResult> {
        val state = frames.fold(AgUiStreamState()) { state, frame ->
            AgUiStateReducer.reduce(state, AgUiEventParser.parse(frame))
        }
        return GenUiActivityMapper.evaluate("봇", state.activities.values)
    }

    private fun snapshotFrame(content: String): String =
        """{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"genui","content":$content,"timestamp":1}"""

    private fun deltaFrame(patch: String): String =
        """{"type":"ACTIVITY_DELTA","messageId":"genui:saved","activityType":"genui","patch":$patch,"timestamp":2}"""

    @Test
    fun everyStreamedBlockHasTheSharedOutcome() {
        for (case in cases) {
            val name = case.getValue("name").jsonPrimitive.content
            val results = stream(snapshotFrame(case.getValue("raw").jsonPrimitive.content))
            val expected = if (case.getValue("accepted").jsonPrimitive.boolean) listOf("saved") else emptyList()
            assertEquals(name, expected, results.filterIsInstance<GenUiGateResult.Allowed>().map { it.blockId })
        }
    }

    @Test
    fun onlyAnOpenSessionCardCanBeSubmitted() {
        for (row in fixture("session-transitions.json")) {
            val name = row.getValue("name").jsonPrimitive.content
            var state = AgUiStreamState()
            var isOpen = false
            row.getValue("frames").jsonArray.zip(row.getValue("expected").jsonArray).forEachIndexed { index, (frame, expected) ->
                val event = try {
                    AgUiEventParser.parse(frame.jsonPrimitive.content)
                } catch (refused: AgUiParseException) {
                    null
                }
                if (event != null) state = AgUiStateReducer.reduce(state, event)
                val status = expected.jsonPrimitive.content
                if (status != "unchanged") isOpen = status == "open"
                val results = GenUiActivityMapper.evaluate("봇", state.activities.values)
                val allowed = results.filterIsInstance<GenUiGateResult.Allowed>().map { it.blockId }
                assertEquals("$name[$index]", if (isOpen) listOf("gen_1") else emptyList(), allowed)
            }
        }
    }

    @Test
    fun removingTheBlockIdDoesNotSubmitAsTheMessage() {
        val open = snapshotFrame(choice("gen_1"))
        assertEquals("gen_1", (stream(open).single() as GenUiGateResult.Allowed).blockId)
        val removed = stream(open, deltaFrame("""[{"op":"remove","path":"/blockId"}]""")).single()
        assertEquals("genui:gen_1", (removed as GenUiGateResult.DegradedToProse).id)

        val revived = stream(
            open,
            snapshotFrame("""{"blockId":"gen_1","note":01}"""),
            deltaFrame("""[{"op":"remove","path":"/a2uiRejected"}]"""),
            deltaFrame("""[{"op":"replace","path":"","value":${choice("gen_1")}}]"""),
        ).single()
        assertEquals("genui:gen_1", (revived as GenUiGateResult.DegradedToProse).id)
    }

    @Test
    fun anInvalidSurfaceIsNeverSubmittableUntilAFullSnapshot() {
        val open = snapshotFrame(choice("gen_1"))
        val surfaces = listOf("messages" to "[]", "components" to """[{"id":"root","component":"Unknown","text":"읽을 글"}]""")
        for ((key, value) in surfaces) {
            val add = deltaFrame("""[{"op":"add","path":"/$key","value":$value}]""")
            val remove = deltaFrame("""[{"op":"remove","path":"/$key"}]""")
            val body = Json.parseToJsonElement(choice("gen_1", "\"$key\":$value,")).jsonObject
            val direct = GenUiActivityMapper.evaluate("봇", listOf(AgUiActivity("genui:saved", "genui", body, 1L))).single()
            for (frames in listOf(arrayOf(open, add), arrayOf(open, add, remove), arrayOf(snapshotFrame(body.toString()), remove))) {
                val closed = stream(*frames).single() as GenUiGateResult.DegradedToProse
                assertEquals(key, direct, closed)
                assertEquals(key, "genui:gen_1", closed.id)
                assertTrue(closed.requestedType, closed.requestedType.startsWith("a2ui_rejected:"))
            }
            assertEquals(key, "gen_1", (stream(open, add, remove, open).single() as GenUiGateResult.Allowed).blockId)
        }
    }

    @Test
    fun repeatedStoredIdentityNeverReplacesAnotherCard() {
        val open = hydrate(choice("saved"))
        for (extra in listOf("\"blockId\":\"saved\",", "\"botId\":\"a\",\"botId\":\"a\",", "\"conversationId\":\"c\",\"conversationId\":\"d\",")) {
            val marker = hydrate(choice("saved", extra))
            assertTrue(extra, marker.single() is GenUiGateResult.DegradedToProse)
            val merged = GenUiActivityMapper.mergeMonotonic(open, marker, "c")
            assertTrue(extra, merged.any { it is GenUiGateResult.Allowed && it.blockId == "saved" && it.isOpen })
        }
    }

    @Test
    fun messageIdIsOnlyUsedForSubmissionWhenItIsExact() {
        val content = JsonObject(Json.parseToJsonElement(choice("saved")).jsonObject - "blockId")
        fun evaluate(messageId: String, body: JsonObject, type: String = "genui") =
            GenUiActivityMapper.evaluate("봇", listOf(AgUiActivity(messageId, type, body, 1L)))

        assertEquals("saved", (evaluate("genui:saved", content).single() as GenUiGateResult.Allowed).blockId)
        for (suffix in listOf("bot-\u212a", " ", "a b", "a".repeat(A2UiRawJson.IDENTIFIER_BYTES + 1))) {
            assertTrue(suffix, evaluate("genui:$suffix", content).single() is GenUiGateResult.DegradedToProse)
        }
        val explicitNull = JsonObject(content + ("blockId" to JsonNull))
        assertTrue(evaluate("genui:saved", explicitNull).single() is GenUiGateResult.DegradedToProse)
        assertTrue(evaluate("genui:saved", content, "genu\u0131").isEmpty())
    }

    @Test
    fun coreBlockWithAnInvalidInnerIdentityIsNotInteractive() {
        val block = Json.parseToJsonElement(choice("inner")).jsonObject
        fun evaluate(inner: JsonObject, entryId: String?): GenUiGateResult {
            val entry = mapOf("fenceIndex" to JsonPrimitive(0), "block" to inner) +
                listOfNotNull(entryId?.let { "blockId" to JsonPrimitive(it) })
            val item = JsonObject(mapOf("genuiBlocks" to JsonArray(listOf(JsonObject(entry)))))
            return GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item, 1L).single().result
        }
        assertEquals("i:0", (evaluate(block, "i:0") as GenUiGateResult.Allowed).blockId)
        for (id in listOf(JsonPrimitive("bot-\u212a"), JsonPrimitive(" "), JsonPrimitive(17), JsonNull, nestedElement(3))) {
            for (entryId in listOf(null, "i:0")) {
                val result = evaluate(JsonObject(block + ("blockId" to id)), entryId)
                assertTrue("$id: $result", result is GenUiGateResult.DegradedToProse)
            }
        }
        assertTrue(evaluate(JsonObject(block + ("botId" to JsonPrimitive(17))), "i:0") is GenUiGateResult.DegradedToProse)
    }

    @Test
    fun sessionBlockDepthStartsAtTheBlock() {
        fun guarded(depth: Int): JsonObject {
            val entry = """{"fenceIndex":0,"block":${choice("i:0", "\"meta\":${nested(depth)},")}}"""
            val raw = """{"items":[{"item":{"genuiBlocks":[$entry]}}]}"""
            return Json.parseToJsonElement(A2UiRawJson.guardSessionBlocks(raw)).jsonObject
                .getValue("items").jsonArray.single().jsonObject.getValue("item").jsonObject
        }
        fun evaluate(depth: Int) = GenUiActivityMapper.evaluateCoreBlocks("봇", "i", guarded(depth), 1L).single().result

        assertTrue(evaluate(A2UiRawJson.MAX_DEPTH) is GenUiGateResult.Allowed)
        assertTrue(evaluate(A2UiRawJson.MAX_DEPTH + 1) is GenUiGateResult.DegradedToProse)
    }

    private fun sessionBlocks(vararg entries: String, guarded: Boolean = true): List<GenUiGateResult> {
        val raw = """{"items":[{"item":{"genuiBlocks":[${entries.joinToString(",")}]}}]}"""
        val item = Json.parseToJsonElement(if (guarded) A2UiRawJson.guardSessionBlocks(raw) else raw).jsonObject
            .getValue("items").jsonArray.single().jsonObject.getValue("item").jsonObject
        return GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item, 1L).map { it.result }
    }

    private fun wide(nodes: Int): String = "[" + List(nodes - 1) { "1" }.joinToString(",") + "]"

    @Test
    fun sessionEntryMembersAreBoundedIndependentlyAndTogether() {
        val blockNodes = 8
        val full = choice("i:0", "\"meta\":${wide(A2UiRawJson.MAX_NODES - blockNodes)},")
        val over = choice("i:0", "\"meta\":${wide(A2UiRawJson.MAX_NODES - blockNodes + 1)},")
        assertTrue(A2UiRawJson.accepts(full))
        assertFalse(A2UiRawJson.accepts(over))

        val small = choice("i:0")
        val other = """{"fenceIndex":1,"block":${choice("other")}}"""
        val accepted = listOf(
            """{"fenceIndex":0,"block":$full}""",
            """{"fenceIndex":0,"block":$full,"x":${wide(63)}}""",
            """{"fenceIndex":0,"block":$small,"x":${nested(A2UiRawJson.MAX_DEPTH + 1)}}""",
        )
        val rejected = listOf(
            """{"fenceIndex":0,"block":$over}""",
            """{"fenceIndex":0,"block":$full,"x":${wide(64)}}""",
            """{"fenceIndex":0,"block":$small,"x":${wide(33_000)},"y":${wide(33_000)}}""",
            """{"fenceIndex":0,"block":$small,"x":${wide(A2UiRawJson.MAX_NODES + 1)}}""",
            """{"fenceIndex":0,"block":$small,"x":${nested(A2UiRawJson.MAX_DEPTH + 2)}}""",
            """{"fenceIndex":0,"block":$small,"patch":${nested(A2UiRawJson.MAX_DEPTH + 2)}}""",
        )
        for (guarded in listOf(true, false)) {
            accepted.forEachIndexed { index, entry ->
                val results = sessionBlocks(entry, other, guarded = guarded)
                assertEquals("$index", listOf("i:0", "i:1"), results.map { (it as GenUiGateResult.Allowed).blockId })
            }
            rejected.forEachIndexed { index, entry ->
                val results = sessionBlocks(entry, other, guarded = guarded)
                assertEquals("$index", 2, results.size)
                assertTrue("$index", results[0] is GenUiGateResult.DegradedToProse)
                assertEquals("$index", "i:1", (results[1] as GenUiGateResult.Allowed).blockId)
            }
        }
    }

    @Test
    fun botIdIsExactInTheBlockAndItsSessionEntry() {
        fun outcomes(botId: String): List<GenUiGateResult> {
            val block = choice("saved", "\"botId\":$botId,")
            return hydrate(block) +
                sessionBlocks("""{"fenceIndex":0,"block":$block}""") +
                sessionBlocks("""{"fenceIndex":0,"botId":$botId,"block":${choice("saved")}}""")
        }

        val longest = "a".repeat(A2UiRawJson.IDENTIFIER_BYTES)
        for (botId in listOf("\"bot-K\"", "\"a._:/-9\"", "\"$longest\"")) {
            val results = outcomes(botId)
            assertEquals(botId, 3, results.size)
            assertTrue(botId, results.all { it is GenUiGateResult.Allowed })
        }
        val invalid = listOf("\"bot-\\u212a\"", "\"a b\"", "\" bot-K\"", "\"bot-K \"", "\"-bot\"", "\" \"", "\"\"", "null", "17", "\"${longest}a\"")
        for (botId in invalid) {
            val results = outcomes(botId)
            assertEquals(botId, 3, results.size)
            assertTrue(botId, results.all { it is GenUiGateResult.DegradedToProse })
        }
    }

    @Test
    fun storedMetadataMustBeFiniteAndCarryATextBotId() {
        for (extra in listOf("\"meta\":[1e400],", "\"meta\":{\"n\":-1e400},", "\"botId\":17,", "\"botId\":null,", "\"botId\":{},")) {
            val result = hydrate(choice("saved", extra)).single()
            assertEquals(extra, "genui:saved", (result as GenUiGateResult.DegradedToProse).id)
        }
        assertTrue(hydrate(choice("saved", "\"botId\":\"17\",\"meta\":[0e400],")).single() is GenUiGateResult.Allowed)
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

    private val reset = """{"type":"STATE_SNAPSHOT","snapshot":{},"timestamp":5}"""

    private fun live(messageId: String, content: String): String =
        """{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:$messageId","activityType":"genui","content":$content,"timestamp":5}"""

    private fun show(vararg frames: String): List<GenUiGateResult> {
        var state = AgUiStreamState()
        var shown = emptyList<GenUiGateResult>()
        for (frame in frames) {
            state = AgUiStateReducer.reduce(state, AgUiEventParser.parse(frame, streamBotId = "bot-a"))
            shown = GenUiActivityMapper.mergeMonotonic(shown, GenUiActivityMapper.evaluate("봇", state.activities.values), null)
        }
        return shown
    }

    @Test
    fun everyMessageOfABlockSharesItsSubmission() {
        val open = live("first", choice("gen_1"))
        val submitted = live("second", choice("gen_1", "\"status\":\"submitted\","))
        val sequences = listOf(
            listOf(open, submitted),
            listOf(submitted, open),
            listOf(open, submitted, open),
            listOf(open, submitted, reset, open),
            listOf(open, submitted, reset, live("third", choice("gen_1"))),
        )
        for (frames in sequences) {
            val card = show(*frames.toTypedArray()).single() as GenUiGateResult.Allowed
            assertTrue("$frames", card.isSubmitted)
            assertEquals("$frames", "genui:gen_1", card.id)
        }

        val reused = show(open, submitted, reset, live("first", choice("gen_2"))).map { it as GenUiGateResult.Allowed }
        assertEquals(listOf("genui:gen_1", "genui:gen_2"), reused.map { it.id })
        assertEquals(listOf(false, true), reused.map { it.isOpen })
    }

    @Test
    fun aRejectedCardNeverCountsAsSubmitted() {
        val open = live("first", choice("gen_1"))
        val claim = "\"status\":\"submitted\","
        val rejected = listOf(
            live("first", choice("gen_1", claim + "\"messages\":[],")),
            live("first", choice("gen_1", claim + "\"components\":[1],")),
            live("first", """{"blockId":"gen_1",$claim"kind":"approval_button"}"""),
        )
        for (frame in rejected) {
            assertTrue(frame, show(frame).single() is GenUiGateResult.DegradedToProse)
            assertTrue(frame, (show(frame, open).single() as GenUiGateResult.Allowed).isOpen)
            assertTrue(frame, (show(frame, reset, open).single() as GenUiGateResult.Allowed).isOpen)
        }
    }

    @Test
    fun aForbiddenKindClosesTheOpenCardOfItsBlock() {
        val open = live("first", choice("gen_1"))
        val forbidden = live("first", """{"blockId":"gen_1","kind":"approval_button","title":"승인"}""")
        for (frames in listOf(listOf(open, forbidden), listOf(open, forbidden, reset))) {
            val closed = show(*frames.toTypedArray()).single() as GenUiGateResult.DegradedToProse
            assertEquals("genui:gen_1", closed.id)
            val cached = hydrate(choice("gen_1"), choice("other"))
            val kept = GenUiActivityMapper.withoutClosedCards(cached, listOf(closed))
            assertEquals(listOf("other"), kept.map { (it as GenUiGateResult.Allowed).blockId })
        }
        assertTrue((show(open, forbidden, open).single() as GenUiGateResult.Allowed).isOpen)
        val submitted = live("first", choice("gen_1", "\"status\":\"submitted\","))
        assertTrue((show(submitted, forbidden).single() as GenUiGateResult.Allowed).isSubmitted)
    }
}
