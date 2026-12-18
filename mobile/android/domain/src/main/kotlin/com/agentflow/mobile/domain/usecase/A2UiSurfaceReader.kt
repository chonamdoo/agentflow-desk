package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.model.A2UiComponentNode
import com.agentflow.mobile.core.model.A2UiJsonPointer
import com.agentflow.mobile.core.model.A2UiSpec
import com.agentflow.mobile.core.model.A2UiSurface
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

    private class Surface(val id: String) {
        var root = "root"
        var kind: String? = null
        val components = linkedMapOf<String, A2UiComponentNode>()
        var model = JsonObject(emptyMap())
    }

    fun source(block: JsonObject): JsonObject? {
        val nested = embedded(block["content"])
        val direct = embedded(block["a2ui"])
        val sources = listOfNotNull(block, nested, direct, embedded(nested?.get("a2ui")))
        return sources.firstOrNull { "messages" in it }
            ?: direct
            ?: sources.firstOrNull { it["components"] is JsonArray }
    }

    private fun embedded(raw: JsonElement?): JsonObject? = when (raw) {
        is JsonObject -> raw
        is JsonArray -> JsonObject(mapOf("messages" to raw))
        else -> null
    }

    fun read(source: JsonObject, blockId: String): A2UiSurface {
        if ("messages" in source) {
            val state = reduce(source["messages"] as? JsonArray)
            return A2UiSurface(
                surfaceId = state?.id ?: blockId,
                root = state?.root ?: "root",
                kindHint = state?.kind,
                components = state?.components?.values.orEmpty().toList(),
                dataModel = state?.model?.let(::toPlainMap).orEmpty(),
            )
        }
        return A2UiSurface(
            surfaceId = source.text("surfaceId") ?: blockId,
            root = source.text("root") ?: source.text("rootId") ?: "root",
            kindHint = source.text("kindHint") ?: source.text("kind"),
            components = (source["components"] as? JsonArray).orEmpty().mapNotNull(::parseNode),
            dataModel = (source["dataModel"] as? JsonObject)?.let(::toPlainMap).orEmpty(),
        )
    }

    private fun reduce(messages: JsonArray?): Surface? {
        val surfaces = linkedMapOf<String, Surface>()
        val rejected = mutableSetOf<String>()
        for (raw in messages.orEmpty()) {
            val message = raw as? JsonObject ?: continue
            val key = (message.keys - "version").singleOrNull() ?: continue
            val body = message[key] as? JsonObject ?: continue
            val action = when (key) {
                "beginRendering" -> "createSurface"
                "surfaceUpdate" -> "updateComponents"
                "dataModelUpdate" -> "updateDataModel"
                in A2UiSpec.SERVER_MESSAGE_TYPES -> key
                else -> continue
            }
            val id = body.text("surfaceId") ?: "default"
            if (action == "deleteSurface" || ("version" in message && message.text("version") !in versions)) {
                surfaces.remove(id)
                rejected.add(id)
                continue
            }
            if (action == "createSurface") {
                val state = surfaces.getOrPut(id) { Surface(id) }
                if (state.create(body)) {
                    rejected.remove(id)
                } else {
                    surfaces.remove(id)
                    rejected.add(id)
                }
                continue
            }
            if (id in rejected) continue
            when (action) {
                "updateComponents" -> {
                    val nodes = body["components"] as? JsonArray ?: continue
                    val state = surfaces.getOrPut(id) { Surface(id) }
                    nodes.mapNotNull(::parseNode).forEach { node ->
                        if (safeId.matches(node.id)) state.components[node.id] = node
                    }
                }
                "updateDataModel" -> {
                    val state = surfaces.getOrPut(id) { Surface(id) }
                    state.model = updateModel(state.model, body)
                }
            }
        }
        return surfaces.values.firstOrNull()
    }

    private fun Surface.create(body: JsonObject): Boolean {
        val batch = linkedMapOf<String, A2UiComponentNode>()
        if ("components" in body) {
            val nodes = body["components"] as? JsonArray ?: return false
            for (raw in nodes) {
                val node = parseNode(raw) ?: return false
                if (!safeId.matches(node.id) || batch.put(node.id, node) != null) return false
            }
        }
        if ("dataModel" in body) model = body["dataModel"] as? JsonObject ?: return false
        components.putAll(batch)
        root = body.text("root") ?: body.text("rootId") ?: root
        kind = body.text("kind") ?: kind
        return true
    }

    private fun updateModel(model: JsonObject, body: JsonObject): JsonObject {
        val path = (body["path"] as? JsonPrimitive)?.takeIf { it.isString }?.content
        if (path.isNullOrEmpty()) {
            val patch = body["value"] as? JsonObject ?: body["contents"] as? JsonObject ?: return model
            return JsonObject(model + patch)
        }
        if (path.length > MAX_POINTER_LENGTH || invalidEscape.containsMatchIn(path)) return model
        val segments = A2UiJsonPointer.decodeSegments(path) ?: return model
        var value = body["value"] ?: return model
        val parents = mutableListOf<JsonObject>()
        var current = model
        for (key in segments) {
            parents += current
            current = current[key] as? JsonObject ?: JsonObject(emptyMap())
        }
        for (index in segments.indices.reversed()) {
            value = JsonObject(parents[index] + (segments[index] to value))
        }
        return value as? JsonObject ?: model
    }

    private fun JsonObject.text(key: String): String? =
        (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content?.trim()?.takeIf { it.isNotEmpty() }

    private fun parseNode(raw: JsonElement): A2UiComponentNode? {
        val obj = raw as? JsonObject ?: return null
        val id = obj.text("id") ?: return null
        val wrapped = obj["component"] as? JsonObject
        val component = when {
            wrapped != null -> wrapped.keys.singleOrNull() ?: return null
            "component" in obj -> obj.text("component") ?: return null
            else -> obj.text("type") ?: return null
        }
        val props = if (wrapped != null) {
            wrapped[component] as? JsonObject ?: return null
        } else {
            obj["props"] as? JsonObject ?: obj
        }
        val children = obj["children"] ?: props["children"]
        val list = children as? JsonArray ?: (children as? JsonObject)?.get("explicitList") as? JsonArray
        return A2UiComponentNode(
            id = id,
            component = component,
            child = obj.text("child") ?: props.text("child"),
            children = list.orEmpty().mapNotNull { (it as? JsonPrimitive)?.takeIf { child -> child.isString }?.content },
            props = toPlainMap(props).filterKeys { it !in setOf("id", "component", "type", "child", "children", "props") },
        )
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
