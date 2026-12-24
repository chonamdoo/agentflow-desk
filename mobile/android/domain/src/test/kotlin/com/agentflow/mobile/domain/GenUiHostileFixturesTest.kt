package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.DecisionUnverifiedItem
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiHostileFixturesTest {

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

    private fun evalObj(obj: JsonObject, id: String): GenUiGateResult.Allowed =
        GenUiActivityMapper.evaluate(
            botDisplayName = "설계 봇",
            activities = listOf(AgUiActivity("genui:$id", "genui", obj, 1L)),
        ).single() as GenUiGateResult.Allowed

    private fun strList(elem: JsonElement?): List<String> =
        elem?.jsonArray?.map { it.jsonPrimitive.content }.orEmpty()

    private fun strMatrix(elem: JsonElement?): List<List<String>> =
        elem?.jsonArray?.map { strList(it) }.orEmpty()

    private fun unverifiedFailures(
        actual: List<DecisionUnverifiedItem>,
        expected: JsonArray,
        ctx: String,
    ): List<String> {
        if (actual.size != expected.size) {
            return listOf("$ctx: unverified size expected=${expected.size} actual=${actual.size}")
        }
        val errs = mutableListOf<String>()
        for (i in expected.indices) {
            val e = expected[i].jsonObject
            val a = actual[i]
            val expText = e["text"]!!.jsonPrimitive.content
            val expOptId = e["optionId"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
            val expField = e["field"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
            val expOrigin = e["origin"]!!.jsonPrimitive.content
            val expCode = e["code"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
            if (a.text != expText || a.optionId != expOptId || a.field != expField || a.origin != expOrigin || a.code != expCode) {
                errs += "$ctx[$i]: mismatch actual=$a expected=$e"
            }
        }
        return errs
    }

    @Test
    fun hostile04GenUiDuplicateOptionIds() {
        val fx = loadFixture("04-duplicate-option-ids.json")
        val choice = fx["genuiChoiceCase"]!!.jsonObject
        val expected = choice["expected"]!!.jsonObject
        val allowed = evalObj(choice["input"]!!.jsonObject, "dup")
        assertEquals(expected["optionsCount"]!!.jsonPrimitive.int, allowed.payload.options.size)
        assertEquals(
            strMatrix(expected["perIndexProsTexts"]),
            allowed.payload.options.map { opt -> opt.pros.map { it.text } },
        )
    }

    @Test
    fun hostile05ContainerPrecedence() {
        val fx = loadFixture("05-container-precedence.json")
        val failures = mutableListOf<String>()
        for (elem in fx["cases"]!!.jsonArray) {
            val obj = elem.jsonObject
            val id = obj["id"]!!.jsonPrimitive.content
            val exp = obj["expected"]!!.jsonObject
            val allowed = evalObj(obj["input"]!!.jsonObject, id)
            val payload = allowed.payload
            val expIds = strList(exp["optionIds"])
            val expTitles = strList(exp["optionTitles"])
            if (payload.options.map { it.id } != expIds) {
                failures += "$id: optionIds expected=$expIds actual=${payload.options.map { it.id }}"
            }
            if (payload.options.map { it.title } != expTitles) {
                failures += "$id: optionTitles expected=$expTitles actual=${payload.options.map { it.title }}"
            }
            val firstPros = payload.options.firstOrNull()?.pros?.map { it.text }.orEmpty()
            val expFirstPros = strList(exp["firstOptionProsTexts"])
            if (firstPros != expFirstPros) {
                failures += "$id: firstOptionProsTexts expected=$expFirstPros actual=$firstPros"
            }
            if ((payload.triangulation != null) != exp["hasTriangulation"]!!.jsonPrimitive.boolean) {
                failures += "$id: hasTriangulation mismatch"
            }
            if ((payload.recommendation != null) != exp["hasRecommendation"]!!.jsonPrimitive.boolean) {
                failures += "$id: hasRecommendation mismatch"
            }
            val expRecId = exp["recommendationOptionId"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
            if (expRecId != null && payload.recommendation?.optionId != expRecId) {
                failures += "$id: recommendationOptionId expected=$expRecId actual=${payload.recommendation?.optionId}"
            }
            failures += unverifiedFailures(payload.unverified, exp["unverified"]!!.jsonArray, "05 $id")
        }
        assertTrue("05-container-precedence failures:\n${failures.joinToString("\n")}", failures.isEmpty())
    }

    @Test
    fun hostile06OptionlessForm() {
        val fx = loadFixture("06-optionless-form.json")
        val failures = mutableListOf<String>()
        for (elem in fx["cases"]!!.jsonArray) {
            val obj = elem.jsonObject
            val id = obj["id"]!!.jsonPrimitive.content
            val exp = obj["expected"]!!.jsonObject
            val allowed = evalObj(obj["input"]!!.jsonObject, id)
            val payload = allowed.payload
            val expOptsCount = exp["optionsCount"]!!.jsonPrimitive.int
            if (payload.options.size != expOptsCount) {
                failures += "$id: optionsCount expected=$expOptsCount actual=${payload.options.size}"
            }
            val expImpact = strList(exp["blockImpactTexts"])
            if (payload.impact.map { it.text } != expImpact) {
                failures += "$id: blockImpactTexts expected=$expImpact actual=${payload.impact.map { it.text }}"
            }
            if ((payload.recommendation != null) != exp["hasRecommendation"]!!.jsonPrimitive.boolean) {
                failures += "$id: hasRecommendation mismatch"
            }
            failures += unverifiedFailures(payload.unverified, exp["unverified"]!!.jsonArray, "06 $id")
        }
        assertTrue("06-optionless-form failures:\n${failures.joinToString("\n")}", failures.isEmpty())
    }
}
