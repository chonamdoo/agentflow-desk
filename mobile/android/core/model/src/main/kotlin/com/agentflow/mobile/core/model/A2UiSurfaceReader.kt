package com.agentflow.mobile.core.model

import java.text.Normalizer
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.longOrNull

object A2UiReplayLimits {
    const val MESSAGES = 256
    const val COMPONENTS = 128
    const val CHILDREN = 256
    const val DATA_ENTRIES = 1_024
    const val DATA_DEPTH = 12
    const val WIRE_DEPTH = A2UiRawJson.MAX_DEPTH
    const val GRAPH_DEPTH = 16
    const val GRAPH_VISITS = 2_048
    const val IDENTIFIER_BYTES = A2UiRawJson.IDENTIFIER_BYTES
    const val POINTER_BYTES = 256
    const val STRING_BYTES = 8_192
    const val REPLAY_COST = 65_536
    const val NUMBER_BYTES = 64
    const val SAFE_INTEGER = 9_007_199_254_740_991L
}

sealed interface A2UiIdentity {
    data object Absent : A2UiIdentity
    data object Null : A2UiIdentity
    data object Blank : A2UiIdentity
    data object Malformed : A2UiIdentity
    data class Exact(val value: String) : A2UiIdentity

    companion object {
        fun classify(raw: JsonElement?): A2UiIdentity {
            if (raw == null) return Absent
            if (raw is JsonNull) return Null
            if (raw !is JsonPrimitive || !raw.isString) return Malformed
            return classify(raw.content)
        }

        fun fits(raw: String): Boolean = A2UiRawJson.fitsIdentifier(raw)

        fun classify(raw: String): A2UiIdentity = when {
            !fits(raw) -> Malformed
            raw.all { it == ' ' } -> Blank
            else -> A2UiRawJson.exactId(raw)?.let(::Exact) ?: Malformed
        }
    }
}

sealed interface A2UiReadResult {
    data object Absent : A2UiReadResult
    data object Invalid : A2UiReadResult
    data object Deleted : A2UiReadResult
    data class Ready(val surface: A2UiSurface, val replayed: Boolean) : A2UiReadResult
}

data class A2UiSurfaceCheck(val result: A2UiValidationResult, val replayed: Boolean)

object A2UiSurfaceReader {
    private enum class Operation { CREATE, UPDATE_COMPONENTS, UPDATE_DATA, DELETE }

    private class Rejected : RuntimeException(null, null, false, false)

    private class ReplayBudget {
        private var usedEntries = 0
        private var usedCost = 0

        fun addEntry() {
            usedEntries += 1
            if (usedEntries > A2UiReplayLimits.DATA_ENTRIES) reject()
        }

        fun charge(amount: Int) {
            usedCost += amount
            if (usedCost > A2UiReplayLimits.REPLAY_COST) reject()
        }
    }

    private class State(val source: JsonObject) {
        var root = "root"
        val nodes = linkedMapOf<String, A2UiComponentNode>()
        var model: Map<String, Any?> = emptyMap()
    }

    private val versions = setOf("1.0", "0.9.1")
    private val unsafeKeys = setOf("__proto__", "constructor", "prototype")
    private val kindKeys = listOf("componentType", "kind", "kindHint")
    private val structuralKeys = setOf("id", "component", "type", "child", "children", "props")
    private val componentNames = A2UiSpec.ALLOWED_CATALOG_COMPONENTS + A2UiSpec.REJECTED_CATALOG_COMPONENTS +
        setOf("Map", "Favicon", "LinkCard", "Citation")
    private val operations = mapOf(
        "createSurface" to Operation.CREATE,
        "beginRendering" to Operation.CREATE,
        "updateComponents" to Operation.UPDATE_COMPONENTS,
        "surfaceUpdate" to Operation.UPDATE_COMPONENTS,
        "updateDataModel" to Operation.UPDATE_DATA,
        "dataModelUpdate" to Operation.UPDATE_DATA,
        "deleteSurface" to Operation.DELETE,
    )
    private val unreadable =
        A2UiValidationResult.Rejected("invalid_surface", "Unreadable A2UI surface", "유효하지 않은 A2UI 블록입니다.")

    val operationNames: Set<String> get() = operations.keys

    fun read(content: JsonObject, blockId: String): A2UiReadResult =
        try {
            readSources(content, blockId)
        } catch (rejected: Rejected) {
            A2UiReadResult.Invalid
        }

    fun unlinked(content: JsonObject, blockId: String): A2UiSurface? =
        try {
            (readSources(content, blockId, linked = false) as? A2UiReadResult.Ready)?.surface
        } catch (rejected: Rejected) {
            null
        }

    fun check(content: JsonObject, submissionId: String?, session: Boolean = false): A2UiSurfaceCheck? {
        val ready = when (val read = read(content, submissionId.orEmpty())) {
            A2UiReadResult.Absent -> return null
            A2UiReadResult.Invalid, A2UiReadResult.Deleted -> null
            is A2UiReadResult.Ready -> read.takeIf { submissionId != null }
        } ?: return A2UiSurfaceCheck(unreadable, replayed = false)
        val validated = A2UiSurfaceValidator.validate(ready.surface, session && !ready.replayed)
        if (validated !is A2UiValidationResult.Valid) return A2UiSurfaceCheck(validated, ready.replayed)
        val declared = ready.surface.kindHint
        val result = when {
            declared != null && GenUiAllowedKind.fromWire(declared) != validated.kind -> unreadable
            ready.replayed || validated.payload.sessionInput -> validated
            else -> A2UiSurfaceValidator.relabel(validated, text(content["title"]), text(content["submitLabel"]))
        }
        return A2UiSurfaceCheck(result, ready.replayed)
    }

    private fun text(raw: JsonElement?): String? = (raw as? JsonPrimitive)?.takeIf { it.isString }?.content

    private fun reject(): Nothing = throw Rejected()

    private fun JsonObject.present(key: String): JsonElement? = this[key].takeUnless { it is JsonNull }

    private fun readSources(content: JsonObject, blockId: String, linked: Boolean = true): A2UiReadResult {
        val rawNested = content["content"]
        if (rawNested is JsonArray && rawNested.size > A2UiReplayLimits.MESSAGES) reject()
        val nested = when {
            rawNested is JsonObject -> sourceRecord(rawNested)
            rawNested is JsonArray && rawNested.any { it is JsonObject && hasOperation(it) } -> sourceRecord(rawNested)
            else -> null
        }
        val wrappers = listOfNotNull(content.present("a2ui"), (rawNested as? JsonObject)?.present("a2ui")).map { raw ->
            sourceRecord(raw).also { if (it.present("messages") == null && it.present("components") == null) reject() }
        }
        val records = listOfNotNull(content, nested) + wrappers
        val histories = records.mapNotNull { it.present("messages") }
        val flats = records.filter { it.present("components") != null }
        if (histories.isEmpty() && flats.isEmpty()) return A2UiReadResult.Absent

        val surfaceId: String
        val state: State
        if (histories.isNotEmpty()) {
            val messages = histories.singleOrNull() as? JsonArray ?: reject()
            val (id, live) = replay(messages)
            surfaceId = id
            state = live ?: return A2UiReadResult.Deleted
        } else {
            val source = flats.singleOrNull() ?: reject()
            surfaceId = when (val id = A2UiIdentity.classify(source["surfaceId"])) {
                A2UiIdentity.Absent, A2UiIdentity.Null -> blockId
                is A2UiIdentity.Exact -> id.value
                A2UiIdentity.Blank, A2UiIdentity.Malformed -> reject()
            }
            val budget = ReplayBudget()
            checkWireCost(listOfNotNull(source["components"], source["dataModel"]), depth = 3, budget)
            state = create(source, budget)
        }
        if (linked) checkGraph(state)
        val surface = A2UiSurface(
            surfaceId = surfaceId,
            root = state.root,
            kindHint = declaredKind(records + state.source),
            components = state.nodes.values.toList(),
            dataModel = state.model,
        )
        return A2UiReadResult.Ready(surface, replayed = histories.isNotEmpty())
    }

    private fun hasOperation(record: JsonObject): Boolean = operations.keys.any { it in record }

    private fun sourceRecord(raw: JsonElement): JsonObject = when {
        raw is JsonArray -> JsonObject(mapOf("messages" to raw))
        raw is JsonObject && hasOperation(raw) -> JsonObject(mapOf("messages" to JsonArray(listOf(raw))))
        raw is JsonObject -> raw
        else -> reject()
    }

    private fun declaredKind(records: List<JsonObject>): String? {
        var declared: String? = null
        for (record in records) {
            for (key in kindKeys) {
                val kind = when (val value = A2UiIdentity.classify(record[key])) {
                    A2UiIdentity.Absent, A2UiIdentity.Null, A2UiIdentity.Blank -> continue
                    A2UiIdentity.Malformed -> reject()
                    is A2UiIdentity.Exact -> canonicalKind(value.value)
                }
                if (declared != null && declared != kind) reject()
                declared = kind
            }
        }
        return declared
    }

    private fun canonicalKind(raw: String): String = when (val kind = raw.lowercase()) {
        "select_list" -> "choice_list"
        "data_table" -> "table"
        else -> kind
    }

    private fun checkWireCost(roots: List<JsonElement>, depth: Int, budget: ReplayBudget) {
        budget.charge(roots.size)
        val pending = ArrayDeque(roots.map { it to depth })
        while (pending.isNotEmpty()) {
            val (element, level) = pending.removeLast()
            if (level > A2UiReplayLimits.WIRE_DEPTH) reject()
            when (element) {
                is JsonObject -> {
                    budget.charge(element.size)
                    for ((key, value) in element) {
                        budget.charge(textBytes(key))
                        checkKey(key)
                        pending.addLast(value to level + 1)
                    }
                }
                is JsonArray -> {
                    budget.charge(element.size)
                    element.forEach { pending.addLast(it to level + 1) }
                }
                is JsonNull -> Unit
                is JsonPrimitive -> if (element.isString) {
                    budget.charge(textBytes(element.content))
                } else {
                    checkLiteral(element.content)
                }
            }
        }
    }

    private fun checkLiteral(text: String) {
        if (text == "true" || text == "false") return
        if (text.length > A2UiReplayLimits.NUMBER_BYTES || !A2UiRawJson.numberPattern.matches(text)) reject()
        if (exceedsSafeInteger(text)) reject()
    }

    private fun exceedsSafeInteger(literal: String): Boolean {
        val unsigned = literal.removePrefix("-").lowercase()
        val mantissa = unsigned.substringBefore('e')
        val digits = mantissa.replace(".", "")
        val significant = digits.trimStart('0')
        if (significant.isEmpty()) return false
        val wholeCount = mantissa.substringBefore('.').length
        val integerDigits = wholeCount - (digits.length - significant.length) + exponentValue(unsigned.substringAfter('e', ""))
        val limit = A2UiReplayLimits.SAFE_INTEGER.toString()
        if (integerDigits != limit.length) return integerDigits > limit.length
        val head = significant.take(limit.length).padEnd(limit.length, '0')
        if (head != limit) return head > limit
        return significant.drop(limit.length).any { it != '0' }
    }

    private fun exponentValue(raw: String): Int {
        val digits = raw.trimStart('+', '-', '0')
        val magnitude = if (digits.length > 6) 1_000_000 else digits.toIntOrNull() ?: 0
        return if (raw.startsWith('-')) -magnitude else magnitude
    }

    private fun textBytes(text: String): Int {
        if (text.length > A2UiReplayLimits.STRING_BYTES) reject()
        val size = text.encodeToByteArray().size
        if (size > A2UiReplayLimits.STRING_BYTES) reject()
        return size
    }

    private fun checkKey(key: String) {
        if (key in unsafeKeys) reject()
        var index = 0
        while (index < key.length) {
            val code = key.codePointAt(index)
            if (isUnsafeCodePoint(code)) reject()
            index += Character.charCount(code)
        }
        if (!Normalizer.isNormalized(key, Normalizer.Form.NFC)) reject()
    }

    private fun isUnsafeCodePoint(code: Int): Boolean =
        code < 0x20 || code in 0x7F..0x9F || code == 0x061C || code in 0x200B..0x200F ||
            code in 0x2028..0x202E || code in 0x2060..0x2069 || code == 0xFEFF || code in 0xE0000..0xE007F

    private fun exact(raw: JsonElement?): String =
        (A2UiIdentity.classify(raw) as? A2UiIdentity.Exact)?.value ?: reject()

    private fun replay(messages: JsonArray): Pair<String, State?> {
        if (messages.isEmpty() || messages.size > A2UiReplayLimits.MESSAGES) reject()
        val budget = ReplayBudget()
        checkWireCost(listOf(messages), depth = 0, budget)
        var surfaceId: String? = null
        var created = false
        var live: State? = null
        for (raw in messages) {
            val message = raw as? JsonObject ?: reject()
            if ("version" in message) {
                val version = message["version"] as? JsonPrimitive ?: reject()
                if (!version.isString || version.content !in versions) reject()
            }
            val key = message.keys.singleOrNull { it != "version" } ?: reject()
            val operation = operations[key] ?: reject()
            val body = message[key] as? JsonObject ?: reject()
            val id = exact(body["surfaceId"])
            if (surfaceId != null && surfaceId != id) reject()
            surfaceId = id
            when (operation) {
                Operation.CREATE -> {
                    created = true
                    live = create(body, budget)
                }
                Operation.DELETE -> live = null
                Operation.UPDATE_COMPONENTS -> {
                    if (!created) reject()
                    addNodes(live ?: State(body), body["components"], budget)
                }
                Operation.UPDATE_DATA -> {
                    if (!created) reject()
                    updateModel(live ?: State(body), body, budget)
                }
            }
        }
        return (surfaceId ?: reject()) to live
    }

    private fun create(source: JsonObject, budget: ReplayBudget): State {
        val state = State(source)
        val roots = listOf(source["root"], source["rootId"]).mapNotNull { raw ->
            when (val id = A2UiIdentity.classify(raw)) {
                A2UiIdentity.Absent, A2UiIdentity.Null -> null
                is A2UiIdentity.Exact -> id.value
                A2UiIdentity.Blank, A2UiIdentity.Malformed -> reject()
            }
        }.distinct()
        if (roots.size > 1) reject()
        state.root = roots.firstOrNull() ?: "root"
        if ("dataModel" in source) {
            state.model = plainObject(source["dataModel"] as? JsonObject ?: reject(), 0, budget)
        }
        if ("components" in source) addNodes(state, source["components"], budget)
        return state
    }

    private fun addNodes(state: State, raw: JsonElement?, budget: ReplayBudget) {
        val batch = raw as? JsonArray ?: reject()
        if (batch.size > A2UiReplayLimits.COMPONENTS) reject()
        val seen = mutableSetOf<String>()
        for (entry in batch) {
            val node = parseNode(entry, budget)
            if (!seen.add(node.id)) reject()
            state.nodes[node.id] = node
            if (state.nodes.size > A2UiReplayLimits.COMPONENTS) reject()
        }
    }

    private fun namesOtherComponent(raw: JsonElement?, component: String): Boolean {
        val type = (A2UiIdentity.classify(raw) as? A2UiIdentity.Exact)?.value ?: return false
        return type != component && type in componentNames
    }

    private fun parseNode(raw: JsonElement, budget: ReplayBudget): A2UiComponentNode {
        val node = raw as? JsonObject ?: reject()
        val id = exact(node["id"])
        val declared = node.present("component")
        val nestedProps = node.present("props")
        val name: String
        val props: JsonObject
        if (declared is JsonObject) {
            if (nestedProps != null) reject()
            val entry = declared.entries.singleOrNull() ?: reject()
            name = exact(JsonPrimitive(entry.key))
            props = entry.value as? JsonObject ?: reject()
        } else {
            name = exact(declared ?: node.present("type"))
            props = if (nestedProps == null) node else nestedProps as? JsonObject ?: reject()
        }
        val separate = props !== node
        if (separate && props.keys.any { it in node || it == "id" || it == "component" || it == "props" }) reject()
        val sources = if (separate) listOf(node, props) else listOf(node)
        if (sources.any { namesOtherComponent(it["type"], name) }) reject()
        val single = sources.mapNotNull { it.present("child") }
        val multiple = sources.mapNotNull { it.present("children") }
        if (single.size + multiple.size > 1) reject()
        return A2UiComponentNode(
            id = id,
            component = name,
            child = single.firstOrNull()?.let(::exact),
            children = multiple.firstOrNull()?.let(::childList).orEmpty(),
            props = plainObject(JsonObject(props.filterKeys { it !in structuralKeys || (it == "type" && declared != null) }), 0, budget),
        )
    }

    private fun childList(raw: JsonElement): List<String> {
        val list = when (raw) {
            is JsonArray -> raw
            is JsonObject -> raw.takeIf { it.size == 1 }?.get("explicitList") as? JsonArray ?: reject()
            else -> reject()
        }
        if (list.size > A2UiReplayLimits.CHILDREN) reject()
        val ids = list.map(::exact)
        if (ids.toSet().size != ids.size) reject()
        return ids
    }

    private fun updateModel(state: State, body: JsonObject, budget: ReplayBudget) {
        val rawPath = body.present("path")
        val path = when {
            rawPath == null -> ""
            rawPath is JsonPrimitive && rawPath.isString -> rawPath.content
            else -> reject()
        }
        if (path.isEmpty()) {
            val patch = listOfNotNull(body.present("value"), body.present("contents")).singleOrNull() as? JsonObject
            if (patch == null) reject()
            budget.charge(state.model.size + patch.size)
            state.model = state.model + plainObject(patch, 0, budget)
            return
        }
        if (body.present("contents") != null) reject()
        val raw = body["value"] ?: reject()
        val segments = pointerSegments(path)
        val value = plainValue(raw, segments.size, budget)
        state.model = putInObject(state.model, segments, 0, value, budget)
    }

    private fun pointerSegments(path: String): List<String> {
        if (textBytes(path) > A2UiReplayLimits.POINTER_BYTES || path[0] != '/') reject()
        val segments = path.substring(1).split('/').map(::decodeSegment)
        if (segments.size > A2UiReplayLimits.DATA_DEPTH) reject()
        return segments
    }

    private fun decodeSegment(raw: String): String {
        if (raw.isEmpty()) reject()
        val decoded = StringBuilder()
        var index = 0
        while (index < raw.length) {
            if (raw[index] == '~') {
                index += 1
                decoded.append(
                    when (raw.getOrNull(index)) {
                        '0' -> '~'
                        '1' -> '/'
                        else -> reject()
                    },
                )
            } else {
                decoded.append(raw[index])
            }
            index += 1
        }
        return decoded.toString().also(::checkKey)
    }

    private fun putInObject(
        current: Map<*, *>,
        path: List<String>,
        index: Int,
        value: Any?,
        budget: ReplayBudget,
    ): Map<String, Any?> {
        budget.charge(current.size)
        val copy = linkedMapOf<String, Any?>()
        for ((key, item) in current) copy[key as? String ?: reject()] = item
        val key = path[index]
        copy[key] = putValue(copy[key], path, index + 1, value, budget)
        return copy
    }

    private fun putValue(current: Any?, path: List<String>, index: Int, value: Any?, budget: ReplayBudget): Any? {
        if (index == path.size) return value
        return when (current) {
            null -> {
                budget.addEntry()
                putInObject(emptyMap<String, Any?>(), path, index, value, budget)
            }
            is Map<*, *> -> putInObject(current, path, index, value, budget)
            is List<*> -> {
                val position = arrayIndex(path[index])
                if (position >= current.size) reject()
                budget.charge(current.size)
                current.toMutableList().also { it[position] = putValue(it[position], path, index + 1, value, budget) }
            }
            else -> reject()
        }
    }

    private fun arrayIndex(raw: String): Int {
        if (raw.any { it !in '0'..'9' } || (raw.length > 1 && raw[0] == '0')) reject()
        return raw.toIntOrNull() ?: reject()
    }

    private fun checkAcyclic(state: State) {
        val incoming = mutableMapOf<String, Int>()
        for (node in state.nodes.values) {
            for (child in node.childIds()) incoming[child] = (incoming[child] ?: 0) + 1
        }
        val ready = ArrayDeque(state.nodes.keys.filter { it !in incoming })
        var settled = 0
        while (ready.isNotEmpty()) {
            val id = ready.removeLast()
            settled += 1
            for (child in state.nodes.getValue(id).childIds()) {
                val remaining = incoming.getValue(child) - 1
                incoming[child] = remaining
                if (remaining == 0) ready.addLast(child)
            }
        }
        if (settled != state.nodes.size) reject()
    }

    private fun checkGraph(state: State) {
        if (state.root !in state.nodes) reject()
        for (node in state.nodes.values) {
            if (node.childIds().any { it !in state.nodes }) reject()
        }
        checkAcyclic(state)
        var visits = 0
        val pending = ArrayDeque(listOf(state.root to 0))
        while (pending.isNotEmpty()) {
            val (id, depth) = pending.removeLast()
            visits += 1
            if (visits > A2UiReplayLimits.GRAPH_VISITS || depth > A2UiReplayLimits.GRAPH_DEPTH) reject()
            state.nodes[id]?.childIds()?.forEach { pending.addLast(it to depth + 1) }
        }
    }

    private fun plainObject(source: JsonObject, depth: Int, budget: ReplayBudget): Map<String, Any?> {
        if (depth > A2UiReplayLimits.DATA_DEPTH) reject()
        budget.addEntry()
        return source.mapValues { (_, value) -> plainValue(value, depth + 1, budget) }
    }

    private fun plainValue(source: JsonElement, depth: Int, budget: ReplayBudget): Any? {
        if (source is JsonObject) return plainObject(source, depth, budget)
        if (depth > A2UiReplayLimits.DATA_DEPTH) reject()
        budget.addEntry()
        return when (source) {
            is JsonArray -> source.map { plainValue(it, depth + 1, budget) }
            is JsonNull -> null
            is JsonPrimitive -> when {
                source.isString -> source.content
                else -> source.booleanOrNull ?: source.longOrNull ?: source.doubleOrNull ?: reject()
            }
            is JsonObject -> reject()
        }
    }
}
