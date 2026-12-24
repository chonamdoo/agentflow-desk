package com.agentflow.mobile.core.model

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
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
    }

    @Test
    fun hostile03TriangulationCanonicalPureModel() {
        val fx = loadFixture("03-triangulation-canonical.json")
        val forbiddenWords = fx["forbiddenWords"]!!.jsonArray.map { it.jsonPrimitive.content }
        val failures = mutableListOf<String>()
        for (elem in fx["cases"]!!.jsonArray) {
            val obj = elem.jsonObject
            val id = obj["id"]!!.jsonPrimitive.content
            val triObj = obj["triangulation"]!!.jsonObject
            val exp = obj["expected"]!!.jsonObject
            val expVisible = exp["visible"]!!.jsonPrimitive.boolean
            val expOutcome = exp["outcomeLabel"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
            val expInd = exp["independenceLabel"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
            val tri = DecisionEvidenceJsonParser.parseEvidenceJsonElement(
                JsonObject(mapOf("triangulation" to triObj)),
            ).first.triangulation
            val visible = tri?.isRenderable == true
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
        }
        assertTrue("03-triangulation-canonical failures:\n${failures.joinToString("\n")}", failures.isEmpty())
    }

    @Test
    fun hostile07MalformedFileLinePathPureModel() {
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
        assertTrue("07 pathCases failures:\n${failures.joinToString("\n")}", failures.isEmpty())
    }
}
