package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiCoreGroundedBlocksTest {

    private fun fixtureBlocks(): JsonArray {
        var dir: File? = File(System.getProperty("user.dir")).canonicalFile
        while (dir != null) {
            val candidate = File(dir, "design/fixtures/decision-cards/core-a2ui/01-grounding-choice-list.json")
            if (candidate.isFile) {
                return Json.parseToJsonElement(candidate.readText()).jsonObject["expected"]!!.jsonObject["genuiBlocks"]!!.jsonArray
            }
            dir = dir.parentFile
        }
        error("core-a2ui fixture not found")
    }

    private fun item(blocks: List<JsonObject>) =
        JsonObject(mapOf("text" to JsonPrimitive("원문"), "genuiBlocks" to JsonArray(blocks)))

    private fun entry(fenceIndex: Int, block: JsonObject) =
        JsonObject(mapOf("fenceIndex" to JsonPrimitive(fenceIndex), "block" to block))

    @Test
    fun rendersCoreNormalizedBlockWithGroundingCodesUnderUnverified() {
        val blocks = fixtureBlocks().map { JsonObject(it.jsonObject + ("blockId" to JsonPrimitive("item-1:0"))) }

        val core = GenUiActivityMapper.evaluateCoreBlocks("설계 봇", "item-1", item(blocks), 1L).single()
        val result = core.result as GenUiGateResult.Allowed

        assertEquals(0, core.fenceIndex)
        assertEquals(GenUiAllowedKind.SELECT_LIST, result.kind)
        assertEquals(listOf("a", "b"), result.payload.options.map { it.id })
        assertEquals("lib.rs 한 곳", result.payload.options[0].impact.single().text)
        assertEquals("a", result.payload.recommendation?.optionId)
        assertEquals(listOf("없는 파일 근거", "줄 초과 근거"), result.payload.unverified.map { it.text })
        assertEquals(listOf("(파일 없음)", "(줄 범위 밖)"), result.payload.unverified.map { it.codeNoteKo })
        assertNotNull(result.blockId)
    }

    @Test
    fun optionNameFallsBackFromTitleToLabelToIdWithoutDroppingOptions() {
        val block = Json.parseToJsonElement(
            """{"kind":"choice_list","title":"고르기","content":{"options":[{"id":"a","title":"안 A"},{"id":"b","label":"안 B"},{"id":"c"}]}}""",
        ).jsonObject

        val result = GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item(listOf(entry(0, block))), 1L).single().result as GenUiGateResult.Allowed

        assertEquals(listOf("a", "b", "c"), result.payload.options.map { it.id })
        assertEquals(listOf("안 A", "안 B", "c"), result.payload.options.map { it.displayName })
    }

    @Test
    fun groundingSkippedIsCarriedAndNestedKindIsNotLifted() {
        val block = Json.parseToJsonElement(
            """{"kind":"choice_list","title":"T","content":{"options":[{"id":"a","title":"A"}],"groundingSkipped":3}}""",
        ).jsonObject
        val nestedOnly = Json.parseToJsonElement(
            """{"title":"T","content":{"kind":"choice_list","options":[{"id":"a","title":"A"}]}}""",
        ).jsonObject

        assertTrue(GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item(listOf(entry(0, nestedOnly))), 1L).isEmpty())
        val core = GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item(listOf(entry(2, block))), 1L).single()
        val result = core.result as GenUiGateResult.Allowed

        assertEquals(2, core.fenceIndex)
        assertEquals(GenUiAllowedKind.SELECT_LIST, result.kind)
        assertEquals(3, result.payload.groundingSkipped)
    }

    @Test
    fun entriesWithoutKindOrFenceIndexProduceNoRenderedBlock() {
        val noKind = Json.parseToJsonElement("""{"title":"T","content":{"options":[{"id":"a"}]}}""").jsonObject
        val ok = Json.parseToJsonElement("""{"kind":"choice_list","content":{"options":[{"id":"a","title":"A"}]}}""").jsonObject
        val noIndex = JsonObject(mapOf("block" to ok))

        val item = JsonObject(mapOf("genuiBlocks" to JsonArray(listOf(entry(0, noKind), noIndex, entry(1, ok)))))

        assertEquals(listOf(1), GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item, 1L).map { it.fenceIndex })
        assertTrue(GenUiActivityMapper.evaluateCoreBlocks("봇", "i", JsonObject(emptyMap()), 1L).isEmpty())
    }

    @Test
    fun optionIdIsCleanedOfControlBidiAndRustWhitespaceAndUsedAsTitleFallback() {
        val block = Json.parseToJsonElement(
            """{"kind":"choice_list","title":"T","content":{"options":[{"id":"\u0085a\u202E\u0085"},{"id":"b\u0007c","title":"B"},{"id":"\u0085\u00A0"}]}}""",
        ).jsonObject

        val result = GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item(listOf(entry(0, block))), 1L).single().result as GenUiGateResult.Allowed

        assertEquals(listOf("a", "bc"), result.payload.options.map { it.id })
        assertEquals(listOf("a", "B"), result.payload.options.map { it.displayName })
    }

    @Test
    fun rootSurfaceKeysAreStrippedOnlyForChoiceList() {
        val options = """"content":{"options":[{"id":"a","title":"A"}]}"""
        val choice = Json.parseToJsonElement("""{"kind":"choice_list","title":"T",$options,"components":[1],"messages":[2],"a2ui":{"components":[3]}}""").jsonObject
        val form = Json.parseToJsonElement("""{"kind":"form","title":"T",$options,"a2ui":{"components":[3]}}""").jsonObject

        val choiceResult = GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item(listOf(entry(0, choice))), 1L).single().result
        val formResult = GenUiActivityMapper.evaluateCoreBlocks("봇", "i", item(listOf(entry(0, form))), 1L).single().result

        assertEquals(GenUiAllowedKind.SELECT_LIST, (choiceResult as GenUiGateResult.Allowed).kind)
        assertTrue(formResult !is GenUiGateResult.Allowed)
    }
}
