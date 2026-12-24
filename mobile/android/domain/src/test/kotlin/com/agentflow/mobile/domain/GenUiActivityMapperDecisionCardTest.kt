package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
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

    @Test
    fun enforcesNestedContainerPrecedenceEmptyOptionsFallbackFormQ2AJsonNullAndDuplicateIds() {
        val outerSmuggle = """{"kind":"choice_list","triangulation":{"mode":"auto","outcome":"agree"},"recommendation":{"optionId":"a","reason":"outer","evidence":[{"kind":"file_line","path":"x.rs","line":1}]},"options":[{"id":"a","title":"Outer"}],""" +
            """"content":{"payload":{"options":[{"id":"a","title":"Nested A","cons":[{"text":"근거 없음"}]}]}}}"""
        val nestedAllowed = evalJson(outerSmuggle, "genui:nested") as GenUiGateResult.Allowed
        assertEquals("Nested A", nestedAllowed.payload.options.single().title)
        assertNull(nestedAllowed.payload.triangulation)
        assertNull(nestedAllowed.payload.recommendation)
        assertEquals("no_evidence", nestedAllowed.payload.unverified.single().code)

        val directNested = """{"kind":"choice_list","triangulation":{"mode":"auto","outcome":"agree"},"options":[{"id":"a","title":"Outer"}],"content":{"options":[{"id":"a","title":"Direct Nested"}]}}"""
        val directNestedAllowed = evalJson(directNested, "genui:direct-nested") as GenUiGateResult.Allowed
        assertEquals("Direct Nested", directNestedAllowed.payload.options.single().title)
        assertNull(directNestedAllowed.payload.triangulation)

        val emptyOuterOpts = """{"componentType":"choice_list","options":[],"payload":{"options":[{"id":" opt-1\u202E ","title":null,"label":"안\u001B A","subtitle":null,"detail":"세부\u202E","description":"무시"},{"optionId":"no-id","title":"id 없음"}]}}"""
        val fallbackAllowed = evalJson(emptyOuterOpts, "genui:empty-outer") as GenUiGateResult.Allowed
        val cleanOpt = fallbackAllowed.payload.options.single()
        assertEquals("opt-1", cleanOpt.id)
        assertEquals("안 A", cleanOpt.title)
        assertEquals("세부", cleanOpt.subtitle)

        val formWithOptions = """{"componentType":"form","title":"폼","payload":{"fields":[{"id":"f1","label":"항목"}],"options":[{"id":"opt-1","title":"밀수"}],"recommendation":{"optionId":"opt-1","reason":"폼 추천","evidence":[{"kind":"file_line","path":"a.rs","line":1}]}}}"""
        val formAllowed = evalJson(formWithOptions, "genui:form-q2a") as GenUiGateResult.Allowed
        assertEquals(GenUiAllowedKind.FORM, formAllowed.kind)
        assertTrue(formAllowed.payload.options.isEmpty())
        assertNull(formAllowed.payload.recommendation)
        assertEquals("option_mismatch", formAllowed.payload.unverified.single().code)

        val formOuterOptionsHijack = """{"componentType":"form","title":"폼","options":[{"id":"smuggled","title":"외부 밀수"}],"payload":{"fields":[{"id":"f1","label":"항목"}],"impact":[{"text":"폼 실제 영향","evidence":[{"kind":"file_line","path":"src/form.kt","line":9}]}]}}"""
        val formHijackAllowed = evalJson(formOuterOptionsHijack, "genui:form-hijack") as GenUiGateResult.Allowed
        assertTrue(formHijackAllowed.payload.options.isEmpty())
        assertEquals("폼 실제 영향", formHijackAllowed.payload.impact.single().text)

        val a2uiDup = """{"a2ui":{"surfaceId":"s1","root":"root","components":[{"id":"root","component":"Card","child":"list"},{"id":"list","component":"List","children":["dup"]},{"id":"dup","component":"Row","children":["t1","p1"]},{"id":"t1","component":"Text","text":"A"},{"id":"p1","component":"ChoicePicker"}]},""" +
            """"payload":{"options":[{"id":"dup","impact":[{"text":"영향1","evidence":[{"kind":"file_line","path":"a.rs","line":1}]}]},{"id":"dup","pros":[{"text":"장점2","evidence":[{"kind":"file_line","path":"b.rs","line":2}]}]}]}}"""
        val dupAllowed = evalJson(a2uiDup, "genui:a2ui-dup") as GenUiGateResult.Allowed
        assertEquals(1, dupAllowed.payload.options.single().impact.size)
        assertEquals(1, dupAllowed.payload.options.single().pros.size)
    }
}
