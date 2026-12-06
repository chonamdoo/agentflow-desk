package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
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

    @Test
    fun hostile04GenUiDuplicateOptionIds() {
        val fx = loadFixture("04-duplicate-option-ids.json")
        val choice = fx["genuiChoiceCase"]!!.jsonObject
        val allowed = evalObj(choice["input"]!!.jsonObject, "dup")
        assertEquals(2, allowed.payload.options.size)
        assertEquals(listOf("첫째 선택 장점"), allowed.payload.options[0].pros.map { it.text })
        assertEquals(listOf("둘째 선택 장점"), allowed.payload.options[1].pros.map { it.text })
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
            val expIds = exp["optionIds"]!!.jsonArray.map { it.jsonPrimitive.content }
            val expTitles = exp["optionTitles"]!!.jsonArray.map { it.jsonPrimitive.content }
            if (payload.options.map { it.id } != expIds) {
                failures += "$id: optionIds expected=$expIds actual=${payload.options.map { it.id }}"
            }
            if (payload.options.map { it.title } != expTitles) {
                failures += "$id: optionTitles expected=$expTitles actual=${payload.options.map { it.title }}"
            }
            if ((payload.triangulation != null) != exp["hasTriangulation"]!!.jsonPrimitive.boolean) {
                failures += "$id: hasTriangulation mismatch"
            }
            if ((payload.recommendation != null) != exp["hasRecommendation"]!!.jsonPrimitive.boolean) {
                failures += "$id: hasRecommendation mismatch"
            }
            val expUnv = exp["unverified"]!!.jsonArray
            if (payload.unverified.size != expUnv.size) {
                failures += "$id: unverified size expected=${expUnv.size} actual=${payload.unverified.size}"
            } else {
                for (i in expUnv.indices) {
                    val e = expUnv[i].jsonObject
                    val a = payload.unverified[i]
                    if (a.text != e["text"]!!.jsonPrimitive.content ||
                        a.code != e["code"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull
                    ) {
                        failures += "$id: unverified[$i] mismatch actual=$a expected=$e"
                    }
                }
            }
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
            if (payload.options.size != exp["optionsCount"]!!.jsonPrimitive.content.toInt()) {
                failures += "$id: optionsCount expected=0 actual=${payload.options.size}"
            }
            val expImpact = exp["blockImpactTexts"]!!.jsonArray.map { it.jsonPrimitive.content }
            if (payload.impact.map { it.text } != expImpact) {
                failures += "$id: blockImpactTexts expected=$expImpact actual=${payload.impact.map { it.text }}"
            }
            if ((payload.recommendation != null) != exp["hasRecommendation"]!!.jsonPrimitive.boolean) {
                failures += "$id: hasRecommendation mismatch"
            }
            val expUnv = exp["unverified"]!!.jsonArray
            if (payload.unverified.size != expUnv.size) {
                failures += "$id: unverified size expected=${expUnv.size} actual=${payload.unverified.size}"
            } else {
                for (i in expUnv.indices) {
                    val e = expUnv[i].jsonObject
                    val a = payload.unverified[i]
                    if (a.code != e["code"]?.takeUnless { it is JsonNull }?.jsonPrimitive?.contentOrNull) {
                        failures += "$id: unverified[$i] code expected=${e["code"]} actual=${a.code}"
                    }
                }
            }
        }
        assertTrue("06-optionless-form failures:\n${failures.joinToString("\n")}", failures.isEmpty())
    }
}
