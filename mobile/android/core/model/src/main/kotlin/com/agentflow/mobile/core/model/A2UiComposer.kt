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
    private const val MULTIPLE_SELECTION = "multipleSelection"
    private const val MAX_DEPTH = 16
    private const val MAX_NODES = 200
    private const val MAX_CHECKS = 32

    private val checkKeys = setOf("condition", "message")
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

    private class Refusal : RuntimeException()

    private class Unreadable : RuntimeException()

    fun compose(surface: A2UiSurface): ComposedVerdict = verdict(surface) {
        if (hasScript(surface.dataModel) || surface.components.any { hasScript(it.props) || hasRegex(it.props - "enabled") }) {
            throw Refusal()
        }
        if (hasTrustKey(surface.dataModel)) throw Refusal()
    }

    fun live(card: ComposedCard, values: Map<String, String>): ComposedVerdict {
        val surface = card.surface ?: return ComposedVerdict.Rendered(card)
        val byId = surface.components.associateBy { it.id }
        val unbound = mutableMapOf<String, Any>()
        var model = surface.dataModel
        card.inputs.forEach { input ->
            val segments = A2UiJsonPointer.decodeSegments(input.path) ?: return@forEach
            val current = if (segments.isEmpty()) {
                evaluate(byId[input.id]?.props?.get("value"), model)
            } else {
                A2UiJsonPointer.resolve(model, input.path)
            }
            val typed = values[input.key]
                ?: input.value.takeIf { input.type == ComposedType.SLIDER && current == null }
                ?: return@forEach
            val written: Any = when (input.type) {
                ComposedType.CHECKBOX -> typed == "true"
                ComposedType.SLIDER -> typed.toDoubleOrNull() ?: typed
                ComposedType.CHOICE -> if (input.multiple) input.picked(typed) else typed
                else -> typed
            }
            val unchanged = if (input.multiple) current == written else typed == input.value && current != null
            if (unchanged) return@forEach
            if (segments.isEmpty()) {
                unbound[input.id] = written
                return@forEach
            }
            model = (put(model, segments, written) as Map<*, *>).entries.associate { it.key.toString() to it.value }
        }
        val components = surface.components.map { node ->
            unbound[node.id]?.let { node.copy(props = node.props + ("value" to it)) } ?: node
        }
        return verdict(surface.copy(components = components, dataModel = model)) {}
    }

    private fun verdict(surface: A2UiSurface, check: () -> Unit): ComposedVerdict {
        val byId = surface.components.associateBy { it.id }
        return try {
            surface.components.forEach { inspect(it, byId, surface.dataModel) }
            check()
            if (surface.components.any { ComposedType.entries.none { type -> type.component == it.component } }) {
                return textOnly(surface)
            }
            if (surface.components.any { hasUnknownCall(it.props) }) throw Unreadable()
            val counter = IntArray(1)
            val root = build(surface.root, byId, surface.dataModel, emptySet(), counter)
            if (root.type != ComposedType.CARD) throw Unreadable()
            ComposedVerdict.Rendered(ComposedCard(root, surface))
        } catch (refused: Refusal) {
            ComposedVerdict.Refused
        } catch (unreadable: Unreadable) {
            textOnly(surface)
        }
    }

    private fun put(current: Any?, segments: List<String>, value: Any): Any {
        val head = segments.firstOrNull() ?: return value
        val tail = segments.drop(1)
        val index = head.toIntOrNull()
        if (current is List<*> && index != null && index in current.indices) {
            return current.toMutableList().also { it[index] = put(it[index], tail, value) }
        }
        val map = (current as? Map<*, *>).orEmpty()
        return map + (head to put(map[head], tail, value))
    }

    private fun anyNested(value: Any?, matches: (Any?) -> Boolean): Boolean = matches(value) || when (value) {
        is Map<*, *> -> value.values.any { anyNested(it, matches) }
        is List<*> -> value.any { anyNested(it, matches) }
        else -> false
    }

    private fun hasScript(value: Any?): Boolean = anyNested(value) { it is String && A2UiPolicyText.isScript(it) }

    private fun hasRegex(value: Any?): Boolean = anyNested(value) { (it as? Map<*, *>)?.get("@call") == "regex" }

    private fun hasUnknownCall(value: Any?): Boolean = anyNested(value) {
        val name = (it as? Map<*, *>)?.get("@call")
        name != null && name !in A2UiExpression.functions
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
        if (isInput(node)) inspectInput(node, model)
        if (node.props.containsKey("action") || node.component == ComposedType.BUTTON.component) {
            val action = node.props["action"] as? Map<*, *> ?: throw Refusal()
            val name = (action["event"] as? Map<*, *>)?.get("name") as? String ?: throw Refusal()
            if (action.size != 1 || name !in replyActions) throw Refusal()
            val fragments = subtree(node, byId)
                .flatMap { item -> textKeys.map { resolveText(item.props[it], model) } }
                .filter { it.isNotBlank() }
            if (fragments.any(A2UiPolicyText::containsApprovalWord)) throw Refusal()
            if (listOf(" ", "").any { A2UiPolicyText.isApprovalLabel(fragments.joinToString(it)) }) throw Refusal()
        }
    }

    private fun inspectInput(node: A2UiComponentNode, model: Map<String, Any?>) {
        val kinds = listOf("variant", "type").map { A2UiPolicyText.normalize(resolveText(node.props[it], model)) }
        if (kinds.any { it == "password" || it == "obscured" }) throw Refusal()
        val options = (node.props["options"] as? List<*>).orEmpty().flatMap { item ->
            val option = item as? Map<*, *>
            listOf("id", "value", "label").map { resolveText(option?.get(it), model) }
        }
        val pointers = mutableListOf<String>()
        anyNested(node.props) { item ->
            ((item as? Map<*, *>)?.get("@path") as? String)?.let(pointers::add)
            false
        }
        val labels = listOf("label", "placeholder", "name", "hint", "text", "title").map { resolveText(node.props[it], model) }
        if ((listOf(node.id) + labels + options + pointers + kinds).any(A2UiPolicyText::isSecretHint)) throw Refusal()
    }

    private fun subtree(root: A2UiComponentNode, byId: Map<String, A2UiComponentNode>): List<A2UiComponentNode> {
        val seen = mutableSetOf<String>()
        val found = mutableListOf<A2UiComponentNode>()
        fun walk(node: A2UiComponentNode) {
            if (!seen.add(node.id)) return
            found.add(node)
            node.childIds().forEach { id -> byId[id]?.let(::walk) }
        }
        walk(root)
        return found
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
            ComposedType.CHOICE -> {
                val bound = evaluate(props["value"], model)
                val multiple = bound is List<*> || resolveText(props["variant"], model) == MULTIPLE_SELECTION
                base.copy(
                    path = path,
                    value = if (multiple) ComposedNode.encodePicks((bound as? List<*> ?: listOf(bound)).map(::plainText)) else value,
                    options = options(props["options"], model).toImmutableList(),
                    multiple = multiple,
                )
            }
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
                    value = (number(props["value"], model) ?: min).coerceIn(min, max)
                        .let { if (it % 1f == 0f) it.toLong().toString() else it.toString() },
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
        val own = listOf("text", "label").map { resolveText(node.props[it], model) }.firstOrNull { it.isNotBlank() }
        val caption = own ?: subtree(node, byId)
            .filter { it.component == ComposedType.TEXT.component }
            .map { resolveText(it.props["text"], model) }
            .filter { it.isNotBlank() }
            .joinToString(" ")
            .ifBlank { throw Unreadable() }
        val event = (node.props["action"] as? Map<*, *>)?.get("event") as? Map<*, *>
        val context = (event?.get("context") as? Map<*, *>).orEmpty()
        val enabled = !node.props.containsKey("enabled") || evaluate(node.props["enabled"], model) == true
        val ready = enabled && checksPass(node, model) && byId.values.filter(::isInput).all { isAnswered(it, model) && checksPass(it, model) }
        return base.copy(
            text = caption,
            value = ready.toString(),
            sentPaths = context.values.map(::boundPath).filter { it.isNotEmpty() }.toImmutableList(),
        )
    }

    private fun isInput(node: A2UiComponentNode): Boolean =
        ComposedType.entries.any { it.isInput && it.component == node.component }

    private fun isAnswered(node: A2UiComponentNode, model: Map<String, Any?>): Boolean {
        if (!resolveText(node.props["required"], model).equals("true", ignoreCase = true)) return true
        val value = evaluate(node.props["value"], model)
        val answers = (value as? List<*> ?: listOf(value)).map(::plainText)
        return when (node.component) {
            ComposedType.CHECKBOX.component -> answers.singleOrNull() == "true"
            ComposedType.CHOICE.component -> options(node.props["options"], model).any { it.id in answers }
            else -> answers.any { it.isNotBlank() }
        }
    }

    private fun checksPass(node: A2UiComponentNode, model: Map<String, Any?>): Boolean {
        val declared = listOf("checks", "@checks").filter { it in node.props }.map { node.props[it] }
        val checks = declared.flatMap { it as? List<*> ?: return false }
        return checks.size <= MAX_CHECKS && checks.all { item ->
            val check = item as? Map<*, *>
            check != null && check.keys == checkKeys && evaluate(check["condition"], model) == true
        }
    }

    private fun options(raw: Any?, model: Map<String, Any?>): List<GenUiSelectOption> {
        val list = raw as? List<*> ?: throw Unreadable()
        return list.map { item ->
            val option = item as? Map<*, *> ?: throw Unreadable()
            val id = (option["id"] ?: option["value"]) as? String ?: throw Unreadable()
            GenUiSelectOption(
                id = id,
                title = resolveText(option["label"], model).ifBlank { id },
                subtitle = resolveText(option["description"], model),
                recommended = option["recommended"] == true || evaluate(option["recommended"], model) == true,
            )
        }
    }

    private fun boundPath(raw: Any?): String = ((raw as? Map<*, *>)?.get("@path") as? String).orEmpty()

    private fun number(raw: Any?, model: Map<String, Any?>): Float? =
        A2UiExpression.number(evaluate(raw, model))?.toFloat()?.takeIf { it.isFinite() }

    private fun evaluate(raw: Any?, model: Map<String, Any?>): Any? =
        try {
            A2UiExpression.evaluate(raw, model)
        } catch (unproven: A2UiExpression.Unproven) {
            null
        }

    private fun resolveText(raw: Any?, model: Map<String, Any?>): String = plainText(evaluate(raw, model)).trim()

    private fun plainText(value: Any?): String =
        try {
            A2UiExpression.text(value)
        } catch (unproven: A2UiExpression.Unproven) {
            ""
        }
}
