@file:UseSerializers(ImmutableListSerializer::class)

package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.KSerializer
import kotlinx.serialization.Serializable
import kotlinx.serialization.Transient
import kotlinx.serialization.UseSerializers
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder

internal class ImmutableListSerializer<T>(
    elementSerializer: KSerializer<T>,
) : KSerializer<ImmutableList<T>> {
    private val listSerializer = ListSerializer(elementSerializer)
    override val descriptor: SerialDescriptor = listSerializer.descriptor

    override fun serialize(encoder: Encoder, value: ImmutableList<T>) {
        listSerializer.serialize(encoder, value)
    }

    override fun deserialize(decoder: Decoder): ImmutableList<T> =
        listSerializer.deserialize(decoder).toImmutableList()
}

@Serializable
enum class GenUiAllowedKind(val wireType: String, val labelKo: String) {
    FORM("form", "폼"),
    SELECT_LIST("select_list", "선택 목록"),
    PROGRESS_GROUP("progress_group", "진행 막대 묶음"),
    DATA_TABLE("data_table", "표"),
    PREVIEW_CARD("preview_card", "미리보기 카드"),
    TOGGLE_GROUP("toggle_group", "토글 묶음"),
    COMPOSED("composed", "카드");

    companion object {
        fun fromWire(raw: String): GenUiAllowedKind? {
            val normalized = raw.trim().lowercase()
            return when (normalized) {
                "choice_list" -> SELECT_LIST
                "table" -> DATA_TABLE
                else -> entries.firstOrNull { it != COMPOSED && it.wireType == normalized }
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

@Immutable
@Serializable
data class GenUiFormField(
    val id: String,
    val label: String,
    val value: String = "",
    val placeholder: String = "",
    val required: Boolean = false,
)

@Immutable
@Serializable
data class GenUiSelectOption(
    val id: String,
    val title: String,
    val subtitle: String = "",
    val impact: ImmutableList<DecisionEvidenceClaim> = persistentListOf(),
    val pros: ImmutableList<DecisionEvidenceClaim> = persistentListOf(),
    val cons: ImmutableList<DecisionEvidenceClaim> = persistentListOf(),
    val recommended: Boolean = false,
) {
    val displayName: String
        get() = title.ifBlank { id }

    val claims: DecisionOptionClaims
        get() = DecisionOptionClaims(impact = impact, pros = pros, cons = cons)
}

@Immutable
@Serializable
data class GenUiProgressItem(
    val label: String,
    val detail: String,
    val fraction: Float,
)

@Immutable
@Serializable
data class GenUiToggleItem(
    val id: String,
    val label: String,
    val schedule: String,
    val enabled: Boolean,
)

@Immutable
@Serializable
data class GenUiPayload(
    val fields: ImmutableList<GenUiFormField> = persistentListOf(),
    val options: ImmutableList<GenUiSelectOption> = persistentListOf(),
    val progressItems: ImmutableList<GenUiProgressItem> = persistentListOf(),
    val tableHeaders: ImmutableList<String> = persistentListOf(),
    val tableRows: ImmutableList<ImmutableList<String>> = persistentListOf(),
    val previewTitle: String? = null,
    val previewSubtitle: String? = null,
    val previewUrl: String? = null,
    val previewLive: Boolean = false,
    val toggles: ImmutableList<GenUiToggleItem> = persistentListOf(),
    val fallbackText: String = "",
    val impact: ImmutableList<DecisionEvidenceClaim> = persistentListOf(),
    val pros: ImmutableList<DecisionEvidenceClaim> = persistentListOf(),
    val cons: ImmutableList<DecisionEvidenceClaim> = persistentListOf(),
    val recommendation: DecisionRecommendation? = null,
    val unverified: ImmutableList<DecisionUnverifiedItem> = persistentListOf(),
    val unverifiedOverflow: Int = 0,
    val triangulation: DecisionTriangulation? = null,
    val groundingSkipped: Int = 0,
    val sessionInput: Boolean = false,
    @Transient val composed: ComposedCard? = null,
) {
    val blockClaims: DecisionOptionClaims
        get() = DecisionOptionClaims(impact = impact, pros = pros, cons = cons)

    val decisionEvidence: DecisionCardEvidence
        get() = DecisionCardEvidence(
            recommendation = recommendation,
            unverified = unverified,
            unverifiedOverflow = unverifiedOverflow,
            triangulation = triangulation,
            groundingSkipped = groundingSkipped,
        )

    val hasDecisionEvidence: Boolean
        get() = options.any { !it.claims.isEmpty } || !blockClaims.isEmpty || !decisionEvidence.isEmpty
}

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
    val conversationId: String? = null,
    val approvalId: String? = null,
    val presentation: String? = null,
    val inlineReport: NaraInlineReport? = null,
)

/** The approval the host created from a submitted form block. */
data class GenUiSubmission(
    val blockId: String,
    val approvalId: String,
    val cardId: String,
    val actionClass: String,
)

class GenUiAlreadySubmittedException(
    val blockId: String,
    val errorCode: String,
    message: String,
) : IllegalStateException(message)

object GenUiStatus {
    const val OPEN = "open"
    const val SUBMITTING = "submitting"
    const val SUBMITTED = "submitted"
    const val DISMISSED = "dismissed"
    const val CLOSED = "closed"
    const val EXPIRED = "expired"
    const val CANCELLED = "cancelled"

    fun isOpen(raw: String): Boolean = raw.trim().equals(OPEN, ignoreCase = true)

    fun isTerminal(raw: String): Boolean = when (raw.trim().lowercase()) {
        DISMISSED, CLOSED, EXPIRED, CANCELLED -> true
        else -> false
    }

    fun rank(raw: String): Int = when (raw.trim().lowercase()) {
        OPEN -> 0
        SUBMITTING -> 1
        SUBMITTED -> 2
        DISMISSED, CLOSED, EXPIRED, CANCELLED -> 3
        else -> 1
    }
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
        val conversationId: String? = null,
        val approvalId: String? = null,
        val presentation: String? = null,
        val inlineReport: NaraInlineReport? = null,
    ) : GenUiGateResult {
        val isOpen: Boolean get() = GenUiStatus.isOpen(status)
        val isSubmitted: Boolean get() = status.trim().equals(GenUiStatus.SUBMITTED, ignoreCase = true)
        val isTerminal: Boolean get() = GenUiStatus.isTerminal(status)
    }

    @Immutable
    data class DegradedToProse(
        val id: String,
        val botDisplayName: String,
        val requestedType: String,
        val forbiddenKind: GenUiForbiddenKind?,
        val reasonKo: String,
        val plainText: String,
        val conversationId: String? = null,
        val presentation: String? = null,
    ) : GenUiGateResult
}

object GenUiPolicyGate {
    private const val PLAIN_FALLBACK = "fallback"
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
                conversationId = request.conversationId,
                presentation = request.presentation,
            )
        }

        if (request.componentType == PLAIN_FALLBACK) {
            return GenUiGateResult.DegradedToProse(
                id = request.id,
                botDisplayName = request.botDisplayName,
                requestedType = request.componentType,
                forbiddenKind = null,
                reasonKo = "",
                plainText = buildFallbackText(request),
                conversationId = request.conversationId,
                presentation = request.presentation,
            )
        }

        val allowed = GenUiAllowedKind.COMPOSED.takeIf { request.payload.composed != null }
            ?: GenUiAllowedKind.fromWire(request.componentType)
            ?: return GenUiGateResult.DegradedToProse(
                id = request.id,
                botDisplayName = request.botDisplayName,
                requestedType = request.componentType,
                forbiddenKind = null,
                reasonKo = if (request.componentType in A2UiSpec.REJECTED_CATALOG_COMPONENTS ||
                    request.componentType.startsWith("a2ui_rejected")
                ) {
                    "허용되지 않은 A2UI 카탈로그 조합은 글로 내려 표시합니다"
                } else {
                    "허용된 6종 컴포넌트 밖의 요청은 글로 내려 표시합니다"
                },
                plainText = buildFallbackText(request),
                conversationId = request.conversationId,
                presentation = request.presentation,
            )

        if (allowed == GenUiAllowedKind.FORM && containsForbiddenApprovalMimicry(request)) {
            return GenUiGateResult.DegradedToProse(
                id = request.id,
                botDisplayName = request.botDisplayName,
                requestedType = request.componentType,
                forbiddenKind = GenUiForbiddenKind.APPROVAL_BUTTON,
                reasonKo = GenUiForbiddenKind.APPROVAL_BUTTON.reasonKo,
                plainText = buildFallbackText(request),
                conversationId = request.conversationId,
                presentation = request.presentation,
            )
        }

        if (allowed == GenUiAllowedKind.FORM && request.payload.fields.isEmpty()) {
            return GenUiGateResult.DegradedToProse(
                id = request.id,
                botDisplayName = request.botDisplayName,
                requestedType = request.componentType,
                forbiddenKind = null,
                reasonKo = "입력 항목이 없는 폼은 글로 내려 표시합니다",
                plainText = buildFallbackText(request),
                conversationId = request.conversationId,
                presentation = request.presentation,
            )
        }

        return GenUiGateResult.Allowed(
            id = request.id,
            botDisplayName = request.botDisplayName,
            kind = allowed,
            title = request.title,
            payload = DecisionEvidenceSanitizer.normalizeStoredPayload(
                payload = request.payload,
                allowOptions = allowed == GenUiAllowedKind.SELECT_LIST,
            ),
            blockId = request.blockId,
            status = request.status,
            submitLabel = request.submitLabel,
            conversationId = request.conversationId,
            approvalId = request.approvalId,
            presentation = request.presentation,
            inlineReport = request.inlineReport,
        )
    }

    private fun containsForbiddenApprovalMimicry(request: GenUiRequest): Boolean {
        val normalizedTitle = request.title.trim().lowercase()
        if (normalizedTitle.contains("nara 검증 요약") || normalizedTitle.contains("agentflow 검증 요약") || normalizedTitle.contains("actiondescriptor")) {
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

object A2UiSpec {
    const val VERSION = "1.0"

    val ALLOWED_CATALOG_COMPONENTS: Set<String> = setOf(
        "Row",
        "Column",
        "List",
        "Card",
        "TextField",
        "CheckBox",
        "Slider",
        "ChoicePicker",
        "DateTimeInput",
        "Button",
        "Text",
        "Image",
        "Icon",
        "Video",
        "AudioPlayer",
        "Divider",
        "ProgressBar",
    )

    val REJECTED_CATALOG_COMPONENTS: Set<String> = setOf("Tabs", "Modal")

    val SERVER_MESSAGE_TYPES: Set<String> = setOf(
        "createSurface",
        "updateComponents",
        "updateDataModel",
        "deleteSurface",
        "callRendererFunction",
        "agentFunctionResponse",
    )

    val CLIENT_EVENT_TYPES: Set<String> = setOf(
        "action",
        "callAgentFunction",
        "rendererFunctionResponse",
        "error",
    )
}

@Serializable
data class A2UiActionPayload(
    val name: String? = null,
    val surfaceId: String? = null,
    val sourceComponentId: String? = null,
    val eventName: String? = null,
    val context: Map<String, String> = emptyMap(),
) {
    fun resolvedName(): String? =
        eventName?.trim()?.takeIf { it.isNotEmpty() } ?: name?.trim()?.takeIf { it.isNotEmpty() }
}

data class A2UiComponentNode(
    val id: String,
    val component: String,
    val child: String? = null,
    val children: List<String> = emptyList(),
    val props: Map<String, Any?> = emptyMap(),
) {
    fun childIds(): List<String> = when {
        children.isNotEmpty() -> children
        !child.isNullOrBlank() -> listOf(child)
        else -> emptyList()
    }
}

data class A2UiSurface(
    val surfaceId: String,
    val root: String = "root",
    val kindHint: String? = null,
    val components: List<A2UiComponentNode>,
    val dataModel: Map<String, Any?> = emptyMap(),
)

sealed interface A2UiValidationResult {
    data class Valid(
        val kind: GenUiAllowedKind,
        val title: String,
        val submitLabel: String?,
        val payload: GenUiPayload,
    ) : A2UiValidationResult

    data class Rejected(
        val code: String,
        val message: String,
        val fallbackText: String,
    ) : A2UiValidationResult
}

object A2UiJsonPointer {
    private val unsafeSegments = setOf("__proto__", "constructor", "prototype")

    fun decodeSegments(pointer: String): List<String>? {
        if (pointer.isEmpty()) return emptyList()
        if (!pointer.startsWith('/')) return null
        val out = mutableListOf<String>()
        for (raw in pointer.substring(1).split('/')) {
            val decoded = raw.replace("~1", "/").replace("~0", "~")
            if (decoded in unsafeSegments) return null
            out.add(decoded)
        }
        return out
    }

    fun resolve(dataModel: Any?, pointer: String): Any? {
        val segments = decodeSegments(pointer) ?: return null
        var current: Any? = dataModel
        for (seg in segments) {
            current = when (current) {
                is Map<*, *> -> current[seg]
                is List<*> -> seg.toIntOrNull()?.let { idx -> current.getOrNull(idx) }
                else -> return null
            }
        }
        return current
    }

    fun resolveBound(bound: Any?, dataModel: Map<String, Any?>): Any? {
        if (bound is Map<*, *> && bound.size == 1 && bound.containsKey("@path")) {
            val pointer = bound["@path"] as? String ?: return null
            return resolve(dataModel, pointer)
        }
        return bound
    }
}

object A2UiSurfaceValidator {
    private val forbiddenFieldLabels = setOf("approve", "allow", "confirm", "승인", "허용", "확인")
    private val secretRegex = Regex(
        "password|passcode|passwd|비밀\\s*번호|암호|패스워드|card\\s*(number|no)|카드\\s*번호|cvv|cvc|\\botp\\b|\\bpin\\b|secret|api[\\s_-]*key|token|private\\s*key|seed\\s*phrase|주민\\s*등록|\\bssn\\b|인증\\s*번호|보안\\s*코드",
        RegexOption.IGNORE_CASE,
    )

    fun validate(surface: A2UiSurface, session: Boolean = false): A2UiValidationResult {
        if (surface.components.isEmpty()) {
            return A2UiValidationResult.Rejected("invalid_surface", "Empty A2UI components", "유효하지 않은 A2UI 블록입니다.")
        }
        val fallbackText = collectFallback(surface)
        val byId = LinkedHashMap<String, A2UiComponentNode>()
        for (node in surface.components) {
            if (node.component in A2UiSpec.REJECTED_CATALOG_COMPONENTS) {
                return A2UiValidationResult.Rejected(
                    "rejected_catalog_component",
                    "A2UI component '${node.component}' is rejected",
                    fallbackText,
                )
            }
            if (node.component !in A2UiSpec.ALLOWED_CATALOG_COMPONENTS) {
                return A2UiValidationResult.Rejected(
                    "unknown_component",
                    "A2UI component '${node.component}' is not in catalog",
                    fallbackText,
                )
            }
            byId[node.id] = node
        }

        val rootNode = byId[surface.root]
            ?: return A2UiValidationResult.Rejected("missing_root", "Missing root '${surface.root}'", fallbackText)
        if (hasCycle(surface.root, byId)) {
            return A2UiValidationResult.Rejected("cycle_detected", "Component graph contains cycle", fallbackText)
        }
        if (rootNode.component != "Card") {
            return A2UiValidationResult.Rejected("invalid_composition", "Root must be Card", fallbackText)
        }

        tryChoiceList(rootNode, byId, surface.dataModel, fallbackText)?.let { return checkTitle(it, fallbackText) }

        val cardChildren = childrenOf(rootNode, byId)
        if (cardChildren.size != 1 || cardChildren[0].component != "Column") {
            return A2UiValidationResult.Rejected("invalid_composition", "Card must wrap Column or List", fallbackText)
        }
        val column = cardChildren[0]

        if (session) {
            sessionInput(column, byId, surface.dataModel, fallbackText)?.let { return it }
        }
        tryForm(column, byId, surface.dataModel, fallbackText)?.let { return it }
        tryTable(column, byId, surface.dataModel, fallbackText)?.let { return checkTitle(it, fallbackText) }
        tryPreviewCard(column, byId, surface.dataModel, fallbackText)?.let { return checkTitle(it, fallbackText) }
        tryToggleGroup(column, byId, surface.dataModel, fallbackText)?.let { return checkTitle(it, fallbackText) }
        tryProgressGroup(column, byId, surface.dataModel, surface.kindHint, fallbackText)?.let {
            return checkTitle(it, fallbackText)
        }

        return A2UiValidationResult.Rejected(
            "invalid_composition",
            "A2UI surface does not match any of the 6 allowed compositions",
            fallbackText,
        )
    }

    fun relabel(valid: A2UiValidationResult.Valid, title: String?, submitLabel: String?): A2UiValidationResult {
        val labeled = valid.copy(
            title = title?.takeIf { it.isNotBlank() } ?: valid.title,
            submitLabel = submitLabel?.takeIf { it.isNotBlank() } ?: valid.submitLabel,
        )
        val fallbackText = valid.payload.fallbackText
        if (A2UiPolicyText.isApprovalLabel(labeled.submitLabel.orEmpty())) {
            return A2UiValidationResult.Rejected("authority_mimicry", "Button mimics approval", fallbackText)
        }
        return checkTitle(labeled, fallbackText)
    }

    private fun checkTitle(valid: A2UiValidationResult.Valid, fallbackText: String): A2UiValidationResult {
        val lower = valid.title.trim().lowercase()
        if (lower.contains("nara 검증 요약") || lower.contains("agentflow 검증 요약") || lower.contains("actiondescriptor")) {
            return A2UiValidationResult.Rejected("authority_mimicry", "Title mimics verification summary", fallbackText)
        }
        return valid
    }

    private fun childrenOf(node: A2UiComponentNode, byId: Map<String, A2UiComponentNode>): List<A2UiComponentNode> =
        node.childIds().mapNotNull { byId[it] }

    private fun boundStr(bound: Any?, model: Map<String, Any?>): String =
        when (val resolved = A2UiJsonPointer.resolveBound(bound, model)) {
            is String -> resolved.trim()
            is Number, is Boolean -> resolved.toString()
            else -> ""
        }

    private fun boundBool(bound: Any?, model: Map<String, Any?>): Boolean =
        when (val resolved = A2UiJsonPointer.resolveBound(bound, model)) {
            is Boolean -> resolved
            is String -> resolved.trim().equals("true", ignoreCase = true)
            else -> false
        }

    private fun boundFloat(bound: Any?, model: Map<String, Any?>): Float? =
        when (val resolved = A2UiJsonPointer.resolveBound(bound, model)) {
            is Number -> resolved.toFloat()
            is String -> resolved.trim().toFloatOrNull()
            else -> null
        }

    private fun nodeText(node: A2UiComponentNode, model: Map<String, Any?>): String =
        boundStr(node.props["text"] ?: node.props["label"] ?: node.props["title"], model)

    private fun collectFallback(surface: A2UiSurface): String =
        surface.components
            .map { nodeText(it, surface.dataModel) }
            .filter { it.isNotBlank() }
            .joinToString("\n")
            .ifBlank { "허용되지 않은 A2UI 조합을 일반 텍스트로 표시했습니다." }

    private fun hasCycle(rootId: String, byId: Map<String, A2UiComponentNode>): Boolean {
        val visiting = mutableSetOf<String>()
        val visited = mutableSetOf<String>()
        fun walk(id: String): Boolean {
            if (id in visiting) return true
            if (id in visited) return false
            val node = byId[id] ?: return false
            visiting.add(id)
            for (c in node.childIds()) {
                if (walk(c)) return true
            }
            visiting.remove(id)
            visited.add(id)
            return false
        }
        return walk(rootId)
    }

    private fun sessionInput(
        column: A2UiComponentNode,
        byId: Map<String, A2UiComponentNode>,
        model: Map<String, Any?>,
        fallback: String,
    ): A2UiValidationResult? {
        val nodes = childrenOf(column, byId)
        val button = nodes.lastOrNull()?.takeIf { it.component == "Button" } ?: return null
        val action = button.props["action"] as? Map<*, *> ?: return null
        val event = action["event"] as? Map<*, *> ?: return null
        val name = event["name"] as? String ?: return null
        if (name != "choice.submit" && name != "form.submit") return null
        val invalid = A2UiValidationResult.Rejected("invalid_composition", "Invalid session input", fallback)
        if (action.size != 1 || nodes.size != column.childIds().size || nodes.distinctBy { it.id }.size != nodes.size) return invalid
        val caption = childrenOf(button, byId).singleOrNull()?.takeIf { it.component == "Text" } ?: return invalid
        val label = nodeText(caption, model).ifBlank { return invalid }
        val headings = nodes.takeWhile { it.component == "Text" }
        val title = headings.joinToString("\n") { nodeText(it, model) }.trim().ifBlank { return invalid }
        val controls = nodes.drop(headings.size).dropLast(1)
        val valid = if (name == "form.submit") {
            if (controls.isEmpty() || controls.any { it.component != "TextField" }) return invalid
            val form = tryForm(column, byId, model, fallback)
            if (form !is A2UiValidationResult.Valid) return form ?: invalid
            if (form.payload.fields.map { it.label }.distinct().size != controls.size) return invalid
            form.copy(title = title, payload = form.payload.copy(sessionInput = true))
        } else {
            val picker = controls.singleOrNull()?.takeIf { it.component == "ChoicePicker" } ?: return invalid
            val raw = picker.props["options"] as? List<*> ?: return invalid
            val options = raw.map {
                val option = it as? Map<*, *> ?: return invalid
                val id = (option["id"] as? String)?.trim()?.takeIf(String::isNotEmpty) ?: return invalid
                val text = (option["label"] as? String)?.trim()?.takeIf(String::isNotEmpty) ?: return invalid
                val description = (option["description"] as? String)?.trim().orEmpty()
                val recommended = option["recommended"] == true
                GenUiSelectOption(id, text, subtitle = description, recommended = recommended)
            }
            if (options.isEmpty() || options.distinctBy { it.id }.size != raw.size || options.distinctBy { it.title }.size != raw.size) return invalid
            A2UiValidationResult.Valid(
                GenUiAllowedKind.SELECT_LIST, title, label,
                GenUiPayload(options = options.toImmutableList(), fallbackText = fallback, sessionInput = true),
            )
        }
        return relabel(valid, title, label)
    }

    private fun tryChoiceList(
        card: A2UiComponentNode,
        byId: Map<String, A2UiComponentNode>,
        model: Map<String, Any?>,
        fallbackText: String,
    ): A2UiValidationResult.Valid? {
        val kids = childrenOf(card, byId)
        var title = ""
        val listNode = when {
            kids.size == 1 && kids[0].component == "List" -> kids[0]
            kids.size == 1 && kids[0].component == "Column" -> {
                var found: A2UiComponentNode? = null
                for (c in childrenOf(kids[0], byId)) {
                    when {
                        c.component == "Text" && title.isEmpty() -> title = nodeText(c, model)
                        c.component == "List" && found == null -> found = c
                        else -> return null
                    }
                }
                found ?: return null
            }
            else -> return null
        }
        val rows = childrenOf(listNode, byId)
        if (rows.isEmpty()) return null
        val options = mutableListOf<GenUiSelectOption>()
        for (row in rows) {
            if (row.component != "Row") return null
            var itemTitle = ""
            var itemSub = ""
            var sawPicker = false
            for (rc in childrenOf(row, byId)) {
                when (rc.component) {
                    "Icon" -> Unit
                    "Column" -> {
                        val texts = childrenOf(rc, byId)
                        if (texts.any { it.component != "Text" }) return null
                        if (texts.isNotEmpty()) itemTitle = nodeText(texts[0], model)
                        if (texts.size > 1) itemSub = nodeText(texts[1], model)
                    }
                    "Text" -> if (itemTitle.isEmpty()) itemTitle = nodeText(rc, model) else if (itemSub.isEmpty()) itemSub = nodeText(rc, model)
                    "ChoicePicker" -> sawPicker = true
                    else -> return null
                }
            }
            if (!sawPicker) return null
            options.add(GenUiSelectOption(row.id, itemTitle.ifBlank { row.id }, itemSub))
        }
        return A2UiValidationResult.Valid(
            kind = GenUiAllowedKind.SELECT_LIST,
            title = title.ifBlank { "선택 목록" },
            submitLabel = null,
            payload = GenUiPayload(options = options.toImmutableList(), fallbackText = fallbackText),
        )
    }

    private fun tryForm(
        column: A2UiComponentNode,
        byId: Map<String, A2UiComponentNode>,
        model: Map<String, Any?>,
        fallbackText: String,
    ): A2UiValidationResult? {
        val kids = childrenOf(column, byId)
        if (kids.isEmpty() || kids.any { it.component !in setOf("Text", "TextField", "CheckBox", "Button") }) return null
        if (kids.none { it.component == "TextField" } || kids.count { it.component == "Button" } > 1) return null

        var title = ""
        var pendingLabel: String? = null
        var submitLabel: String? = null
        val fields = mutableListOf<GenUiFormField>()

        for (child in kids) {
            when (child.component) {
                "Text" -> {
                    val txt = nodeText(child, model)
                    if (title.isEmpty() && fields.isEmpty() && pendingLabel == null) title = txt else pendingLabel = txt
                }
                "TextField" -> {
                    val label = boundStr(child.props["label"], model).ifBlank { pendingLabel ?: child.id }
                    pendingLabel = null
                    val placeholder = boundStr(child.props["placeholder"], model)
                    val value = boundStr(child.props["value"] ?: child.props["text"], model)
                    val required = child.props["required"] as? Boolean ?: false
                    if (secretRegex.containsMatchIn(child.id) || secretRegex.containsMatchIn(label) || secretRegex.containsMatchIn(placeholder)) {
                        return A2UiValidationResult.Rejected("secret_field_forbidden", "Secret field forbidden", fallbackText)
                    }
                    if (label.trim().lowercase() in forbiddenFieldLabels) {
                        return A2UiValidationResult.Rejected("authority_mimicry", "Forbidden approval label", fallbackText)
                    }
                    fields.add(GenUiFormField(child.id, label, value, placeholder, required))
                }
                "CheckBox" -> {
                    val label = boundStr(child.props["label"], model).ifBlank { pendingLabel ?: child.id }
                    pendingLabel = null
                    val checked = boundBool(child.props["value"] ?: child.props["checked"], model)
                    fields.add(GenUiFormField(child.id, label, checked.toString()))
                }
                "Button" -> {
                    val lbl = boundStr(child.props["label"] ?: child.props["text"], model)
                    if (lbl.isNotBlank()) {
                        if (A2UiPolicyText.isApprovalLabel(lbl)) {
                            return A2UiValidationResult.Rejected("authority_mimicry", "Button mimics approval", fallbackText)
                        }
                        submitLabel = lbl
                    }
                }
            }
        }
        return checkTitle(
            A2UiValidationResult.Valid(
                kind = GenUiAllowedKind.FORM,
                title = title.ifBlank { "폼" },
                submitLabel = submitLabel,
                payload = GenUiPayload(fields = fields.toImmutableList(), fallbackText = fallbackText),
            ),
            fallbackText,
        )
    }

    private fun tryTable(
        column: A2UiComponentNode,
        byId: Map<String, A2UiComponentNode>,
        model: Map<String, Any?>,
        fallbackText: String,
    ): A2UiValidationResult.Valid? {
        val kids = childrenOf(column, byId)
        val divIdx = kids.indexOfFirst { it.component == "Divider" }
        if (divIdx < 1) return null
        var title = ""
        val headerRows = mutableListOf<A2UiComponentNode>()
        for (i in 0 until divIdx) {
            val n = kids[i]
            when {
                n.component == "Text" && headerRows.isEmpty() && title.isEmpty() -> title = nodeText(n, model)
                n.component == "Row" -> headerRows.add(n)
                else -> return null
            }
        }
        if (headerRows.size != 1) return null
        fun cells(row: A2UiComponentNode): ImmutableList<String>? {
            val c = childrenOf(row, byId)
            if (c.isEmpty() || c.any { it.component != "Text" }) return null
            return c.map { nodeText(it, model) }.toImmutableList()
        }
        val headers = cells(headerRows[0]) ?: return null
        val rows = mutableListOf<ImmutableList<String>>()
        for (i in (divIdx + 1) until kids.size) {
            if (kids[i].component != "Row") return null
            rows.add(cells(kids[i]) ?: return null)
        }
        return A2UiValidationResult.Valid(
            kind = GenUiAllowedKind.DATA_TABLE,
            title = title.ifBlank { "표" },
            submitLabel = null,
            payload = GenUiPayload(tableHeaders = headers, tableRows = rows.toImmutableList(), fallbackText = fallbackText),
        )
    }

    private fun tryPreviewCard(
        column: A2UiComponentNode,
        byId: Map<String, A2UiComponentNode>,
        model: Map<String, Any?>,
        fallbackText: String,
    ): A2UiValidationResult.Valid? {
        val kids = childrenOf(column, byId)
        if (kids.size < 2 || kids.any { it.component !in setOf("Image", "Video", "Text", "Button") }) return null
        val media = kids.firstOrNull { it.component == "Image" || it.component == "Video" } ?: return null
        val texts = kids.filter { it.component == "Text" }.map { nodeText(it, model) }.filter { it.isNotBlank() }
        if (texts.isEmpty()) return null
        val btn = kids.firstOrNull { it.component == "Button" }
        val rawUrl = boundStr(btn?.props?.get("url") ?: media.props["url"] ?: media.props["src"], model)
        val url = rawUrl.takeIf { it.startsWith("https://") || it.startsWith("http://") }
        val live = media.component == "Video" || boundBool(media.props["live"], model)
        return A2UiValidationResult.Valid(
            kind = GenUiAllowedKind.PREVIEW_CARD,
            title = texts[0],
            submitLabel = null,
            payload = GenUiPayload(
                previewTitle = texts[0],
                previewSubtitle = texts.getOrNull(1),
                previewUrl = url,
                previewLive = live,
                fallbackText = fallbackText,
            ),
        )
    }

    private fun tryToggleGroup(
        column: A2UiComponentNode,
        byId: Map<String, A2UiComponentNode>,
        model: Map<String, Any?>,
        fallbackText: String,
    ): A2UiValidationResult.Valid? {
        val kids = childrenOf(column, byId)
        if (kids.isEmpty()) return null
        var title = ""
        val toggles = mutableListOf<GenUiToggleItem>()
        for (child in kids) {
            if (child.component == "Text" && toggles.isEmpty() && title.isEmpty()) {
                title = nodeText(child, model)
                continue
            }
            if (child.component != "Row") return null
            var label = ""
            var schedule = ""
            var cb: A2UiComponentNode? = null
            for (rc in childrenOf(child, byId)) {
                when (rc.component) {
                    "Text" -> if (label.isEmpty()) label = nodeText(rc, model) else if (schedule.isEmpty()) schedule = nodeText(rc, model)
                    "Column" -> {
                        val sub = childrenOf(rc, byId)
                        if (sub.any { it.component != "Text" }) return null
                        if (sub.isNotEmpty()) label = nodeText(sub[0], model)
                        if (sub.size > 1) schedule = nodeText(sub[1], model)
                    }
                    "CheckBox" -> if (cb == null) cb = rc else return null
                    else -> return null
                }
            }
            val checkbox = cb ?: return null
            val enabled = boundBool(checkbox.props["value"] ?: checkbox.props["checked"], model)
            val resolvedLabel = label.ifBlank { boundStr(checkbox.props["label"], model).ifBlank { checkbox.id } }
            toggles.add(GenUiToggleItem(checkbox.id, resolvedLabel, schedule, enabled))
        }
        if (toggles.isEmpty()) return null
        return A2UiValidationResult.Valid(
            kind = GenUiAllowedKind.TOGGLE_GROUP,
            title = title.ifBlank { "토글 묶음" },
            submitLabel = null,
            payload = GenUiPayload(toggles = toggles.toImmutableList(), fallbackText = fallbackText),
        )
    }

    private fun tryProgressGroup(
        column: A2UiComponentNode,
        byId: Map<String, A2UiComponentNode>,
        model: Map<String, Any?>,
        kindHint: String?,
        fallbackText: String,
    ): A2UiValidationResult.Valid? {
        val kids = childrenOf(column, byId)
        if (kids.isEmpty()) return null
        var title = ""
        var hasBar = false
        val items = mutableListOf<GenUiProgressItem>()
        for (child in kids) {
            if (child.component == "Text" && items.isEmpty() && title.isEmpty()) {
                title = nodeText(child, model)
                continue
            }
            if (child.component != "Row") return null
            var label = ""
            var detail = ""
            var fraction: Float? = null
            var rowBar = false
            for (rc in childrenOf(child, byId)) {
                when (rc.component) {
                    "Icon" -> Unit
                    "Column" -> {
                        val sub = childrenOf(rc, byId)
                        if (sub.any { it.component != "Text" }) return null
                        if (sub.isNotEmpty()) label = nodeText(sub[0], model)
                        if (sub.size > 1) detail = nodeText(sub[1], model)
                    }
                    "Text" -> {
                        val txt = nodeText(rc, model)
                        val ratio = parseRatio(txt)
                        if (ratio != null && label.isNotEmpty() && fraction == null) {
                            fraction = ratio
                            if (detail.isEmpty()) detail = txt
                        } else if (label.isEmpty()) {
                            label = txt
                        } else if (detail.isEmpty()) {
                            detail = txt
                        }
                    }
                    "ProgressBar" -> {
                        hasBar = true
                        rowBar = true
                        val num = boundFloat(rc.props["value"] ?: rc.props["fraction"], model)
                        if (num != null) {
                            fraction = if (num > 1f) (num / 100f).coerceIn(0f, 1f) else num.coerceIn(0f, 1f)
                        }
                        if (label.isEmpty()) label = boundStr(rc.props["label"], model)
                    }
                    else -> return null
                }
            }
            if (!rowBar && fraction == null && kindHint != "progress_group") return null
            items.add(GenUiProgressItem(label.ifBlank { child.id }, detail, fraction ?: 0f))
        }
        if (items.isEmpty()) return null
        if (!hasBar && kindHint != "progress_group" && items.all { it.fraction == 0f }) return null
        return A2UiValidationResult.Valid(
            kind = GenUiAllowedKind.PROGRESS_GROUP,
            title = title.ifBlank { "진행 상황" },
            submitLabel = null,
            payload = GenUiPayload(progressItems = items.toImmutableList(), fallbackText = fallbackText),
        )
    }

    private fun parseRatio(text: String): Float? {
        val trimmed = text.trim()
        if (trimmed == "완료" || trimmed.equals("done", ignoreCase = true)) return 1f
        Regex("(\\d{1,3}(?:\\.\\d+)?)\\s*%").find(trimmed)?.groupValues?.get(1)?.toFloatOrNull()?.let {
            return (it / 100f).coerceIn(0f, 1f)
        }
        Regex("(\\d+)\\s*/\\s*(\\d+)").find(trimmed)?.let { m ->
            val num = m.groupValues[1].toFloatOrNull() ?: return null
            val den = m.groupValues[2].toFloatOrNull() ?: return null
            if (den > 0f) return (num / den).coerceIn(0f, 1f)
        }
        return null
    }
}
