package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import kotlinx.serialization.Serializable

@Serializable
enum class GenUiAllowedKind(val wireType: String, val labelKo: String) {
    FORM("form", "폼"),
    SELECT_LIST("select_list", "선택 목록"),
    PROGRESS_GROUP("progress_group", "진행 막대 묶음"),
    DATA_TABLE("data_table", "표"),
    PREVIEW_CARD("preview_card", "미리보기 카드"),
    TOGGLE_GROUP("toggle_group", "토글 묶음");

    companion object {
        fun fromWire(raw: String): GenUiAllowedKind? {
            val normalized = raw.trim().lowercase()
            return when (normalized) {
                "choice_list" -> SELECT_LIST
                "table" -> DATA_TABLE
                else -> entries.firstOrNull { it.wireType == normalized }
            }
        }
    }
}

@Serializable
enum class GenUiForbiddenKind(val wireType: String, val reasonKo: String) {
    APPROVAL_BUTTON("approval_button", "승인 버튼은 에이전트가 그릴 수 없습니다"),
    STATUS_BADGE("status_badge", "상태 배지는 원장 데이터에서만 렌더됩니다"),
    COST_OR_TOKEN_METRIC("cost_metric", "비용·토큰 계량은 앱이 직접 집계합니다"),
    GATE_RESULT("gate_result", "게이트 판정 결과는 실행 엔진만 표시합니다"),
    PROGRESS_BADGE_WORD("progress_badge", "진행 상태 배지는 에이전트가 그릴 수 없습니다");

    companion object {
        private val aliasMap: Map<String, GenUiForbiddenKind> = mapOf(
            "approval_button" to APPROVAL_BUTTON,
            "approve" to APPROVAL_BUTTON,
            "confirm_button" to APPROVAL_BUTTON,
            "status_badge" to STATUS_BADGE,
            "card_state" to STATUS_BADGE,
            "card_state_badge" to STATUS_BADGE,
            "authority_chrome" to GATE_RESULT,
            "cost_metric" to COST_OR_TOKEN_METRIC,
            "token_metric" to COST_OR_TOKEN_METRIC,
            "cost_summary" to COST_OR_TOKEN_METRIC,
            "gate_result" to GATE_RESULT,
            "verification_summary" to GATE_RESULT,
            "progress_badge" to PROGRESS_BADGE_WORD,
        )

        fun matchWire(raw: String): GenUiForbiddenKind? = aliasMap[raw.trim().lowercase()]
    }
}

@Serializable
data class GenUiFormField(
    val id: String,
    val label: String,
    val value: String = "",
    val placeholder: String = "",
    val required: Boolean = false,
)

@Serializable
data class GenUiSelectOption(
    val id: String,
    val title: String,
    val subtitle: String,
)

@Serializable
data class GenUiProgressItem(
    val label: String,
    val detail: String,
    val fraction: Float,
)

@Serializable
data class GenUiToggleItem(
    val id: String,
    val label: String,
    val schedule: String,
    val enabled: Boolean,
)

@Serializable
data class GenUiPayload(
    val fields: List<GenUiFormField> = emptyList(),
    val options: List<GenUiSelectOption> = emptyList(),
    val progressItems: List<GenUiProgressItem> = emptyList(),
    val tableHeaders: List<String> = emptyList(),
    val tableRows: List<List<String>> = emptyList(),
    val previewTitle: String? = null,
    val previewSubtitle: String? = null,
    val previewUrl: String? = null,
    val previewLive: Boolean = false,
    val toggles: List<GenUiToggleItem> = emptyList(),
    val fallbackText: String = "",
)

@Serializable
data class GenUiRequest(
    val id: String,
    val botDisplayName: String,
    val componentType: String,
    val title: String,
    val payload: GenUiPayload = GenUiPayload(),
    /** Server block id; submit goes to `/genui/{blockId}/submit`. */
    val blockId: String = id,
    /** `open` or `submitted`, as the host reports it. */
    val status: String = GenUiStatus.OPEN,
    val submitLabel: String? = null,
)

/** The approval the host created from a submitted form block. */
data class GenUiSubmission(
    val blockId: String,
    val approvalId: String,
    val cardId: String,
    val actionClass: String,
)

object GenUiStatus {
    const val OPEN = "open"
    const val SUBMITTED = "submitted"
}

@Stable
sealed interface GenUiGateResult {
    @Immutable
    data class Allowed(
        val id: String,
        val botDisplayName: String,
        val kind: GenUiAllowedKind,
        val title: String,
        val payload: GenUiPayload,
        val blockId: String = id,
        val status: String = GenUiStatus.OPEN,
        val submitLabel: String? = null,
    ) : GenUiGateResult {
        val isSubmitted: Boolean get() = status.equals(GenUiStatus.SUBMITTED, ignoreCase = true)
    }

    @Immutable
    data class DegradedToProse(
        val id: String,
        val botDisplayName: String,
        val requestedType: String,
        val forbiddenKind: GenUiForbiddenKind?,
        val reasonKo: String,
        val plainText: String,
    ) : GenUiGateResult
}

object GenUiPolicyGate {
    private val forbiddenButtonWords = setOf("승인", "허용", "확인", "approve", "allow", "confirm")

    fun evaluate(request: GenUiRequest): GenUiGateResult {
        val forbidden = GenUiForbiddenKind.matchWire(request.componentType)
        if (forbidden != null) {
            return GenUiGateResult.DegradedToProse(
                id = request.id,
                botDisplayName = request.botDisplayName,
                requestedType = request.componentType,
                forbiddenKind = forbidden,
                reasonKo = forbidden.reasonKo,
                plainText = buildFallbackText(request),
            )
        }

        val allowed = GenUiAllowedKind.fromWire(request.componentType)
            ?: return GenUiGateResult.DegradedToProse(
                id = request.id,
                botDisplayName = request.botDisplayName,
                requestedType = request.componentType,
                forbiddenKind = null,
                reasonKo = "허용된 6종 컴포넌트 밖의 요청은 글로 내려 표시합니다",
                plainText = buildFallbackText(request),
            )

        if (allowed == GenUiAllowedKind.FORM && containsForbiddenApprovalMimicry(request)) {
            return GenUiGateResult.DegradedToProse(
                id = request.id,
                botDisplayName = request.botDisplayName,
                requestedType = request.componentType,
                forbiddenKind = GenUiForbiddenKind.APPROVAL_BUTTON,
                reasonKo = GenUiForbiddenKind.APPROVAL_BUTTON.reasonKo,
                plainText = buildFallbackText(request),
            )
        }

        return GenUiGateResult.Allowed(
            id = request.id,
            botDisplayName = request.botDisplayName,
            kind = allowed,
            title = request.title,
            payload = request.payload,
            blockId = request.blockId,
            status = request.status,
            submitLabel = request.submitLabel,
        )
    }

    private fun containsForbiddenApprovalMimicry(request: GenUiRequest): Boolean {
        val normalizedTitle = request.title.trim().lowercase()
        if (normalizedTitle.contains("agentflow 검증 요약") || normalizedTitle.contains("actiondescriptor")) {
            return true
        }
        return request.payload.fields.any { field ->
            val label = field.label.trim().lowercase()
            forbiddenButtonWords.any { word -> label == word }
        }
    }

    private fun buildFallbackText(request: GenUiRequest): String {
        if (request.payload.fallbackText.isNotBlank()) {
            return request.payload.fallbackText
        }
        val parts = buildList {
            if (request.title.isNotBlank()) add(request.title)
            request.payload.fields.forEach { field ->
                add("${field.label}: ${field.value.ifBlank { field.placeholder }}")
            }
            request.payload.options.forEach { option ->
                add("${option.title} (${option.subtitle})")
            }
        }
        return parts.joinToString("\n").ifBlank { request.componentType }
    }
}

enum class GenUiFormPlacement { INLINE_WITH_KEYBOARD_BAR, BOTTOM_SHEET }

object GenUiLayout {
    /** Up to three fields stay in the thread with 보내기 anchored above the keyboard; longer forms open in a sheet. */
    const val INLINE_FORM_MAX_FIELDS = 3

    fun formPlacement(fieldCount: Int): GenUiFormPlacement =
        if (fieldCount <= INLINE_FORM_MAX_FIELDS) GenUiFormPlacement.INLINE_WITH_KEYBOARD_BAR else GenUiFormPlacement.BOTTOM_SHEET

    fun filledCount(fields: List<GenUiFormField>, values: Map<String, String>): Int =
        fields.count { (values[it.id] ?: it.value).isNotBlank() }

    fun missingRequired(fields: List<GenUiFormField>, values: Map<String, String>): List<GenUiFormField> =
        fields.filter { it.required && (values[it.id] ?: it.value).isBlank() }
}
