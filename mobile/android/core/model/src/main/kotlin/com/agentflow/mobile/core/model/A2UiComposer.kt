package com.agentflow.mobile.core.model

import kotlinx.collections.immutable.toImmutableList

sealed interface ComposedVerdict {
    data class Rendered(val card: ComposedCard) : ComposedVerdict

    data class TextOnly(val text: String) : ComposedVerdict

    data object Refused : ComposedVerdict
}

object A2UiComposer {
    const val CATALOG_ID = "agentflow.a2ui.v1"
    const val REFUSAL_MESSAGE = "보여 줄 수 없는 카드예요"
    private const val UNREADABLE = "유효하지 않은 A2UI 블록입니다."
    private const val MAX_DEPTH = 16
    private const val MAX_NODES = 200

    private val replyActions = setOf("choice.submit", "form.submit", "card.reply")
    private val forbiddenComponents = setOf(
        "tabs", "modal", "map", "favicon", "linkcard", "link_card", "citation", "approval_button", "approvalbutton",
        "card_state_badge", "cardstatebadge", "status_badge", "statusbadge", "cost_metric", "costmetric",
        "cost_token_figure", "gate_result", "gateresult", "gate_result_badge", "authority_chrome", "authoritychrome",
        "progress_badge", "install_button", "installbutton",
    )
    private val trustKeys = setOf(
        "surfacetrust", "surface_trust", "trustlevel", "trust_level", "hosttrusted", "host_trusted",
        "approvalgranted", "approval_granted", "preapproved", "pre_approved", "approvaltoken", "approval_token",
    )
    private val textKeys = listOf("text", "title", "label", "description", "alt", "placeholder")
    private val interpolation = Regex("""\$\{([^}]*)}""")

    private class Refusal : RuntimeException()

    private class Unreadable : RuntimeException()

    fun compose(surface: A2UiSurface): ComposedVerdict {
        val byId = surface.components.associateBy { it.id }
        return try {
            surface.components.forEach { inspect(it, byId, surface.dataModel) }
            if (hasTrustKey(surface.dataModel)) throw Refusal()
            if (surface.components.any { ComposedType.entries.none { type -> type.component == it.component } }) {
                return textOnly(surface)
            }
            val counter = IntArray(1)
            val root = build(surface.root, byId, surface.dataModel, emptySet(), counter)
            if (root.type != ComposedType.CARD) throw Unreadable()
            ComposedVerdict.Rendered(ComposedCard(root))
        } catch (refused: Refusal) {
            ComposedVerdict.Refused
        } catch (unreadable: Unreadable) {
            textOnly(surface)
        }
    }

    private fun textOnly(surface: A2UiSurface): ComposedVerdict =
        ComposedVerdict.TextOnly(
            surface.components
                .flatMap { node -> textKeys.map { resolveText(node.props[it], surface.dataModel) } }
                .filter { it.isNotBlank() }
                .joinToString("\n")
                .ifBlank { UNREADABLE },
        )

    private fun inspect(node: A2UiComponentNode, byId: Map<String, A2UiComponentNode>, model: Map<String, Any?>) {
        if (node.component.trim().lowercase() in forbiddenComponents) throw Refusal()
        if (hasTrustKey(node.props)) throw Refusal()
        val shown = textKeys.map { resolveText(node.props[it], model) }
        if (shown.any(A2UiPolicyText::isAuthorityTitle)) throw Refusal()
        val path = boundPath(node.props["value"])
        val isField = node.component == ComposedType.TEXT_FIELD.component
        if (isField) {
            val hints = listOf(node.id, path, resolveText(node.props["variant"], model)) + shown
            if (hints.any(A2UiPolicyText::isSecretHint) || resolveText(node.props["variant"], model).equals("obscured", true)) {
                throw Refusal()
            }
        }
        if (node.props.containsKey("action") || node.component == ComposedType.BUTTON.component) {
            val action = node.props["action"] as? Map<*, *> ?: throw Refusal()
            val name = (action["event"] as? Map<*, *>)?.get("name") as? String ?: throw Refusal()
            if (action.size != 1 || name !in replyActions) throw Refusal()
            if (caption(node, byId, model).any(A2UiPolicyText::isApprovalLabel)) throw Refusal()
        }
    }

    private fun caption(
        button: A2UiComponentNode,
        byId: Map<String, A2UiComponentNode>,
        model: Map<String, Any?>,
    ): List<String> {
        val seen = mutableSetOf<String>()
        val texts = mutableListOf<String>()
        fun walk(node: A2UiComponentNode) {
            if (!seen.add(node.id)) return
            textKeys.forEach { key -> resolveText(node.props[key], model).takeIf { it.isNotBlank() }?.let(texts::add) }
            node.childIds().forEach { id -> byId[id]?.let(::walk) }
        }
        walk(button)
        return if (texts.size > 1) texts + texts.joinToString("") + texts.joinToString(" ") else texts
    }

    private fun hasTrustKey(value: Any?): Boolean = when (value) {
        is Map<*, *> -> value.any { (key, item) -> key.toString().trim().lowercase() in trustKeys || hasTrustKey(item) }
        is List<*> -> value.any(::hasTrustKey)
        else -> false
    }

    private fun build(
        id: String,
        byId: Map<String, A2UiComponentNode>,
        model: Map<String, Any?>,
        ancestors: Set<String>,
        counter: IntArray,
    ): ComposedNode {
        if (id in ancestors || ancestors.size >= MAX_DEPTH || ++counter[0] > MAX_NODES) throw Unreadable()
        val node = byId[id] ?: throw Unreadable()
        val type = ComposedType.entries.firstOrNull { it.component == node.component } ?: throw Unreadable()
        val props = node.props
        val label = resolveText(props["label"], model)
        val children = if (type == ComposedType.BUTTON) {
            emptyList()
        } else {
            node.childIds().map { build(it, byId, model, ancestors + id, counter) }
        }
        val base = ComposedNode(id = id, type = type, text = label, children = children.toImmutableList())
        val path = boundPath(props["value"])
        val value = resolveText(props["value"], model)
        return when (type) {
            ComposedType.TEXT -> base.copy(
                text = resolveText(props["text"], model),
                heading = (props["variant"] as? String).orEmpty().startsWith("h"),
            )
            ComposedType.ICON -> base.copy(text = resolveText(props["name"], model))
            ComposedType.IMAGE, ComposedType.VIDEO, ComposedType.AUDIO -> base.copy(
                text = listOf("alt", "title", "description", "label")
                    .map { resolveText(props[it], model) }
                    .firstOrNull { it.isNotBlank() }
                    .orEmpty(),
                url = resolveText(props["url"], model),
            )
            ComposedType.PROGRESS -> {
                val max = number(props["max"], model)?.takeIf { it > 0f } ?: 1f
                base.copy(max = max, value = ((number(props["value"], model) ?: 0f) / max).coerceIn(0f, 1f).toString())
            }
            ComposedType.CHOICE -> base.copy(
                path = path,
                value = value,
                options = options(props["options"], model).toImmutableList(),
            )
            ComposedType.TEXT_FIELD -> base.copy(
                path = path,
                value = value,
                placeholder = resolveText(props["placeholder"], model),
            )
            ComposedType.CHECKBOX -> base.copy(path = path, value = if (value == "true") "true" else "false")
            ComposedType.SLIDER -> {
                val min = number(props["min"], model) ?: 0f
                val max = number(props["max"], model)?.takeIf { it > min } ?: (min + 1f)
                base.copy(
                    path = path,
                    value = plain((number(props["value"], model) ?: min).coerceIn(min, max)),
                    min = min,
                    max = max,
                    step = number(props["step"], model)?.takeIf { it > 0f } ?: 0f,
                )
            }
            ComposedType.DATE_TIME -> base.copy(
                path = path,
                value = value,
                showsDate = props["enableDate"] != false,
                showsTime = props["enableTime"] == true,
            )
            ComposedType.BUTTON -> button(node, base, byId, model)
            ComposedType.CARD, ComposedType.COLUMN, ComposedType.ROW, ComposedType.LIST, ComposedType.DIVIDER -> base
        }
    }

    private fun button(
        node: A2UiComponentNode,
        base: ComposedNode,
        byId: Map<String, A2UiComponentNode>,
        model: Map<String, Any?>,
    ): ComposedNode {
        val caption = caption(node, byId, model).firstOrNull() ?: throw Unreadable()
        val event = (node.props["action"] as? Map<*, *>)?.get("event") as? Map<*, *>
        val context = (event?.get("context") as? Map<*, *>).orEmpty()
        val enabled = node.props["enabled"] as? Map<*, *>
        val required = if (enabled?.get("@call") == "required") {
            listOf(boundPath((enabled["args"] as? Map<*, *>)?.get("value"))).filter { it.isNotEmpty() }
        } else {
            emptyList()
        }
        return base.copy(
            text = caption,
            value = if (node.props["enabled"] == false) "false" else "true",
            requiredPaths = required.toImmutableList(),
            sentPaths = context.values.map(::boundPath).filter { it.isNotEmpty() }.toImmutableList(),
        )
    }

    private fun options(raw: Any?, model: Map<String, Any?>): List<GenUiSelectOption> {
        val list = raw as? List<*> ?: throw Unreadable()
        return list.map { item ->
            val option = item as? Map<*, *> ?: throw Unreadable()
            val id = (option["id"] ?: option["value"]) as? String ?: throw Unreadable()
            GenUiSelectOption(id, resolveText(option["label"], model).ifBlank { id })
        }
    }

    private fun boundPath(raw: Any?): String = ((raw as? Map<*, *>)?.get("@path") as? String).orEmpty()

    private fun number(raw: Any?, model: Map<String, Any?>): Float? = resolveText(raw, model).toFloatOrNull()

    private fun plain(value: Any?): String = when (value) {
        null -> ""
        is String -> value
        is Number -> value.toDouble().let { if (it % 1.0 == 0.0) it.toLong().toString() else value.toString() }
        is Boolean -> value.toString()
        else -> ""
    }

    private fun resolveText(raw: Any?, model: Map<String, Any?>, depth: Int = 0): String {
        if (raw !is Map<*, *>) return plain(raw).trim()
        if (depth > 3) return ""
        if (raw.containsKey("@path")) return plain(A2UiJsonPointer.resolve(model, boundPath(raw))).trim()
        val args = raw["args"] as? Map<*, *> ?: return ""
        return when (raw["@call"]) {
            "formatString" -> interpolation.replace(plain(args["value"])) {
                plain(A2UiJsonPointer.resolve(model, it.groupValues[1].trim()))
            }.trim()
            "trim" -> resolveText(args["value"], model, depth + 1).trim()
            "pluralize" -> {
                val count = number(args["count"], model)
                val form = when {
                    count == 0f && args["zero"] != null -> args["zero"]
                    count == 1f && args["one"] != null -> args["one"]
                    else -> args["other"]
                }
                resolveText(form, model, depth + 1)
            }
            else -> ""
        }
    }
}
