package com.agentflow.mobile.core.model

import java.io.File
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class DecisionCardHostileFixturesTest {

    private val json = Json { ignoreUnknownKeys = true }

    private fun hostileDir(): File {
        var dir: File? = File(System.getProperty("user.dir")).canonicalFile
        while (dir != null) {
            val candidate = File(dir, "design/fixtures/decision-cards/hostile")
            if (candidate.isDirectory) return candidate
            dir = dir.parentFile
        }
        error("Could not locate design/fixtures/decision-cards/hostile from ${System.getProperty("user.dir")}")
    }

    private fun loadFixture(name: String): JsonObject =
        json.parseToJsonElement(File(hostileDir(), name).readText()).jsonObject

    private fun normalizeRoomCardFixture(
        optionsArr: JsonArray,
        evidenceElem: kotlinx.serialization.json.JsonElement?,
    ): RoomOwnerCard {
        val rawOptions = optionsArr.map { elem ->
            val obj = elem.jsonObject
            val optionId = obj["optionId"]?.jsonPrimitive?.contentOrNull.orEmpty()
            val kind = RoomCardActionKind.fromWire(obj["actionKind"]?.jsonPrimitive?.contentOrNull)
                ?: RoomCardActionKind.DISMISS
            val label = obj["label"]?.jsonPrimitive?.contentOrNull.orEmpty()
            RoomOwnerCardOption(
                optionId = optionId,
                actionKind = kind,
                label = label,
                claims = DecisionEvidenceJsonParser.parseOptionClaims(obj),
            )
        }
        val (rawEv, isEmptyEnvelope) = DecisionEvidenceJsonParser.parseEvidenceJsonElement(evidenceElem)
        val normalized = DecisionEvidenceSanitizer.normalizeStoredDecision(
            optionEntries = rawOptions.map { it.optionId to it.claims },
            blockClaims = DecisionOptionClaims(),
            rawEvidence = rawEv,
        )
        val options = rawOptions.zip(normalized.optionClaims) { opt, (_, claims) ->
            opt.copy(claims = claims)
        }.toImmutableList()
        val evidenceJsonRaw = when (evidenceElem) {
            is JsonPrimitive -> if (evidenceElem.isString) evidenceElem.contentOrNull else null
            is JsonObject -> evidenceElem.toString()
            else -> null
        }
        return RoomOwnerCard(
            cardId = "card-hostile",
            kind = RoomOwnerCardKind.ACTION_PROPOSAL,
            options = options,
            evidenceJson = evidenceJsonRaw,
            evidence = normalized.evidence,
            hasEmptyEvidenceEnvelope = isEmptyEnvelope,
        )
    }

    @Test
    fun hostile01UrlSsrf() {
        val fx = loadFixture("01-url-ssrf.json")
        val failures = mutableListOf<String>()
        for (elem in fx["urlCases"]!!.jsonArray) {
            val obj = elem.jsonObject
            val id = obj["id"]!!.jsonPrimitive.content
            val url = obj["url"]!!.jsonPrimitive.content
            val expected = obj["clickable"]!!.jsonPrimitive.boolean
            val actual = DecisionEvidenceSanitizer.safeExternalUrl(url) != null
            if (actual != expected) {
                failures += "$id: url=$url expected=$expected actual=$actual"
            }
        }
        assertTrue("01-url-ssrf failures:\n${failures.joinToString("\n")}", failures.isEmpty())

        val cardFx = fx["cardCase"]!!.jsonObject
        val input = cardFx["input"]!!.jsonObject
        val expected = cardFx["expected"]!!.jsonObject
        val card = normalizeRoomCardFixture(input["options"]!!.jsonArray, input["evidence"])
        assertEquals(RoomCardEvidenceState.PRESENT, card.evidenceState)
        assertEquals(
            expected["keptProsTexts"]!!.jsonArray.map { it.jsonPrimitive.content },
            card.options[0].claims.pros.map { it.text },
        )
        assertEquals(
            expected["keptLinkUrls"]!!.jsonArray.map { it.jsonPrimitive.content },
            card.options[0].claims.pros.flatMap { it.evidence }.mapNotNull { it.safeLinkUrl },
        )
        val expUnv = expected["unverified"]!!.jsonArray
        assertEquals(expUnv.size, card.evidence.unverified.size)
        assertEquals(expUnv[0].jsonObject["code"]!!.jsonPrimitive.content, card.evidence.unverified[0].code)
    }

    @Test
    fun hostile02BidiControlTag() {
        val fx = loadFixture("02-bidi-control-tag.json")
        for (elem in fx["textCases"]!!.jsonArray) {
            val obj = elem.jsonObject
            val id = obj["id"]!!.jsonPrimitive.content
            val input = obj["input"]!!.jsonPrimitive.content
            val keepNl = obj["preserveNewlines"]!!.jsonPrimitive.boolean
            val expected = obj["expected"]!!.jsonPrimitive.content
            assertEquals("textCase $id", expected, DecisionEvidenceSanitizer.cleanText(input, keepNl))
        }

        val cardFx = fx["cardCase"]!!.jsonObject
        val input = cardFx["input"]!!.jsonObject
        val expected = cardFx["expected"]!!.jsonObject
        val card = normalizeRoomCardFixture(input["options"]!!.jsonArray, input["evidence"])
        assertEquals(
            expected["keptImpactTexts"]!!.jsonArray.map { it.jsonPrimitive.content },
            card.options[0].claims.impact.map { it.text },
        )
        assertTrue(card.options[0].claims.pros.isEmpty())
        assertEquals(expected["recommendationReason"]!!.jsonPrimitive.content, card.evidence.recommendation?.reason)
        val expUnv = expected["unverified"]!!.jsonArray
        assertEquals(expUnv.size, card.evidence.unverified.size)
        for (i in expUnv.indices) {
            val exp = expUnv[i].jsonObject
            val act = card.evidence.unverified[i]
            assertEquals(exp["text"]!!.jsonPrimitive.content, act.text)
            assertEquals(exp["code"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull, act.code)
        }
    }

    @Test
    fun hostile03TriangulationCanonical() {
        val fx = loadFixture("03-triangulation-canonical.json")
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

            val card = normalizeRoomCardFixture(baseOpts, JsonObject(mapOf("triangulation" to triObj)))
            val tri = card.evidence.triangulation
            val visible = card.evidence.hasRenderableTriangulation
            if (visible != expVisible) {
                failures += "$id: visible expected=$expVisible actual=$visible"
            }
            if (expVisible && tri?.parsedOutcome?.labelKo != expOutcome) {
                failures += "$id: outcomeLabel expected=$expOutcome actual=${tri?.parsedOutcome?.labelKo}"
            }
            if (expInd == null && visible && tri?.parsedIndependence != null) {
                failures += "$id: independence expected=null actual=${tri.parsedIndependence}"
            }
            val actualState = when (card.evidenceState) {
                RoomCardEvidenceState.LEGACY -> "legacy"
                RoomCardEvidenceState.MISSING_EVIDENCE -> "missing_evidence"
                RoomCardEvidenceState.PRESENT -> "present"
            }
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
    fun hostile04DuplicateOptionIds() {
        val fx = loadFixture("04-duplicate-option-ids.json")
        val room = fx["roomCardCase"]!!.jsonObject
        val input = room["input"]!!.jsonObject
        val card = normalizeRoomCardFixture(input["options"]!!.jsonArray, input["evidence"])
        assertEquals(2, card.options.size)
        assertEquals(listOf("첫째 장점"), card.options[0].claims.pros.map { it.text })
        assertEquals(listOf("둘째 단점"), card.options[1].claims.cons.map { it.text })
        assertEquals("dup", card.evidence.recommendation?.optionId)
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
            val card = normalizeRoomCardFixture(opts, JsonPrimitive("{}"))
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
            val card = normalizeRoomCardFixture(plainOpts, obj["evidenceJson"])
            val actualState = when (card.evidenceState) {
                RoomCardEvidenceState.LEGACY -> "legacy"
                RoomCardEvidenceState.MISSING_EVIDENCE -> "missing_evidence"
                RoomCardEvidenceState.PRESENT -> "present"
            }
            if (actualState != expState) {
                failures += "envelope $id: expected=$expState actual=$actualState"
            }
        }
        assertTrue(
            "07-malformed-line-end-and-envelope failures:\n${failures.joinToString("\n")}",
            failures.isEmpty(),
        )
    }
}
