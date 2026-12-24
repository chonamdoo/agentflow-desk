package com.agentflow.mobile.data.mapper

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
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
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
}
