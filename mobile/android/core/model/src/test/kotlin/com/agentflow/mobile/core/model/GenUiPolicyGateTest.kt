package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiPolicyGateTest {

    @Test
    fun allowsAllSixPermittedComponentKinds() {
        val expected = listOf(
            "form" to GenUiAllowedKind.FORM,
            "select_list" to GenUiAllowedKind.SELECT_LIST,
            "progress_group" to GenUiAllowedKind.PROGRESS_GROUP,
            "data_table" to GenUiAllowedKind.DATA_TABLE,
            "preview_card" to GenUiAllowedKind.PREVIEW_CARD,
            "toggle_group" to GenUiAllowedKind.TOGGLE_GROUP,
        )
        for ((wire, kind) in expected) {
            val result = GenUiPolicyGate.evaluate(
                GenUiRequest(
                    id = "req-$wire",
                    botDisplayName = "Research & Watch",
                    componentType = wire,
                    title = "샘플 영역",
                ),
            )
            assertTrue(result is GenUiGateResult.Allowed)
            assertEquals(kind, (result as GenUiGateResult.Allowed).kind)
        }
    }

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
                    fields = listOf(GenUiFormField("f1", "승인", "예")),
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
    fun degradesUnknownComponentTypeWithoutSilentlyDropping() {
        val result = GenUiPolicyGate.evaluate(
            GenUiRequest(
                id = "unk-1",
                botDisplayName = "Docs Bot",
                componentType = "custom_chart",
                title = "알 수 없는 블록",
            ),
        )
        assertTrue(result is GenUiGateResult.DegradedToProse)
        result as GenUiGateResult.DegradedToProse
        assertEquals("알 수 없는 블록", result.plainText)
    }
}
