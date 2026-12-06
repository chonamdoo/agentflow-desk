package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.TriangulationIndependence
import com.agentflow.mobile.core.model.TriangulationOutcome
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiActivityMapperDecisionCardTest {

    private fun evalJson(raw: String, id: String = "genui:b1"): GenUiGateResult =
        GenUiActivityMapper.evaluate(
            botDisplayName = "설계 봇",
            activities = listOf(AgUiActivity(id, "genui", Json.parseToJsonElement(raw).jsonObject, 1L)),
        ).single()

    @Test
    fun mapsAllDecisionEvidenceFieldsAndTriangulationFromChoiceList() {
        val raw = """{"componentType":"choice_list","title":"저장 방식 선택","payload":{"options":[""" +
            """{"id":"opt-a","title":"안 A","subtitle":"기존 컬럼 유지",""" +
            """"impact":[{"text":"마이그레이션 1건","evidence":[{"kind":"file_line","path":"db/rooms.rs","line":10,"lineEnd":20}]}],""" +
            """"pros":[{"text":"테스트 통과","evidence":[{"kind":"command_output","command":"cargo test","output":"ok"}]}],""" +
            """"cons":[{"text":"지연 증가","evidence":[{"kind":"measured_value","metric":"p95","value":"14ms"}]},{"text":"근거 없는 단점"}]},""" +
            """{"id":"opt-b","title":"안 B","pros":[{"text":"문서 근거","evidence":[{"kind":"link","url":"https://example.com/spec","title":"스펙"}]}]}],""" +
            """"recommendation":{"optionId":"opt-a","reason":"롤백 안전성 확보","evidence":[{"kind":"file_line","path":"db/rooms.rs","line":10}]},""" +
            """"unverified":[{"text":"모바일 구버전 호환","optionId":"opt-a","field":"impact"}],"unverifiedOverflow":2,""" +
            """"triangulation":{"mode":"auto","independence":"same_provider","outcome":"split",""" +
            """"votes":[{"source":"proposer","optionId":"opt-a","reason":"안정적","evidenceRefs":["file:db/rooms.rs:10"]},""" +
            """{"source":"paraphrase","optionId":"opt-b","reason":"단순함","evidenceRefs":["link:https://example.com/spec"]}],""" +
            """"evidenceCheck":{"verified":["file:db/rooms.rs:10"],"failed":["file:missing.rs:9 (not_found)"]}}}}"""

        val result = evalJson(raw) as GenUiGateResult.Allowed
        assertEquals(GenUiAllowedKind.SELECT_LIST, result.kind)
        val optA = result.payload.options[0]
        assertEquals("db/rooms.rs", optA.impact.single().evidence.single().path)
        assertEquals("cargo test", optA.pros.single().evidence.single().command)
        assertEquals("14ms", optA.cons.single().evidence.single().value)
        assertEquals("https://example.com/spec", result.payload.options[1].pros.single().evidence.single().safeLinkUrl)
        assertEquals("opt-a", result.payload.recommendation?.optionId)
        assertEquals(2, result.payload.unverified.size)
        assertEquals("no_evidence", result.payload.unverified[1].code)
        assertEquals(2, result.payload.unverifiedOverflow)
        assertEquals(TriangulationOutcome.SPLIT, result.payload.triangulation?.parsedOutcome)
        assertEquals(TriangulationIndependence.SAME_PROVIDER, result.payload.triangulation?.parsedIndependence)
        assertEquals(setOf("opt-a", "opt-b"), result.payload.triangulation?.splitOptionIds)
    }

    @Test
    fun degradesMalformedAndUnknownFieldsToPlainCardWithoutInventingAgreement() {
        val malformed = """{"componentType":"choice_list","title":"호환 테스트","payload":{"options":[""" +
            """{"id":"opt-1","title":"기본 옵션","subtitle":"설명","pros":"not-an-array",""" +
            """"cons":[{"text":"위험 링크","evidence":[{"kind":"link","url":"data:text/html,<h1>x</h1>"}]}]}],""" +
            """"recommendation":123,"triangulation":{"outcome":"consensus_future","independence":"same_provider"},"futureTopField":true}}"""

        val allowed = evalJson(malformed, "genui:malformed") as GenUiGateResult.Allowed
        assertEquals("기본 옵션", allowed.payload.options.single().title)
        assertTrue(allowed.payload.options.single().pros.isEmpty())
        assertTrue(allowed.payload.options.single().cons.isEmpty())
        assertNull(allowed.payload.recommendation)
        assertNull(allowed.payload.triangulation)
        assertEquals("invalid_evidence", allowed.payload.unverified.single().code)
        assertFalse(allowed.payload.decisionEvidence.hasRenderableTriangulation)

        val legacy = """{"componentType":"choice_list","title":"구 카드","payload":{"options":[{"id":"a","title":"A","subtitle":"S"}]}}"""
        val legacyAllowed = evalJson(legacy, "genui:legacy") as GenUiGateResult.Allowed
        assertFalse(legacyAllowed.payload.hasDecisionEvidence)
        assertEquals("A", legacyAllowed.payload.options.single().title)
    }
}
