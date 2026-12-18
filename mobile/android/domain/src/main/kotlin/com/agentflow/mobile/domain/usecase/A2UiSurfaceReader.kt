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

    class Card(val surface: A2UiSurface, val fromMessages: Boolean)

    fun read(block: JsonObject, blockId: String): Card? {
        val nested = embedded(block["content"])
        val direct = embedded(block["a2ui"])
        val sources = listOfNotNull(block, nested, direct, embedded(nested?.get("a2ui")))
        val histories = sources.filter { "messages" in it }
        if (histories.isNotEmpty()) {
            val messages = histories.singleOrNull()?.get("messages") as? JsonArray
            val state = messages?.let(::reduce)
            val surface = A2UiSurface(
                surfaceId = state?.id ?: blockId,
                root = state?.root ?: "root",
                kindHint = state?.kind,
                components = state?.components?.values.orEmpty().toList(),
                dataModel = state?.model?.let(::toPlainMap).orEmpty(),
            )
            return Card(surface, fromMessages = true)
        }
        val source = direct ?: sources.firstOrNull { it["components"] is JsonArray } ?: return null
        val surface = A2UiSurface(
            surfaceId = source.text("surfaceId") ?: blockId,
            root = source.text("root") ?: source.text("rootId") ?: "root",
            kindHint = source.text("kindHint") ?: source.text("kind"),
            components = (source["components"] as? JsonArray).orEmpty().mapNotNull(::parseNode),
            dataModel = (source["dataModel"] as? JsonObject)?.let(::toPlainMap).orEmpty(),
        )
        return Card(surface, fromMessages = false)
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
                "createSurface" -> Surface(id).takeIf { it.create(body) }
                "updateComponents" -> state?.takeIf { it.updateNodes(body["components"], legacy = version == "0.9.1") }
                "updateDataModel" -> state?.takeIf { it.updateModel(body) }
                else -> null
            }
        }
        return state
    }

    private fun Surface.create(body: JsonObject): Boolean {
        if ("dataModel" in body) model = body["dataModel"] as? JsonObject ?: return false
        root = body.text("root") ?: body.text("rootId") ?: "root"
        kind = body.text("kindHint") ?: body.text("kind")
        return "components" !in body || updateNodes(body["components"], legacy = false)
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
        val path = if ("path" in body) {
            (body["path"] as? JsonPrimitive)?.takeIf { it.isString }?.content ?: return false
        } else {
            ""
        }
        if (path.isEmpty()) {
            val patch = body["value"] as? JsonObject ?: body["contents"] as? JsonObject ?: return false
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
