package com.agentflow.mobile.core.agui

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

class JsonPatchException(message: String) : IllegalArgumentException(message)

object JsonPatchApplier {
    private val forbiddenSegments = setOf("__proto__", "constructor", "prototype")

    fun apply(document: JsonObject, ops: List<JsonPatchOp>): JsonObject {
        var current: JsonElement = document
        for (op in ops) {
            current = applySingle(current, op)
        }
        return current as? JsonObject
            ?: throw JsonPatchException("Patch resulted in non-object root")
    }

    fun applyElement(document: JsonElement, ops: List<JsonPatchOp>): JsonElement {
        var current = document
        for (op in ops) {
            current = applySingle(current, op)
        }
        return current
    }

    private fun applySingle(root: JsonElement, op: JsonPatchOp): JsonElement {
        if (op.path.isEmpty()) {
            return when (op) {
                is JsonPatchOp.Add -> op.value
                is JsonPatchOp.Replace -> op.value
                is JsonPatchOp.Remove -> throw JsonPatchException("Cannot remove document root")
            }
        }
        if (!op.path.startsWith("/")) {
            throw JsonPatchException("Invalid JSON Pointer: ${op.path}")
        }
        val tokens = op.path.substring(1).split('/').map(::unescapeToken)
        if (tokens.any { it in forbiddenSegments }) {
            throw JsonPatchException("Forbidden JSON Pointer segment in ${op.path}")
        }
        return mutateAt(root, tokens, 0, op)
    }

    private fun mutateAt(
        current: JsonElement,
        tokens: List<String>,
        index: Int,
        op: JsonPatchOp,
    ): JsonElement {
        val token = tokens[index]
        val isLeaf = index == tokens.lastIndex

        return when (current) {
            is JsonObject -> {
                val mutable = LinkedHashMap<String, JsonElement>(current.size + 1)
                mutable.putAll(current)
                if (isLeaf) {
                    when (op) {
                        is JsonPatchOp.Add -> mutable[token] = op.value
                        is JsonPatchOp.Replace -> {
                            if (!mutable.containsKey(token)) {
                                throw JsonPatchException("Replace target missing: ${op.path}")
                            }
                            mutable[token] = op.value
                        }
                        is JsonPatchOp.Remove -> {
                            if (!mutable.containsKey(token)) {
                                throw JsonPatchException("Remove target missing: ${op.path}")
                            }
                            mutable.remove(token)
                        }
                    }
                } else {
                    val child = mutable[token]
                        ?: throw JsonPatchException("Intermediate key missing: $token in ${op.path}")
                    mutable[token] = mutateAt(child, tokens, index + 1, op)
                }
                JsonObject(mutable)
            }

            is JsonArray -> {
                val mutable = ArrayList<JsonElement>(current.size + 1)
                mutable.addAll(current)
                if (isLeaf) {
                    when (op) {
                        is JsonPatchOp.Add -> {
                            if (token == "-") {
                                mutable.add(op.value)
                            } else {
                                val pos = parseArrayIndex(token, op.path)
                                if (pos !in 0..mutable.size) {
                                    throw JsonPatchException("Array add index out of bounds: $pos")
                                }
                                mutable.add(pos, op.value)
                            }
                        }
                        is JsonPatchOp.Replace -> {
                            val pos = parseArrayIndex(token, op.path)
                            if (pos !in mutable.indices) {
                                throw JsonPatchException("Array replace index out of bounds: $pos")
                            }
                            mutable[pos] = op.value
                        }
                        is JsonPatchOp.Remove -> {
                            val pos = parseArrayIndex(token, op.path)
                            if (pos !in mutable.indices) {
                                throw JsonPatchException("Array remove index out of bounds: $pos")
                            }
                            mutable.removeAt(pos)
                        }
                    }
                } else {
                    val pos = parseArrayIndex(token, op.path)
                    if (pos !in mutable.indices) {
                        throw JsonPatchException("Intermediate array index out of bounds: $pos")
                    }
                    mutable[pos] = mutateAt(mutable[pos], tokens, index + 1, op)
                }
                JsonArray(mutable)
            }

            else -> throw JsonPatchException("Cannot traverse primitive at $token in ${op.path}")
        }
    }

    private fun parseArrayIndex(token: String, path: String): Int {
        if (token.length > 1 && token.startsWith("0")) {
            throw JsonPatchException("Leading zero in array index: $path")
        }
        return token.toIntOrNull()
            ?: throw JsonPatchException("Non-numeric array index '$token' in $path")
    }

    private fun unescapeToken(token: String): String =
        token.replace("~1", "/").replace("~0", "~")
}
