package com.agentflow.mobile.core.model

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class InlineA2UiFencesTest {

    private fun fixtureCases() = run {
        var dir: File? = File(System.getProperty("user.dir")).canonicalFile
        while (dir != null) {
            val candidate = File(dir, "design/fixtures/decision-cards/core-a2ui/02-fence-extraction.json")
            if (candidate.isFile) return@run Json.parseToJsonElement(candidate.readText()).jsonObject["cases"]!!.jsonArray
            dir = dir.parentFile
        }
        error("fence extraction fixture not found")
    }

    @Test
    fun everySharedFixtureCaseYieldsTheSameFencesAndRemainingText() {
        val cases = fixtureCases()
        assertTrue(cases.size >= 8)
        cases.forEach { case ->
            val obj = case.jsonObject
            val id = obj["id"]!!.jsonPrimitive.content
            val text = obj["text"]!!.jsonPrimitive.content
            val expected = obj["expected"]!!.jsonObject
            val expectedFences = expected["fences"]!!.jsonArray.map { it.jsonObject["index"]!!.jsonPrimitive.int to it.jsonObject["json"]!!.jsonPrimitive.content }

            val fences = InlineA2UiFences.extract(text)

            assertEquals(id, expectedFences, fences.map { it.index to it.json })
            assertEquals(id, expected["textWithoutTargetFences"]!!.jsonPrimitive.content, InlineA2UiFences.strip(text, fences.map { it.index }))
        }
    }

    @Test
    fun stripRemovesOnlyTheRequestedFenceIndices() {
        val text = "앞\n```genui\n{\"a\":1}\n```\n중간\n```A2UI\n{\"b\":2}\n```\n뒤"

        assertEquals("앞\n중간\n```A2UI\n{\"b\":2}\n```\n뒤", InlineA2UiFences.strip(text, listOf(0)))
        assertEquals("앞\n```genui\n{\"a\":1}\n```\n중간\n뒤", InlineA2UiFences.strip(text, listOf(1)))
        assertEquals("앞\n중간\n뒤", InlineA2UiFences.strip(text, listOf(0, 1)))
        assertEquals(text, InlineA2UiFences.strip(text, emptyList()))
    }

    @Test
    fun tagComparisonIsAsciiCaseInsensitiveOnly() {
        assertEquals(1, InlineA2UiFences.extract("```A2UI\n{}\n```").size)
        assertEquals(1, InlineA2UiFences.extract("```GenUI\n{}\n```").size)
        assertTrue(InlineA2UiFences.extract("```a2u\u0131\n{}\n```").isEmpty())
        assertTrue(InlineA2UiFences.extract("```gen\u0131ui\n{}\n```").isEmpty())
        assertTrue(InlineA2UiFences.extract("```a2ui\u001f\n{}\n```").isEmpty())
    }
}
