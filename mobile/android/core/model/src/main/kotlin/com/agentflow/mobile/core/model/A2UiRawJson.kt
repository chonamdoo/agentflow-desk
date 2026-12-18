package com.agentflow.mobile.core.model

import java.util.BitSet
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

object A2UiRawJson {
    const val MAX_DEPTH = 18
    const val MAX_NODES = 65_536
    const val IDENTIFIER_BYTES = 128
    private const val PATCH_DEPTH = -2
    private const val ENVELOPE_NODES = 64
    private const val MAX_KEPT_CHARS = 512
    private const val MAX_NUMBER_CHARS = 64
    private const val MAX_LONG_DIGITS = 19
    private const val ESCAPED_CHARS = 6
    private const val MAX_KEY_CHARS = 64
    private const val REJECTED_KEY = "a2uiRejected"
    private const val ELEMENT = "*"
    private const val ACTIVITY_TYPE = "genui"
    private const val MESSAGE_ID_PREFIX = "genui:"
    private const val SNAPSHOT_EVENT = "ACTIVITY_SNAPSHOT"

    internal val numberPattern = Regex("-?(0|[1-9][0-9]*)(\\.[0-9]+)?([eE][+-]?[0-9]+)?")
    private val storedBlockPath = listOf("blocks", ELEMENT)
    private val sessionBlockPath = listOf("items", ELEMENT, "item", "genuiBlocks", ELEMENT)
    private val identityKeys = setOf("blockId", "botId", "conversationId")
    private val blockKeys = identityKeys + "fenceIndex"
    private val frameKeys = setOf("type", "messageId", "activityType", "botId", "replace", "content", "patch", "timestamp")
    private val routingKeys = setOf("messageId", "botId")
    private val contentRoutingKeys = setOf("botId")
    private val activityEvents = setOf(SNAPSHOT_EVENT, "ACTIVITY_DELTA")
    private val booleans = setOf("true", "false")

    enum class GenUiEnvelope { VALID, INVALID_PAYLOAD, MALFORMED }

    sealed interface GenUiFrame {
        data object Ordinary : GenUiFrame

        data object Untrusted : GenUiFrame

        data class Routed(
            val messageId: String,
            val activityType: String,
            val botId: String?,
            val timestamp: Long?,
            val isFullSnapshot: Boolean,
            val envelope: GenUiEnvelope,
            val contentBotIds: Set<String?>,
        ) : GenUiFrame
    }

    private class Field(
        val text: String,
        val isString: Boolean,
        val isReadable: Boolean,
        val start: Int,
        val end: Int,
    ) {
        constructor(start: Int, end: Int) : this("", isString = false, isReadable = false, start = start, end = end)
    }

    private class Malformed : RuntimeException(null, null, false, false)

    private class BlockRange(val start: Int, val end: Int, var valid: Boolean)

    fun isGenUiActivity(activityType: String): Boolean =
        activityType.length == ACTIVITY_TYPE.length && activityType.indices.all { index ->
            val char = activityType[index]
            (if (char in 'A'..'Z') char + ('a' - 'A') else char) == ACTIVITY_TYPE[index]
        }

    fun fitsIdentifier(raw: String): Boolean =
        raw.length <= IDENTIFIER_BYTES && raw.encodeToByteArray().size <= IDENTIFIER_BYTES

    fun exactId(raw: String): String? {
        if (!fitsIdentifier(raw)) return null
        val text = raw.trim(' ')
        val isExact = text.isNotEmpty() && isAlphanumeric(text[0]) && text.all { isAlphanumeric(it) || it in "._:/-" }
        return text.takeIf { isExact }
    }

    fun submissionId(messageId: String, content: JsonObject): String? {
        val messageBlockId = exactId(messageId.removePrefix(MESSAGE_ID_PREFIX)) ?: return null
        val declared = content["blockId"] ?: return messageBlockId
        return (declared as? JsonPrimitive)?.takeIf { it.isString }?.let { exactId(it.content) }
    }

    fun hasValidBotId(content: JsonObject): Boolean = "botId" !in content || botId(content) != null

    fun botId(content: JsonObject): String? =
        (content["botId"] as? JsonPrimitive)?.takeIf { it.isString && exactId(it.content) == it.content }?.content

    fun acceptsBlock(content: JsonObject): Boolean = !isRejected(content) && accepts(content) && hasValidBotId(content)

    fun accepts(raw: String): Boolean = passes { Scanner(raw).document() }

    private inline fun passes(scan: () -> Unit): Boolean =
        try {
            scan()
            true
        } catch (malformed: Malformed) {
            false
        }

    private fun isAlphanumeric(char: Char): Boolean = char in 'a'..'z' || char in 'A'..'Z' || char in '0'..'9'

    fun accepts(value: JsonElement): Boolean = validNodeCount(value) != null

    fun acceptsSessionEntry(entry: JsonObject): Boolean {
        var total = 0
        for ((key, value) in entry) {
            if (!hasPairedSurrogates(key)) return false
            total += validNodeCount(value) ?: return false
            if (total > MAX_NODES + ENVELOPE_NODES) return false
        }
        return true
    }

    private fun validNodeCount(value: JsonElement): Int? {
        val pending = ArrayDeque(listOf(value to 0))
        var nodes = 1
        while (pending.isNotEmpty()) {
            val (element, depth) = pending.removeLast()
            if (depth > MAX_DEPTH) return null
            when (element) {
                is JsonObject -> {
                    nodes += element.size
                    if (nodes > MAX_NODES) return null
                    for ((key, child) in element) {
                        if (!hasPairedSurrogates(key)) return null
                        pending.addLast(child to depth + 1)
                    }
                }
                is JsonArray -> {
                    nodes += element.size
                    if (nodes > MAX_NODES) return null
                    element.forEach { pending.addLast(it to depth + 1) }
                }
                is JsonNull -> Unit
                is JsonPrimitive -> {
                    val valid = if (element.isString) hasPairedSurrogates(element.content) else isLiteral(element.content)
                    if (!valid) return null
                }
            }
        }
        return nodes
    }

    fun guardStoredBlocks(raw: String): String = guard(raw, storedBlockPath, isEnvelope = false)

    fun guardSessionBlocks(raw: String): String = guard(raw, sessionBlockPath, isEnvelope = true)

    fun isRejected(content: JsonObject): Boolean = REJECTED_KEY in content

    fun rejectedContent(identity: JsonObject? = null): JsonObject {
        val kept = linkedMapOf<String, JsonElement>(REJECTED_KEY to JsonPrimitive(true))
        for (key in identityKeys) {
            val value = identity?.get(key) as? JsonPrimitive ?: continue
            if (value.isString && value.content.length <= MAX_KEPT_CHARS && hasPairedSurrogates(value.content)) kept[key] = value
        }
        return JsonObject(kept)
    }

    fun classifyFrame(raw: String): GenUiFrame {
        val scanner = Scanner(raw)
        val fields = scanner.fields(frameKeys, routingKeys)
        val types = fields.getValue("type")
        val isActivity = types.any { it.text in activityEvents }
        val isCutBeforeType = !scanner.isFinished() && types.none { it.isReadable }
        if (!isActivity && !isCutBeforeType) return GenUiFrame.Ordinary
        val activityTypes = fields.getValue("activityType")
        val messageIds = fields.getValue("messageId")
        val declared = activityTypes.firstOrNull { isGenUiActivity(it.text) }
        val isUntyped = isActivity && (activityTypes.none() || activityTypes.any { !it.isString || it.text.isEmpty() })
        val isGenUi = declared != null || (isUntyped && messageIds.any { it.text.startsWith(MESSAGE_ID_PREFIX) })
        if (!isGenUi) return GenUiFrame.Ordinary
        val messageId = messageIds.singleOrNull()
            ?.takeIf { it.isString && it.text.isNotEmpty() && hasPairedSurrogates(it.text) }?.text
        val botIds = fields.getValue("botId")
        val botId = botIds.singleOrNull()?.let(::exactBotId)
        if (messageId == null || (botIds.isNotEmpty() && botId == null)) return GenUiFrame.Untrusted
        val isSnapshot = types.singleOrNull()?.let { it.isString && it.text == SNAPSHOT_EVENT } == true
        val payloadKey = if (isSnapshot) "content" else "patch"
        val timestamps = fields.getValue("timestamp")
        val timestamp = timestamps.singleOrNull()?.takeUnless { it.isString }?.let { wholeNumber(it.text) }
        val replaces = fields.getValue("replace")
        val isTyped = types.singleOrNull()?.isString == true &&
            declared != null && activityTypes.singleOrNull()?.isString == true &&
            fields.getValue(payloadKey).size == 1 &&
            (timestamps.isEmpty() || timestamp != null) &&
            replaces.all { !it.isString && it.text in booleans }
        return GenUiFrame.Routed(
            messageId = messageId,
            activityType = declared?.text ?: ACTIVITY_TYPE,
            botId = botId,
            timestamp = timestamp,
            isFullSnapshot = isSnapshot && replaces.all { it.text == "true" },
            envelope = when {
                isTyped && passes { Scanner(raw).frame() } -> GenUiEnvelope.VALID
                isTyped && passes { Scanner(raw).frame(payloadKey) } -> GenUiEnvelope.INVALID_PAYLOAD
                else -> GenUiEnvelope.MALFORMED
            },
            contentBotIds = fields.getValue("content").flatMapTo(linkedSetOf<String?>()) { contentBotIds(raw, it) },
        )
    }

    private fun exactBotId(field: Field): String? = field.text.takeIf { field.isString && exactId(it) == it }

    private fun contentBotIds(raw: String, content: Field): List<String?> {
        val body = raw.substring(content.start, content.end)
        if (!body.startsWith('{')) return emptyList()
        return Scanner(body).fields(contentRoutingKeys, contentRoutingKeys, keepsStrayValues = true)
            .getValue("botId").map(::exactBotId)
    }

    private fun wholeNumber(text: String): Long? {
        if (text.length > MAX_NUMBER_CHARS) return null
        val (whole, fraction, exponent) = numberPattern.matchEntire(text)?.destructured ?: return null
        val digits = (whole + fraction.drop(1)).trimStart('0')
        if (digits.isEmpty()) return 0L
        val power = if (exponent.isEmpty()) 0 else exponent.drop(1).removePrefix("+").toIntOrNull() ?: return null
        val significant = digits.trimEnd('0')
        val zeros = power.toLong() - fraction.drop(1).length + digits.length - significant.length
        if (zeros < 0 || significant.length + zeros > MAX_LONG_DIGITS) return null
        val sign = if (text.startsWith('-')) "-" else ""
        return (sign + significant + "0".repeat(zeros.toInt())).toLongOrNull()
    }

    private fun guard(raw: String, path: List<String>, isEnvelope: Boolean): String {
        val blocks = try {
            Scanner(raw).blocks(path, isEnvelope)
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
        private var hasEnvelope = false
        private var closed = false
        private var mark = 0
        private val found = mutableListOf<BlockRange>()

        fun document() {
            space()
            value(0)
            space()
            if (pos != text.length) fail()
        }

        fun frame(skippedKey: String? = null) {
            space()
            envelope(PATCH_DEPTH, skippedKey)
            space()
            if (pos != text.length) fail()
        }

        fun isFinished(): Boolean = closed && pos == text.length

        private fun envelope(patchDepth: Int, skippedKey: String? = null) {
            val seen = HashSet<String>()
            var total = 0
            members(strict = true) { key ->
                if (!seen.add(key)) fail()
                nodes = 0
                if (key == skippedKey) skipValue() else value(if (key == "patch") patchDepth else 0)
                total += nodes
                if (total > MAX_NODES + ENVELOPE_NODES) fail()
            }
        }

        fun numberOnly() {
            number()
            if (pos != text.length) fail()
        }

        fun blocks(path: List<String>, isEnvelope: Boolean): List<BlockRange> {
            hasEnvelope = isEnvelope
            space()
            walk(path, 0)
            return found
        }

        fun salvage(keys: Set<String>): Map<String, JsonElement> {
            val kept = linkedMapOf<String, JsonElement>()
            val seen = mutableSetOf<String>()
            var isAmbiguous = false
            try {
                space()
                members(strict = false) { key ->
                    val start = pos
                    skipValue()
                    if (key in keys) {
                        val isRepeated = !seen.add(key)
                        val value = if (isRepeated) null else scalar(start, pos)
                        isAmbiguous = isAmbiguous || (isRepeated && key in identityKeys)
                        when {
                            value != null -> kept[key] = value
                            key == "botId" -> kept[key] = JsonNull
                            else -> kept.remove(key)
                        }
                    }
                }
            } catch (malformed: Malformed) {
                return emptyMap()
            }
            if (isAmbiguous) kept.remove("blockId")
            return kept
        }

        fun fields(
            keys: Set<String>,
            strayKeys: Set<String>,
            keepsStrayValues: Boolean = false,
        ): Map<String, List<Field>> {
            val read = keys.associateWith { mutableListOf<Field>() }
            var lastKey = ""
            var valueStart = 0
            var valueEnd = -1
            try {
                space()
                members(strict = false, skipsBadKeys = true) { key ->
                    mark = pos
                    lastKey = key
                    valueStart = pos
                    valueEnd = -1
                    val values = read[key]
                    if (values == null) {
                        skipValue()
                    } else {
                        values.add(Field(pos, text.length))
                        values[values.lastIndex] = field()
                    }
                    valueEnd = pos
                    if (text[valueStart] in "{[") mark = pos
                }
                mark = pos
                space()
                closed = true
            } catch (malformed: Malformed) {
                closed = false
            }
            if (!closed && pos == text.length && mark == valueEnd) mark = valueStart
            if (valueEnd < 0) valueEnd = pos
            var at = text.indexOf('"', mark)
            while (at >= 0) {
                val stray = strayField(at, strayKeys, keepsStrayValues)
                val isInsideContent = !keepsStrayValues && lastKey == "content" && stray?.first == "botId" && at < valueEnd
                if (stray != null && !isInsideContent) read[stray.first]?.add(stray.second)
                at = text.indexOf('"', at + 1)
            }
            return read
        }

        private fun strayField(at: Int, keys: Set<String>, keepsValue: Boolean): Pair<String, Field>? {
            val head = Scanner(text.substring(at, minOf(text.length, at + MAX_KEY_CHARS)))
            val key = try {
                head.string(strict = false, keep = true)
            } catch (malformed: Malformed) {
                return null
            }
            if (key !in keys) return null
            val rest = Scanner(text, at + head.pos)
            rest.space()
            if (rest.pos == text.length || text[rest.pos] in ",]}") return null
            rest.take(':')
            rest.space()
            return key to (if (keepsValue) strayValue(rest.pos) else Field(rest.pos, text.length))
        }

        private fun strayValue(start: Int): Field {
            val window = text.substring(start, minOf(text.length, start + IDENTIFIER_BYTES * ESCAPED_CHARS + 2))
            return try {
                if (window.startsWith('"')) Scanner(window).field() else Field(start, start)
            } catch (malformed: Malformed) {
                Field(start, start)
            }
        }

        private fun field(): Field {
            val start = pos
            val first = peek()
            skipValue()
            return when (first) {
                '{', '[' -> Field(start, pos)
                '"' -> try {
                    val content = Scanner(text, start).string(strict = false, keep = true)
                    val isStrict = passes { Scanner(text, start).string(strict = true, keep = false) }
                    Field(content, isString = isStrict, isReadable = isStrict, start = start, end = pos)
                } catch (malformed: Malformed) {
                    Field(start, pos)
                }
                else -> Field(text.substring(start, pos), isString = false, isReadable = true, start = start, end = pos)
            }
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

        private fun keyOrEmpty(): String {
            val start = pos
            return try {
                string(strict = false, keep = true)
            } catch (malformed: Malformed) {
                pos = start
                skipString()
                ""
            }
        }

        private inline fun members(strict: Boolean, skipsBadKeys: Boolean = false, visit: (String) -> Unit) {
            expect('{')
            space()
            if (take('}')) return
            while (true) {
                mark = pos
                val key = if (skipsBadKeys) keyOrEmpty() else string(strict, keep = true)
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
            val start = pos
            take('-')
            if (!take('0')) digits()
            if (take('.')) digits()
            if (take('e') || take('E')) {
                if (!take('+')) take('-')
                digits()
            }
            if (!text.substring(start, pos).toDouble().isFinite()) fail()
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
                if (hasEnvelope) envelope(patchDepth = 0) else value(0)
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
            val objects = BitSet()
            var open = 0
            while (true) {
                when (val char = peek()) {
                    '"' -> skipString()
                    '{', '[' -> {
                        objects.set(open, char == '{')
                        open += 1
                        pos += 1
                    }
                    '}', ']' -> {
                        open -= 1
                        if (objects.get(open) != (char == '}')) fail()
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
