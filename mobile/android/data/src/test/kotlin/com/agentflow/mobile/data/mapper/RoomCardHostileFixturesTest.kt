package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.DecisionCardCopy
import com.agentflow.mobile.core.model.DecisionEvidenceSanitizer
import com.agentflow.mobile.core.model.DecisionUnverifiedItem
import com.agentflow.mobile.core.model.RoomCardEvidenceState
import com.agentflow.mobile.core.model.RoomOwnerCard
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class RoomCardHostileFixturesTest {

    private val json = Json { ignoreUnknownKeys = true }

    private fun hostileDir(): File {
        var dir: File? = File(System.getProperty("user.dir") ?: ".").canonicalFile
        while (dir != null) {
            val candidate = File(dir, "design/fixtures/decision-cards/hostile")
            if (candidate.isDirectory) return candidate
            dir = dir.parentFile
        }
        error("Could not locate design/fixtures/decision-cards/hostile from ${System.getProperty("user.dir")}")
    }

    private fun loadFixture(name: String): JsonObject =
        json.parseToJsonElement(File(hostileDir(), name).readText()).jsonObject

    private fun mapCard(optionsElem: JsonElement, evidenceElem: JsonElement?): RoomOwnerCard {
        val wire = buildMap<String, JsonElement> {
            put("cardId", JsonPrimitive("card-hostile"))
            put("kind", JsonPrimitive("action_proposal"))
            put("roomId", JsonPrimitive("room-hostile"))
            put("reason", JsonPrimitive("hostile"))
            put("status", JsonPrimitive("pending"))
            put("optionsJson", JsonPrimitive(optionsElem.toString()))
            if (evidenceElem != null && evidenceElem !is JsonNull) {
                put("evidenceJson", evidenceElem)
            }
        }
        return requireNotNull(DeskMappers.mapRoomOwnerCard(JsonObject(wire), "room-hostile"))
    }

    private fun stateWire(state: RoomCardEvidenceState): String = when (state) {
        RoomCardEvidenceState.LEGACY -> "legacy"
        RoomCardEvidenceState.MISSING_EVIDENCE -> "missing_evidence"
        RoomCardEvidenceState.PRESENT -> "present"
    }

    private fun strList(elem: JsonElement?): List<String> =
        elem?.jsonArray?.map { it.jsonPrimitive.content }.orEmpty()

    private fun strMatrix(elem: JsonElement?): List<List<String>> =
        elem?.jsonArray?.map { strList(it) }.orEmpty()

    private fun assertUnverifiedMatches(
        actual: List<DecisionUnverifiedItem>,
        expected: JsonArray,
        ctx: String,
    ) {
        assertEquals("$ctx: unverified size", expected.size, actual.size)
        for (i in expected.indices) {
            val exp = expected[i].jsonObject
            val act = actual[i]
            assertEquals("$ctx[$i].text", exp["text"]!!.jsonPrimitive.content, act.text)
            assertEquals(
                "$ctx[$i].optionId",
                exp["optionId"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull,
                act.optionId,
            )
            assertEquals(
                "$ctx[$i].field",
                exp["field"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull,
                act.field,
            )
            assertEquals("$ctx[$i].origin", exp["origin"]!!.jsonPrimitive.content, act.origin)
            assertEquals(
                "$ctx[$i].code",
                exp["code"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull,
                act.code,
            )
        }
    }

    @Test
    fun hostile01UrlSsrfCardCase() {
        val fx = loadFixture("01-url-ssrf.json")
        val cardFx = fx["cardCase"]!!.jsonObject
        val input = cardFx["input"]!!.jsonObject
        val expected = cardFx["expected"]!!.jsonObject
        val card = mapCard(input["options"]!!, input["evidence"])
        assertEquals(expected["evidenceState"]!!.jsonPrimitive.content, stateWire(card.evidenceState))
        assertEquals(strList(expected["keptProsTexts"]), card.options[0].claims.pros.map { it.text })
        assertEquals(
            strList(expected["keptLinkUrls"]),
            card.options[0].claims.pros.flatMap { it.evidence }.mapNotNull { it.safeLinkUrl },
        )
        assertUnverifiedMatches(card.evidence.unverified, expected["unverified"]!!.jsonArray, "01 cardCase")
    }

    @Test
    fun hostile02BidiControlTagCardCase() {
        val fx = loadFixture("02-bidi-control-tag.json")
        val cardFx = fx["cardCase"]!!.jsonObject
        val input = cardFx["input"]!!.jsonObject
        val expected = cardFx["expected"]!!.jsonObject
        val card = mapCard(input["options"]!!, input["evidence"])
        assertEquals(expected["evidenceState"]!!.jsonPrimitive.content, stateWire(card.evidenceState))
        assertEquals(strList(expected["keptImpactTexts"]), card.options[0].claims.impact.map { it.text })
        assertEquals(strList(expected["keptProsTexts"]), card.options[0].claims.pros.map { it.text })
        assertEquals(expected["recommendationReason"]!!.jsonPrimitive.content, card.evidence.recommendation?.reason)
        assertUnverifiedMatches(card.evidence.unverified, expected["unverified"]!!.jsonArray, "02 cardCase")
    }

    @Test
    fun hostile03TriangulationCanonical() {
        val fx = loadFixture("03-triangulation-canonical.json")
        val forbiddenWords = strList(fx["forbiddenWords"])
        val baseOpts = JsonArray(
            listOf(
                JsonObject(
                    mapOf(
                        "optionId" to JsonPrimitive("opt-1"),
                        "actionKind" to JsonPrimitive("save_research_artifact"),
                        "label" to JsonPrimitive("저장"),
                    ),
                ),
            ),
        )
        val failures = mutableListOf<String>()
        for (elem in fx["cases"]!!.jsonArray) {
            val obj = elem.jsonObject
            val id = obj["id"]!!.jsonPrimitive.content
            val triObj = obj["triangulation"]!!.jsonObject
            val exp = obj["expected"]!!.jsonObject
            val expVisible = exp["visible"]!!.jsonPrimitive.boolean
            val expOutcome = exp["outcomeLabel"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
            val expInd = exp["independenceLabel"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
            val expState = exp["roomEvidenceStateWhenOnlyTriangulation"]!!.jsonPrimitive.content

            val card = mapCard(baseOpts, JsonObject(mapOf("triangulation" to triObj)))
            val tri = card.evidence.triangulation
            val visible = card.evidence.hasRenderableTriangulation
            if (visible != expVisible) {
                failures += "$id: visible expected=$expVisible actual=$visible"
            }
            val actualOutcome = if (visible) tri?.parsedOutcome?.labelKo else null
            if (actualOutcome != expOutcome) {
                failures += "$id: outcomeLabel expected=$expOutcome actual=$actualOutcome"
            }
            val actualInd = if (visible) tri?.parsedIndependence?.labelKo else null
            if (actualInd != expInd) {
                failures += "$id: independenceLabel expected=$expInd actual=$actualInd"
            }
            for (word in forbiddenWords) {
                if (actualOutcome?.contains(word) == true || actualInd?.contains(word) == true) {
                    failures += "$id: forbidden word $word appeared in triangulation labels"
                }
            }
            val actualState = stateWire(card.evidenceState)
            if (actualState != expState) {
                failures += "$id: state expected=$expState actual=$actualState"
            }
            if (exp["forbidCanonicalProposerMatch"]?.jsonPrimitive?.boolean == true) {
                if (tri?.votes?.any { it.source == "proposer" || it.sourceLabelKo == "제안자" } == true) {
                    failures += "$id: spoofed proposer matched canonical label"
                }
            }
            if (exp["forbidCanonicalProviderPrefixMatch"]?.jsonPrimitive?.boolean == true) {
                if (tri?.votes?.any { it.source.startsWith("provider:") } == true) {
                    failures += "$id: spoofed provider matched canonical prefix"
                }
            }
        }
        assertTrue("03-triangulation-canonical failures:\n${failures.joinToString("\n")}", failures.isEmpty())
    }

    @Test
    fun hostile04DuplicateOptionIdsRoomCard() {
        val fx = loadFixture("04-duplicate-option-ids.json")
        val room = fx["roomCardCase"]!!.jsonObject
        val input = room["input"]!!.jsonObject
        val expected = room["expected"]!!.jsonObject
        val card = mapCard(input["options"]!!, input["evidence"])
        assertEquals(expected["optionsCount"]!!.jsonPrimitive.int, card.options.size)
        assertEquals(strMatrix(expected["perIndexProsTexts"]), card.options.map { o -> o.claims.pros.map { it.text } })
        assertEquals(strMatrix(expected["perIndexConsTexts"]), card.options.map { o -> o.claims.cons.map { it.text } })
        assertEquals(expected["recommendationOptionId"]!!.jsonPrimitive.content, card.evidence.recommendation?.optionId)
    }

    @Test
    fun hostile07MalformedLineEndAndEnvelope() {
        val fx = loadFixture("07-malformed-line-end-and-envelope.json")
        val failures = mutableListOf<String>()
        for (elem in fx["pathCases"]!!.jsonArray) {
            val obj = elem.jsonObject
            val id = obj["id"]!!.jsonPrimitive.content
            val path = obj["path"]!!.jsonPrimitive.content
            val valid = obj["valid"]!!.jsonPrimitive.boolean
            val actual = DecisionEvidenceSanitizer.validateFileLinePath(path) != null
            if (actual != valid) {
                failures += "path $id: expected=$valid actual=$actual"
            }
        }
        for (elem in fx["lineEndCases"]!!.jsonArray) {
            val obj = elem.jsonObject
            val id = obj["id"]!!.jsonPrimitive.content
            val claim = obj["claim"]!!.jsonObject
            val expKept = obj["expectedKept"]!!.jsonPrimitive.boolean
            val expCode = obj["expectedUnverifiedCode"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
            val opts = JsonArray(
                listOf(
                    JsonObject(
                        mapOf(
                            "optionId" to JsonPrimitive("opt-1"),
                            "actionKind" to JsonPrimitive("save_research_artifact"),
                            "label" to JsonPrimitive("저장"),
                            "impact" to JsonArray(listOf(claim)),
                        ),
                    ),
                ),
            )
            val card = mapCard(opts, JsonPrimitive("{}"))
            val kept = card.options[0].claims.impact.isNotEmpty()
            val code = card.evidence.unverified.firstOrNull()?.code
            if (kept != expKept || code != expCode) {
                failures += "lineEnd $id: kept expected=$expKept actual=$kept, code expected=$expCode actual=$code"
            }
        }
        val plainOpts = JsonArray(
            listOf(
                JsonObject(
                    mapOf(
                        "optionId" to JsonPrimitive("opt-1"),
                        "actionKind" to JsonPrimitive("save_research_artifact"),
                        "label" to JsonPrimitive("저장"),
                    ),
                ),
            ),
        )
        for (elem in fx["evidenceEnvelopeCases"]!!.jsonArray) {
            val obj = elem.jsonObject
            val id = obj["id"]!!.jsonPrimitive.content
            val expState = obj["expectedState"]!!.jsonPrimitive.content
            val expNotice = obj["expectedMissingNotice"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
            val card = mapCard(plainOpts, obj["evidenceJson"])
            val actualState = stateWire(card.evidenceState)
            if (actualState != expState) {
                failures += "envelope $id: expected=$expState actual=$actualState"
            }
            val actualNotice = if (card.evidenceState == RoomCardEvidenceState.MISSING_EVIDENCE) {
                DecisionCardCopy.MISSING_EVIDENCE_LABEL
            } else {
                null
            }
            if (actualNotice != expNotice) {
                failures += "envelope $id: missingNotice expected=$expNotice actual=$actualNotice"
            }
        }
        assertTrue(
            "07-malformed-line-end-and-envelope failures:\n${failures.joinToString("\n")}",
            failures.isEmpty(),
        )
    }
}
