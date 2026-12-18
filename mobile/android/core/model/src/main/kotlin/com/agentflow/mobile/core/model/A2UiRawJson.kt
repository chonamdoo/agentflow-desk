package com.agentflow.mobile.core.model

import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

object A2UiRawJson {
    const val MAX_DEPTH = 24
    const val MAX_NODES = 65_536
    private const val MAX_KEPT_CHARS = 512
    private const val REJECTED_KEY = "a2uiRejected"
    private const val ELEMENT = "*"

    private val storedBlockPath = listOf("blocks", ELEMENT)
    private val sessionBlockPath = listOf("items", ELEMENT, "item", "genuiBlocks", ELEMENT)
    private val identityKeys = setOf("blockId", "botId", "conversationId")
    private val blockKeys = identityKeys + "fenceIndex"
    private val frameKeys = setOf("type", "messageId", "activityType", "timestamp")

    private class Malformed : RuntimeException(null, null, false, false)

    private class BlockRange(val start: Int, val end: Int, var valid: Boolean)

    fun accepts(raw: String): Boolean =
        try {
            Scanner(raw).document()
            true
        } catch (malformed: Malformed) {
            false
        }

    fun accepts(value: JsonElement): Boolean {
        val pending = ArrayDeque(listOf(value to 0))
        var nodes = 1
        while (pending.isNotEmpty()) {
            val (element, depth) = pending.removeLast()
            if (depth > MAX_DEPTH) return false
            when (element) {
                is JsonObject -> {
                    nodes += element.size
                    if (nodes > MAX_NODES) return false
                    for ((key, child) in element) {
                        if (!hasPairedSurrogates(key)) return false
                        pending.addLast(child to depth + 1)
                    }
                }
                is JsonArray -> {
                    nodes += element.size
                    if (nodes > MAX_NODES) return false
                    element.forEach { pending.addLast(it to depth + 1) }
                }
                is JsonNull -> Unit
                is JsonPrimitive -> {
                    val valid = if (element.isString) hasPairedSurrogates(element.content) else isLiteral(element.content)
                    if (!valid) return false
                }
            }
        }
        return true
    }

    fun guardStoredBlocks(raw: String): String = guard(raw, storedBlockPath)

    fun guardSessionBlocks(raw: String): String = guard(raw, sessionBlockPath)

    fun isRejected(content: JsonObject): Boolean = REJECTED_KEY in content

    fun rejectedContent(identity: JsonObject? = null): JsonObject {
        val kept = linkedMapOf<String, JsonElement>(REJECTED_KEY to JsonPrimitive(true))
        for (key in identityKeys) {
            val value = identity?.get(key) as? JsonPrimitive ?: continue
            if (value.isString && value.content.length <= MAX_KEPT_CHARS && hasPairedSurrogates(value.content)) kept[key] = value
        }
        return JsonObject(kept)
    }

    fun frameHeader(raw: String): JsonObject = JsonObject(Scanner(raw).salvage(frameKeys))

    private fun guard(raw: String, path: List<String>): String {
        val blocks = try {
            Scanner(raw).blocks(path)
        } catch (malformed: Malformed) {
            throw SerializationException("Malformed stored block response")
        }
        if (blocks.all { it.valid }) return raw
        val guarded = StringBuilder(raw.length)
        var copied = 0
        for (block in blocks) {
            if (block.valid) continue
            guarded.append(raw, copied, block.start).append(rejectedBlock(raw, block.start))
            copied = block.end
        }
        return guarded.append(raw, copied, raw.length).toString()
    }

    private fun rejectedBlock(raw: String, start: Int): String =
        JsonObject(Scanner(raw, start).salvage(blockKeys) + (REJECTED_KEY to JsonPrimitive(true))).toString()

    private fun hasPairedSurrogates(text: String): Boolean {
        var high = false
        for (char in text) {
            if (char.isLowSurrogate() != high) return false
            high = char.isHighSurrogate()
        }
        return !high
    }

    private fun isLiteral(text: String): Boolean =
        text == "true" || text == "false" ||
            try {
                Scanner(text).numberOnly()
                true
            } catch (malformed: Malformed) {
                false
            }

    private class Scanner(private val text: String, private var pos: Int = 0) {
        private var nodes = 0
        private val found = mutableListOf<BlockRange>()

        fun document() {
            space()
            value(0)
            space()
            if (pos != text.length) fail()
        }

        fun numberOnly() {
            number()
            if (pos != text.length) fail()
        }

        fun blocks(path: List<String>): List<BlockRange> {
            space()
            walk(path, 0)
            return found
        }

        fun salvage(keys: Set<String>): Map<String, JsonElement> {
            val kept = linkedMapOf<String, JsonElement>()
            val seen = mutableSetOf<String>()
            try {
                space()
                members(strict = false) { key ->
                    val start = pos
                    skipValue()
                    if (key in keys) {
                        val value = if (seen.add(key)) scalar(start, pos) else null
                        if (value == null) kept.remove(key) else kept[key] = value
                    }
                }
            } catch (malformed: Malformed) {
                return kept
            }
            return kept
        }

        private fun fail(): Nothing = throw Malformed()

        private fun peek(): Char = if (pos < text.length) text[pos] else fail()

        private fun next(): Char = peek().also { pos += 1 }

        private fun take(char: Char): Boolean {
            if (pos >= text.length || text[pos] != char) return false
            pos += 1
            return true
        }

        private fun expect(char: Char) {
            if (!take(char)) fail()
        }

        private fun space() {
            while (pos < text.length && text[pos] in " \t\r\n") pos += 1
        }

        private fun scalar(start: Int, end: Int): JsonPrimitive? {
            if (end - start > MAX_KEPT_CHARS) return null
            val raw = text.substring(start, end)
            if (raw[0] != '"') return raw.takeIf { isLiteral(it) }?.toLongOrNull()?.let { JsonPrimitive(it) }
            return try {
                JsonPrimitive(Scanner(raw).string(strict = true, keep = true))
            } catch (malformed: Malformed) {
                null
            }
        }

        private inline fun members(strict: Boolean, visit: (String) -> Unit) {
            expect('{')
            space()
            if (take('}')) return
            while (true) {
                val key = string(strict, keep = true)
                space()
                expect(':')
                space()
                visit(key)
                space()
                if (take('}')) return
                expect(',')
                space()
            }
        }

        private inline fun elements(visit: () -> Unit) {
            expect('[')
            space()
            if (take(']')) return
            while (true) {
                visit()
                space()
                if (take(']')) return
                expect(',')
                space()
            }
        }

        private fun value(depth: Int) {
            nodes += 1
            if (depth > MAX_DEPTH || nodes > MAX_NODES) fail()
            when (peek()) {
                '{' -> {
                    val seen = HashSet<String>()
                    members(strict = true) { key ->
                        if (!seen.add(key)) fail()
                        value(depth + 1)
                    }
                }
                '[' -> elements { value(depth + 1) }
                '"' -> string(strict = true, keep = false)
                't' -> word("true")
                'f' -> word("false")
                'n' -> word("null")
                else -> number()
            }
        }

        private fun word(expected: String) {
            if (!text.startsWith(expected, pos)) fail()
            pos += expected.length
        }

        private fun number() {
            take('-')
            if (!take('0')) digits()
            if (take('.')) digits()
            if (take('e') || take('E')) {
                if (!take('+')) take('-')
                digits()
            }
        }

        private fun digits() {
            val start = pos
            while (pos < text.length && text[pos] in '0'..'9') pos += 1
            if (pos == start) fail()
        }

        private fun string(strict: Boolean, keep: Boolean): String {
            expect('"')
            val start = pos
            var copy: StringBuilder? = null
            var high = false
            while (true) {
                val at = pos
                var char = next()
                if (char == '"') {
                    if (strict && high) fail()
                    if (!keep) return ""
                    return copy?.toString() ?: text.substring(start, at)
                }
                if (char == '\\') {
                    if (keep && copy == null) copy = StringBuilder().append(text, start, at)
                    char = escaped()
                } else if (strict && char < ' ') {
                    fail()
                }
                if (strict && char.isLowSurrogate() != high) fail()
                high = char.isHighSurrogate()
                copy?.append(char)
            }
        }

        private fun escaped(): Char = when (val char = next()) {
            '"', '\\', '/' -> char
            'b' -> '\b'
            'f' -> '\u000C'
            'n' -> '\n'
            'r' -> '\r'
            't' -> '\t'
            'u' -> {
                var code = 0
                repeat(4) { code = code * 16 + hexDigit(next()) }
                code.toChar()
            }
            else -> fail()
        }

        private fun hexDigit(char: Char): Int = when (char) {
            in '0'..'9' -> char - '0'
            in 'a'..'f' -> char - 'a' + 10
            in 'A'..'F' -> char - 'A' + 10
            else -> fail()
        }

        private fun walk(path: List<String>, step: Int) {
            if (step == path.size) {
                block()
            } else if (path[step] == ELEMENT && peek() == '[') {
                elements { walk(path, step + 1) }
            } else if (path[step] != ELEMENT && peek() == '{') {
                val first = found.size
                var matches = 0
                members(strict = false) { key ->
                    if (key == path[step]) {
                        matches += 1
                        walk(path, step + 1)
                    } else {
                        skipValue()
                    }
                }
                if (matches > 1) {
                    for (index in first until found.size) found[index].valid = false
                }
            } else {
                skipValue()
            }
        }

        private fun block() {
            val start = pos
            nodes = 0
            val valid = try {
                if (peek() != '{') fail()
                value(0)
                true
            } catch (malformed: Malformed) {
                pos = start
                skipValue()
                false
            }
            found.add(BlockRange(start, pos, valid))
        }

        private fun skipValue() {
            when (peek()) {
                '"' -> skipString()
                '{', '[' -> skipContainer()
                else -> skipBare()
            }
        }

        private fun skipContainer() {
            var open = 0
            while (true) {
                when (peek()) {
                    '"' -> skipString()
                    '{', '[' -> {
                        open += 1
                        pos += 1
                    }
                    '}', ']' -> {
                        open -= 1
                        pos += 1
                        if (open == 0) return
                    }
                    else -> pos += 1
                }
            }
        }

        private fun skipString() {
            expect('"')
            while (true) {
                when (next()) {
                    '"' -> return
                    '\\' -> next()
                    else -> Unit
                }
            }
        }

        private fun skipBare() {
            val start = pos
            while (pos < text.length && text[pos] > ' ' && text[pos] !in ",:{}[]\"\\") pos += 1
            if (pos == start) fail()
        }
    }
}
