package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.model.A2UiComponentNode
import com.agentflow.mobile.core.model.A2UiJsonPointer
import com.agentflow.mobile.core.model.A2UiSpec
import com.agentflow.mobile.core.model.A2UiSurface
import com.agentflow.mobile.core.model.GenUiAllowedKind
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.longOrNull

internal object A2UiSurfaceReader {
    private const val MAX_POINTER_LENGTH = 256
    private val versions = setOf(A2UiSpec.VERSION, "0.9.1")
    private val invalidEscape = Regex("~(?![01])")
    private val safeId = Regex("[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}")

    private class Surface(val id: String, val creation: JsonObject) {
        var root = "root"
        var kind: String? = null
        val components = linkedMapOf<String, A2UiComponentNode>()
        var model = JsonObject(emptyMap())
    }

    class Card(val surface: A2UiSurface, private val sources: List<JsonObject>) {
        fun matches(kind: GenUiAllowedKind): Boolean = sources.all { source ->
            listOfNotNull(source["componentType"], source["kind"], source["kindHint"]).all { field ->
                field is JsonNull || (field is JsonPrimitive && field.isString &&
                    (field.content.isBlank() || GenUiAllowedKind.fromWire(field.content) == kind))
            }
        }
    }

    fun read(block: JsonObject, blockId: String): Card? {
        val nested = embedded(block["content"])
        val sources = listOfNotNull(block, nested, embedded(block["a2ui"]), embedded(nested?.get("a2ui")))
        val histories = sources.filter { "messages" in it }
        val invalidWrapper = listOfNotNull(block["a2ui"], nested?.get("a2ui")).any {
            it !is JsonArray && (it !is JsonObject || ("components" !in it && "messages" !in it))
        }
        val state = if (invalidWrapper) {
            null
        } else if (histories.isNotEmpty()) {
            (histories.singleOrNull()?.get("messages") as? JsonArray)?.let(::reduce)
        } else {
            val flat = sources.filter { "components" in it }
            if (flat.isEmpty()) return null
            flat.singleOrNull()?.let { create(it.text("surfaceId") ?: blockId, it) }
        }?.takeIf { surface ->
            surface.components.values.all { node -> node.childIds().all { it in surface.components } }
        }
        val surface = A2UiSurface(
            surfaceId = state?.id ?: blockId,
            root = state?.root ?: "root",
            kindHint = state?.kind,
            components = state?.components?.values.orEmpty().toList(),
            dataModel = state?.model?.let(::toPlainMap).orEmpty(),
        )
        return Card(surface, if (state != null && histories.isNotEmpty()) sources + state.creation else sources)
    }

    private fun embedded(raw: JsonElement?): JsonObject? = when (raw) {
        is JsonObject -> raw
        is JsonArray -> JsonObject(mapOf("messages" to raw))
        else -> null
    }

    private fun reduce(messages: JsonArray): Surface? {
        var surfaceId: String? = null
        var state: Surface? = null
        var seenCreate = false
        for (raw in messages) {
            val message = raw as? JsonObject ?: return null
            val key = (message.keys - "version").singleOrNull() ?: return null
            val body = message[key] as? JsonObject ?: return null
            val id = body.text("surfaceId") ?: return null
            if (surfaceId != null && surfaceId != id) return null
            surfaceId = id
            val action = when (key) {
                "beginRendering" -> "createSurface"
                "surfaceUpdate" -> "updateComponents"
                "dataModelUpdate" -> "updateDataModel"
                "createSurface", "updateComponents", "updateDataModel", "deleteSurface" -> key
                else -> return null
            }
            if (action == "createSurface") seenCreate = true
            if (!seenCreate && action != "deleteSurface") return null
            val version = (message["version"] as? JsonPrimitive)?.takeIf { it.isString }?.content
            if ("version" in message && version !in versions) {
                state = null
                continue
            }
            state = when (action) {
                "createSurface" -> create(id, body)
                "updateComponents" -> state?.takeIf { it.updateNodes(body["components"], legacy = version == "0.9.1") }
                "updateDataModel" -> state?.takeIf { it.updateModel(body) }
                else -> null
            }
        }
        return state
    }

    private fun create(id: String, body: JsonObject): Surface? {
        val state = Surface(id, body)
        if ("dataModel" in body) state.model = body["dataModel"] as? JsonObject ?: return null
        val roots = listOfNotNull(body["root"], body["rootId"]).map {
            (it as? JsonPrimitive)?.takeIf { name -> name.isString }?.content?.trim() ?: return null
        }.filter { it.isNotEmpty() }.distinct()
        if (roots.size > 1) return null
        state.root = roots.singleOrNull() ?: "root"
        state.kind = (body.text("kindHint") ?: body.text("kind") ?: body.text("componentType"))?.lowercase()
        if ("components" in body && !state.updateNodes(body["components"], legacy = false)) return null
        return state
    }

    private fun Surface.updateNodes(raw: JsonElement?, legacy: Boolean): Boolean {
        val nodes = raw as? JsonArray ?: return false
        val seen = mutableSetOf<String>()
        for (entry in nodes) {
            val node = parseNode(entry)
            if (node == null || !safeId.matches(node.id)) {
                if (legacy) continue
                return false
            }
            if (!legacy && !seen.add(node.id)) return false
            components[node.id] = node
        }
        return true
    }

    private fun Surface.updateModel(body: JsonObject): Boolean {
        if ("value" in body && "contents" in body) return false
        val path = if ("path" in body) {
            (body["path"] as? JsonPrimitive)?.takeIf { it.isString }?.content ?: return false
        } else {
            ""
        }
        if (path.isEmpty()) {
            val patch = (body["value"] ?: body["contents"]) as? JsonObject ?: return false
            model = JsonObject(model + patch)
            return true
        }
        if (path.length > MAX_POINTER_LENGTH || invalidEscape.containsMatchIn(path)) return false
        val segments = A2UiJsonPointer.decodeSegments(path) ?: return false
        var value = body["value"] ?: return false
        val parents = mutableListOf<JsonObject>()
        var current = model
        for (key in segments) {
            parents += current
            current = current[key] as? JsonObject ?: JsonObject(emptyMap())
        }
        for (index in segments.indices.reversed()) {
            value = JsonObject(parents[index] + (segments[index] to value))
        }
        model = value as? JsonObject ?: return false
        return true
    }

    private fun JsonObject.text(key: String): String? =
        (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content?.trim()?.takeIf { it.isNotEmpty() }

    private fun parseNode(raw: JsonElement): A2UiComponentNode? {
        val obj = raw as? JsonObject ?: return null
        val id = obj.text("id") ?: return null
        if ("component" in obj && "type" in obj) return null
        val wrapped = obj["component"] as? JsonObject
        val component: String
        val props: JsonObject
        if (wrapped != null) {
            if ("props" in obj) return null
            val entry = wrapped.entries.singleOrNull() ?: return null
            component = entry.key.trim().takeIf { it.isNotEmpty() } ?: return null
            props = entry.value as? JsonObject ?: return null
        } else {
            component = obj.text("component") ?: obj.text("type") ?: return null
            props = if ("props" in obj) obj["props"] as? JsonObject ?: return null else obj
        }
        if (props !== obj && props.keys.any { it in obj || it in setOf("id", "component", "type", "props") }) return null
        val links = if (props === obj) listOf(obj) else listOf(obj, props)
        val child = links.mapNotNull { it["child"] }
        val children = links.mapNotNull { it["children"] }
        if (child.size + children.size > 1) return null
        return A2UiComponentNode(
            id = id,
            component = component,
            child = child.singleOrNull()?.let { childId(it) ?: return null },
            children = children.singleOrNull()?.let { childList(it) ?: return null }.orEmpty(),
            props = toPlainMap(props).filterKeys { it !in setOf("id", "component", "type", "child", "children", "props") },
        )
    }

    private fun childId(raw: JsonElement): String? =
        (raw as? JsonPrimitive)?.takeIf { it.isString }?.content?.trim()?.takeIf(safeId::matches)

    private fun childList(raw: JsonElement): List<String>? {
        val list = when (raw) {
            is JsonArray -> raw
            is JsonObject -> raw.takeIf { it.size == 1 }?.get("explicitList") as? JsonArray ?: return null
            else -> return null
        }
        val ids = list.map { childId(it) ?: return null }
        return ids.takeIf { it.distinct().size == it.size }
    }

    private fun toPlainMap(obj: JsonObject): Map<String, Any?> =
        obj.mapValues { (_, v) -> toPlainValue(v) }

    private fun toPlainValue(element: JsonElement): Any? = when (element) {
        is JsonNull -> null
        is JsonPrimitive -> when {
            element.isString -> element.content
            element.booleanOrNull != null -> element.booleanOrNull
            element.longOrNull != null -> element.longOrNull
            element.doubleOrNull != null -> element.doubleOrNull
            else -> element.content
        }
        is JsonObject -> toPlainMap(element)
        is JsonArray -> element.map { toPlainValue(it) }
    }
}
