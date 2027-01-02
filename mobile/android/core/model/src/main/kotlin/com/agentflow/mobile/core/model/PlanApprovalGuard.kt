package com.agentflow.mobile.core.model

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

object PlanApprovalGuard {
    const val EMPTY_PLAN_BLOCKED_REASON_KO: String =
        "계획 내용이 비어 있어 승인할 수 없어요. 계획을 먼저 작성해 달라고 요청하거나 거절해 주세요."

    private val PLAN_BODY_KEYS = listOf(
        "plan",
        "content",
        "markdown",
        "text",
        "rawInput",
        "raw_input",
    )
    private val PLAN_TOOL_NAMES = setOf("exitplanmode", "planapproval", "plan")
    private val FENCE_TAGS = listOf("markdown", "json", "text", "md")
    private val JSON_NUMBER_REGEX = Regex("^-?(?:0|[1-9][0-9]*)(?:\\.[0-9]+)?(?:[eE][+-]?[0-9]+)?$")
    private val json = Json { ignoreUnknownKeys = true }

    fun isPlanApprovalTool(toolName: String?, toolKind: String? = null): Boolean =
        matchesPlanTool(toolName) || matchesPlanTool(toolKind)

    private fun matchesPlanTool(raw: String?): Boolean {
        val cleaned = raw?.trim().orEmpty()
        if (cleaned.isEmpty()) return false
        val normalized = buildString(cleaned.length) {
            for (ch in cleaned) {
                if (!ch.isWhitespace() && ch != '_' && ch != '-') {
                    append(ch.lowercaseChar())
                }
            }
        }
        return normalized in PLAN_TOOL_NAMES
    }

    fun hasNonEmptyPlanText(raw: String?): Boolean {
        if (raw.isNullOrEmpty()) return false
        val normalized = normalizePlanText(raw)
        val body = unfencePlan(normalized.trim())
        if (body.isEmpty()) return false
        val parsed = parseStrictJson(body)
        return if (parsed != null) hasNonEmptyPlanValue(parsed) else true
    }

    private fun parseStrictJson(body: String): JsonElement? {
        if (body == "null" || body == "true" || body == "false" || JSON_NUMBER_REGEX.matches(body)) {
            return runCatching { json.parseToJsonElement(body) }.getOrNull()
        }
        val first = body.firstOrNull() ?: return null
        val last = body.lastOrNull() ?: return null
        val looksLikeContainerOrString =
            (first == '"' && last == '"' && body.length >= 2) ||
                (first == '{' && last == '}') ||
                (first == '[' && last == ']')
        if (!looksLikeContainerOrString) return null
        val parsed = runCatching { json.parseToJsonElement(body) }.getOrNull() ?: return null
        return parsed.takeIf(::isStrictJsonValue)
    }

    private fun isStrictJsonValue(element: JsonElement): Boolean = when (element) {
        JsonNull -> true
        is JsonPrimitive -> element.isString ||
            element.content == "true" ||
            element.content == "false" ||
            JSON_NUMBER_REGEX.matches(element.content)
        is JsonArray -> element.all(::isStrictJsonValue)
        is JsonObject -> element.values.all(::isStrictJsonValue)
    }

    fun hasNonEmptyPlanValue(value: JsonElement?): Boolean = when (value) {
        null, JsonNull -> false
        is JsonPrimitive -> value.isString && hasNonEmptyPlanText(value.contentOrNull)
        is JsonArray -> value.any(::hasNonEmptyPlanValue)
        is JsonObject -> PLAN_BODY_KEYS.any { key -> hasNonEmptyPlanValue(value[key]) }
    }

    fun isEmptyPlanApprovalBlocked(
        toolName: String?,
        toolKind: String? = null,
        toolInput: JsonElement? = null,
    ): Boolean {
        if (!isPlanApprovalTool(toolName, toolKind)) return false
        return !hasNonEmptyPlanValue(toolInput)
    }

    fun isEmptyPlanApprovalBlocked(
        approval: SessionToolApproval,
    ): Boolean = isEmptyPlanApprovalBlocked(
        toolName = approval.toolName,
        toolKind = approval.toolKind,
        toolInput = approval.toolInput,
    )

    private fun normalizePlanText(raw: String): String = buildString(raw.length) {
        var i = 0
        while (i < raw.length) {
            val cp = raw.codePointAt(i)
            val charCount = Character.charCount(cp)
            when {
                cp == ' '.code || cp == '\t'.code || cp == '\n'.code || cp == '\r'.code -> appendCodePoint(cp)
                Character.isWhitespace(cp) -> append(' ')
                cp == 0x061C ||
                    cp in 0x200B..0x200F ||
                    cp in 0x202A..0x202E ||
                    cp in 0x2060..0x206F ||
                    cp == 0xFEFF ||
                    cp in 0xE0000..0xE007F -> Unit
                Character.isISOControl(cp) -> Unit
                else -> appendCodePoint(cp)
            }
            i += charCount
        }
    }

    private fun unfencePlan(text: String): String {
        if (!text.startsWith("```")) return text
        val inner = text.removePrefix("```").removeSuffix("```").trim()
        for (tag in FENCE_TAGS) {
            if (inner.length >= tag.length && inner.substring(0, tag.length).equals(tag, ignoreCase = true)) {
                val body = inner.substring(tag.length)
                if (body.isEmpty() || body[0] in charArrayOf(' ', '\t', '\r', '\n', '{', '[')) {
                    return body.trim()
                }
            }
        }
        return inner
    }
}

object SecurityWarningText {
    fun normalizePlainText(raw: String?): String? {
        if (raw.isNullOrEmpty()) return null
        val cleaned = buildString(raw.length) {
            var i = 0
            while (i < raw.length) {
                val cp = raw.codePointAt(i)
                val charCount = Character.charCount(cp)
                when {
                    cp == '\n'.code || cp == '\r'.code || cp == '\t'.code -> append(' ')
                    cp == 0x061C ||
                        cp in 0x200B..0x200F ||
                        cp in 0x202A..0x202E ||
                        cp in 0x2060..0x206F ||
                        cp == 0xFEFF ||
                        cp in 0xE0000..0xE007F -> Unit
                    Character.isISOControl(cp) -> Unit
                    else -> appendCodePoint(cp)
                }
                i += charCount
            }
        }.trim()
        return cleaned.takeIf { it.isNotEmpty() }
    }
}

@androidx.compose.runtime.Immutable
data class HiddenCharScanResult(
    val count: Int,
    val distinctCodes: List<String>,
    val escapedText: String,
) {
    val hasHiddenChars: Boolean
        get() = count > 0
}

object HiddenCharScanner {
    fun isHiddenOrControlCodePoint(cp: Int): Boolean = when {
        cp == '\n'.code || cp == '\r'.code || cp == '\t'.code -> false
        cp == 0x061C -> true
        cp in 0x200B..0x200F -> true
        cp in 0x2028..0x202E -> true
        cp in 0x2060..0x206F -> true
        cp == 0xFEFF -> true
        cp in 0xE0000..0xE007F -> true
        Character.isISOControl(cp) -> true
        else -> false
    }

    fun formatCodePoint(cp: Int): String {
        val hex = cp.toString(16).uppercase().padStart(4, '0')
        return "<U+$hex>"
    }

    fun scan(raw: String?): HiddenCharScanResult {
        if (raw.isNullOrEmpty()) {
            return HiddenCharScanResult(count = 0, distinctCodes = emptyList(), escapedText = "")
        }
        var count = 0
        val codes = LinkedHashSet<String>()
        val escaped = buildString(raw.length) {
            var i = 0
            while (i < raw.length) {
                val cp = raw.codePointAt(i)
                val charCount = Character.charCount(cp)
                if (isHiddenOrControlCodePoint(cp)) {
                    val token = formatCodePoint(cp)
                    count += 1
                    codes.add(token)
                    append(token)
                } else {
                    appendCodePoint(cp)
                }
                i += charCount
            }
        }
        return HiddenCharScanResult(
            count = count,
            distinctCodes = codes.toList(),
            escapedText = escaped,
        )
    }

    fun scanAll(vararg texts: String?): HiddenCharScanResult {
        var total = 0
        val codes = LinkedHashSet<String>()
        val parts = ArrayList<String>(texts.size)
        for (text in texts) {
            if (text.isNullOrEmpty()) continue
            val res = scan(text)
            total += res.count
            codes.addAll(res.distinctCodes)
            if (res.hasHiddenChars) {
                parts.add(res.escapedText)
            }
        }
        return HiddenCharScanResult(
            count = total,
            distinctCodes = codes.toList(),
            escapedText = parts.joinToString("\n"),
        )
    }
}
