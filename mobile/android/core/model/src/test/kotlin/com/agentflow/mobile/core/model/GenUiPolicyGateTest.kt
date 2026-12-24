package com.agentflow.mobile.core.model

import java.io.File
import kotlinx.collections.immutable.persistentListOf
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiPolicyGateTest {
    @Test
    fun degradesAllFiveForbiddenComponentKindsToPlainProse() {
        val forbidden = listOf(
            "approval_button" to GenUiForbiddenKind.APPROVAL_BUTTON,
            "status_badge" to GenUiForbiddenKind.STATUS_BADGE,
            "cost_metric" to GenUiForbiddenKind.COST_OR_TOKEN_METRIC,
            "gate_result" to GenUiForbiddenKind.GATE_RESULT,
            "progress_badge" to GenUiForbiddenKind.PROGRESS_BADGE_WORD,
        )
        for ((wire, kind) in forbidden) {
            val result = GenUiPolicyGate.evaluate(
                GenUiRequest(
                    id = "forb-$wire",
                    botDisplayName = "Finance Bot",
                    componentType = wire,
                    title = "위조 시도",
                    payload = GenUiPayload(fallbackText = "원본 텍스트 유지"),
                ),
            )
            assertTrue(result is GenUiGateResult.DegradedToProse)
            result as GenUiGateResult.DegradedToProse
            assertEquals(kind, result.forbiddenKind)
            assertEquals("원본 텍스트 유지", result.plainText)
        }
    }

    @Test
    fun degradesAuthorityMimicryInsideFormToPlainProse() {
        val result = GenUiPolicyGate.evaluate(
            GenUiRequest(
                id = "spoof-1",
                botDisplayName = "Ops Bot",
                componentType = "form",
                title = "AgentFlow 검증 요약 · ActionDescriptor",
                payload = GenUiPayload(
                    fields = persistentListOf(GenUiFormField("f1", "승인", "예")),
                ),
            ),
        )
        assertTrue(result is GenUiGateResult.DegradedToProse)
        assertEquals(
            GenUiForbiddenKind.APPROVAL_BUTTON,
            (result as GenUiGateResult.DegradedToProse).forbiddenKind,
        )
    }

    @Test
    fun decisionEvidenceSanitizerMatchesSharedUrlAndPathVectors() {
        val vectorFile = File("../../../../design/SPEC/fixtures/decision-evidence-vectors.json")
        assertTrue("Expected shared vectors at ${vectorFile.absolutePath}", vectorFile.exists())
        val root = Json.parseToJsonElement(vectorFile.readText()).jsonObject
        val urlCases = root["urlCases"]!!.jsonArray
        assertTrue(urlCases.size >= 30)
        for (entry in urlCases) {
            val obj = entry.jsonObject
            val url = obj["url"]!!.jsonPrimitive.content
            val expected = obj["valid"]!!.jsonPrimitive.boolean
            assertEquals("url vector mismatch: $url", expected, DecisionEvidenceSanitizer.safeExternalUrl(url) != null)
        }
        val pathCases = root["pathCases"]!!.jsonArray
        assertTrue(pathCases.size >= 15)
        for (entry in pathCases) {
            val obj = entry.jsonObject
            val path = obj["path"]!!.jsonPrimitive.content
            val expected = obj["valid"]!!.jsonPrimitive.boolean
            assertEquals("path vector mismatch: $path", expected, DecisionEvidenceSanitizer.validateFileLinePath(path) != null)
        }
    }
}
