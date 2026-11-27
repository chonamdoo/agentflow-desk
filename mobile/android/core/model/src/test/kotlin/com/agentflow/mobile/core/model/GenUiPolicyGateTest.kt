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

    @Test
    fun validatesA2UiV1CompositionsWithJsonPointerAndRejectsTabsModal() {
        assertEquals("1.0", A2UiSpec.VERSION)
        assertTrue("ProgressBar" in A2UiSpec.ALLOWED_CATALOG_COMPONENTS)
        assertEquals(setOf("Tabs", "Modal"), A2UiSpec.REJECTED_CATALOG_COMPONENTS)

        val formSurface = A2UiSurface(
            surfaceId = "s_form",
            root = "root",
            components = listOf(
                A2UiComponentNode("root", "Card", child = "col"),
                A2UiComponentNode("col", "Column", children = listOf("t", "name", "btn")),
                A2UiComponentNode("t", "Text", props = mapOf("text" to mapOf("@path" to "/title"))),
                A2UiComponentNode(
                    "name",
                    "TextField",
                    props = mapOf(
                        "label" to "가게 이름",
                        "value" to mapOf("@path" to "/fields/name"),
                        "required" to true,
                    ),
                ),
                A2UiComponentNode("btn", "Button", props = mapOf("label" to "보내기")),
            ),
            dataModel = mapOf("title" to "가게 정보", "fields" to mapOf("name" to "써니 베이커리")),
        )
        val validated = A2UiSurfaceValidator.validate(formSurface)
        assertTrue(validated is A2UiValidationResult.Valid)
        validated as A2UiValidationResult.Valid
        assertEquals(GenUiAllowedKind.FORM, validated.kind)
        assertEquals("써니 베이커리", validated.payload.fields[0].value)

        val modalSurface = A2UiSurface(
            surfaceId = "bad_modal",
            root = "root",
            components = listOf(
                A2UiComponentNode("root", "Modal", child = "t"),
                A2UiComponentNode("t", "Text", props = mapOf("text" to "위조 모달")),
            ),
        )
        val rejected = A2UiSurfaceValidator.validate(modalSurface)
        assertTrue(rejected is A2UiValidationResult.Rejected)
        assertEquals("rejected_catalog_component", (rejected as A2UiValidationResult.Rejected).code)

        val action = A2UiActionPayload(eventName = "genui.submit")
        assertEquals("genui.submit", action.resolvedName())
    }
}
