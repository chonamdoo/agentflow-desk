package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.model.A2UiComponentNode
import com.agentflow.mobile.core.model.A2UiSurface
import java.text.Normalizer
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.longOrNull

internal object A2UiReplayLimits {
    const val MESSAGES = 256
    const val COMPONENTS = 128
    const val CHILDREN = 256
    const val DATA_ENTRIES = 1_024
    const val DATA_DEPTH = 12
    const val WIRE_DEPTH = 18
    const val GRAPH_DEPTH = 16
    const val GRAPH_VISITS = 2_048
    const val IDENTIFIER_BYTES = 128
    const val POINTER_BYTES = 256
    const val STRING_BYTES = 8_192
    const val REPLAY_COST = 65_536
}

internal sealed interface A2UiIdentity {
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

        fun classify(raw: String): A2UiIdentity {
            val text = raw.trim(' ')
            return when {
                text.isEmpty() -> Blank
                text.length > A2UiReplayLimits.IDENTIFIER_BYTES -> Malformed
                !isAlphanumeric(text[0]) -> Malformed
                text.any { !isAlphanumeric(it) && it !in "._:/-" } -> Malformed
                else -> Exact(text)
            }
        }

        private fun isAlphanumeric(char: Char): Boolean =
            char in 'a'..'z' || char in 'A'..'Z' || char in '0'..'9'
    }
}

internal sealed interface A2UiReadResult {
    data object Absent : A2UiReadResult
    data object Invalid : A2UiReadResult
    data object Deleted : A2UiReadResult
    data class Ready(val surface: A2UiSurface, val replayed: Boolean) : A2UiReadResult
}

internal object A2UiSurfaceReader {
    private enum class Operation { CREATE, UPDATE_COMPONENTS, UPDATE_DATA, DELETE }

    private class Rejected : RuntimeException(null, null, false, false)

    private class EntryCounter {
        private var used = 0

        fun add() {
            used += 1
            if (used > A2UiReplayLimits.DATA_ENTRIES) reject()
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
    private val operations = mapOf(
        "createSurface" to Operation.CREATE,
        "beginRendering" to Operation.CREATE,
        "updateComponents" to Operation.UPDATE_COMPONENTS,
        "surfaceUpdate" to Operation.UPDATE_COMPONENTS,
        "updateDataModel" to Operation.UPDATE_DATA,
        "dataModelUpdate" to Operation.UPDATE_DATA,
        "deleteSurface" to Operation.DELETE,
    )

    fun read(content: JsonObject, blockId: String): A2UiReadResult =
        try {
            readSources(content, blockId)
        } catch (rejected: Rejected) {
            A2UiReadResult.Invalid
        }

    private fun reject(): Nothing = throw Rejected()

    private fun JsonObject.present(key: String): JsonElement? = this[key].takeUnless { it is JsonNull }

    private fun readSources(content: JsonObject, blockId: String): A2UiReadResult {
        val rawNested = content["content"]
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
            checkWireCost(listOfNotNull(source["components"], source["dataModel"]), depth = 3)
            state = create(source, EntryCounter())
        }
        checkGraph(state)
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

    private fun checkWireCost(roots: List<JsonElement>, depth: Int) {
        var cost = 0
        fun charge(amount: Int) {
            cost += amount
            if (cost > A2UiReplayLimits.REPLAY_COST) reject()
        }
        charge(roots.size)
        val pending = ArrayDeque(roots.map { it to depth })
        while (pending.isNotEmpty()) {
            val (element, level) = pending.removeLast()
            if (level > A2UiReplayLimits.WIRE_DEPTH) reject()
            when (element) {
                is JsonObject -> {
                    charge(element.size)
                    for ((key, value) in element) {
                        charge(textBytes(key))
                        checkKey(key)
                        pending.addLast(value to level + 1)
                    }
                }
                is JsonArray -> {
                    charge(element.size)
                    element.forEach { pending.addLast(it to level + 1) }
                }
                is JsonPrimitive -> if (element.isString) charge(textBytes(element.content))
            }
        }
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
        checkWireCost(listOf(messages), depth = 0)
        val entries = EntryCounter()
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
                    live = create(body, entries)
                }
                Operation.DELETE -> live = null
                Operation.UPDATE_COMPONENTS -> {
                    if (!created) reject()
                    addNodes(live ?: State(body), body["components"])
                }
                Operation.UPDATE_DATA -> {
                    if (!created) reject()
                    updateModel(live ?: State(body), body, entries)
                }
            }
        }
        return (surfaceId ?: reject()) to live
    }

    private fun create(source: JsonObject, entries: EntryCounter): State {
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
            state.model = plainObject(source["dataModel"] as? JsonObject ?: reject(), 0, entries)
        }
        if ("components" in source) addNodes(state, source["components"])
        return state
    }

    private fun addNodes(state: State, raw: JsonElement?) {
        val batch = raw as? JsonArray ?: reject()
        if (batch.size > A2UiReplayLimits.COMPONENTS) reject()
        val seen = mutableSetOf<String>()
        for (entry in batch) {
            val node = parseNode(entry)
            if (!seen.add(node.id)) reject()
            state.nodes[node.id] = node
            if (state.nodes.size > A2UiReplayLimits.COMPONENTS) reject()
        }
    }

    private fun parseNode(raw: JsonElement): A2UiComponentNode {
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
        val single = sources.mapNotNull { it.present("child") }
        val multiple = sources.mapNotNull { it.present("children") }
        if (single.size + multiple.size > 1) reject()
        return A2UiComponentNode(
            id = id,
            component = name,
            child = single.firstOrNull()?.let(::exact),
            children = multiple.firstOrNull()?.let(::childList).orEmpty(),
            props = plainObject(JsonObject(props.filterKeys { it !in structuralKeys }), 0, EntryCounter()),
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

    private fun updateModel(state: State, body: JsonObject, entries: EntryCounter) {
        val rawPath = body.present("path")
        val path = when {
            rawPath == null -> ""
            rawPath is JsonPrimitive && rawPath.isString -> rawPath.content
            else -> reject()
        }
        if (path.isEmpty()) {
            val patch = listOfNotNull(body.present("value"), body.present("contents")).singleOrNull() as? JsonObject
            state.model = state.model + plainObject(patch ?: reject(), 0, entries)
            return
        }
        if (body.present("contents") != null) reject()
        val raw = body["value"] ?: reject()
        val segments = pointerSegments(path)
        val value = plainValue(raw, segments.size, entries)
        state.model = putInObject(state.model, segments, 0, value)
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

    private fun putInObject(current: Map<*, *>, path: List<String>, index: Int, value: Any?): Map<String, Any?> {
        val copy = linkedMapOf<String, Any?>()
        for ((key, item) in current) copy[key as? String ?: reject()] = item
        val key = path[index]
        copy[key] = putValue(copy[key], path, index + 1, value)
        return copy
    }

    private fun putValue(current: Any?, path: List<String>, index: Int, value: Any?): Any? {
        if (index == path.size) return value
        return when (current) {
            null -> putInObject(emptyMap<String, Any?>(), path, index, value)
            is Map<*, *> -> putInObject(current, path, index, value)
            is List<*> -> {
                val position = arrayIndex(path[index])
                if (position >= current.size) reject()
                current.toMutableList().also { it[position] = putValue(it[position], path, index + 1, value) }
            }
            else -> reject()
        }
    }

    private fun arrayIndex(raw: String): Int {
        if (raw.any { it !in '0'..'9' } || (raw.length > 1 && raw[0] == '0')) reject()
        return raw.toIntOrNull() ?: reject()
    }

    private fun checkGraph(state: State) {
        for (node in state.nodes.values) {
            if (node.childIds().any { it !in state.nodes }) reject()
        }
        var visits = 0
        val pending = ArrayDeque(listOf(state.root to 0))
        while (pending.isNotEmpty()) {
            val (id, depth) = pending.removeLast()
            visits += 1
            if (visits > A2UiReplayLimits.GRAPH_VISITS || depth > A2UiReplayLimits.GRAPH_DEPTH) reject()
            state.nodes[id]?.childIds()?.forEach { pending.addLast(it to depth + 1) }
        }
    }

    private fun plainObject(source: JsonObject, depth: Int, entries: EntryCounter): Map<String, Any?> {
        if (depth > A2UiReplayLimits.DATA_DEPTH) reject()
        entries.add()
        return source.mapValues { (_, value) -> plainValue(value, depth + 1, entries) }
    }

    private fun plainValue(source: JsonElement, depth: Int, entries: EntryCounter): Any? {
        if (source is JsonObject) return plainObject(source, depth, entries)
        if (depth > A2UiReplayLimits.DATA_DEPTH) reject()
        entries.add()
        return when (source) {
            is JsonArray -> source.map { plainValue(it, depth + 1, entries) }
            is JsonNull -> null
            is JsonPrimitive -> when {
                source.isString -> source.content
                else -> source.booleanOrNull ?: source.longOrNull ?: source.doubleOrNull ?: source.content
            }
            is JsonObject -> reject()
        }
    }
}
