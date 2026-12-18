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

    sealed interface GenUiOwner {
        data object Missing : GenUiOwner

        data class Valid(val botId: String) : GenUiOwner

        data object Unreadable : GenUiOwner

        data object Conflict : GenUiOwner

        fun botIdOrNull(): String? = (this as? Valid)?.botId
    }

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
        ) : GenUiFrame {
            fun resolveOwner(streamBotId: String? = null): GenUiOwner =
                resolveOwner(botId ?: streamBotId, contentBotIds)
        }
    }

    fun resolveOwner(outerBotId: String?, contentBotIds: Collection<String?>): GenUiOwner {
        val distinct = contentBotIds.filterNotNull().toSet()
        if (outerBotId != null) {
            return when {
                distinct.any { it != outerBotId } -> GenUiOwner.Conflict
                distinct.isNotEmpty() && null in contentBotIds -> GenUiOwner.Unreadable
                else -> GenUiOwner.Valid(outerBotId)
            }
        }
        if (distinct.size > 1) return GenUiOwner.Conflict
        if (contentBotIds.any { it == null }) return GenUiOwner.Unreadable
        return distinct.singleOrNull()?.let(GenUiOwner::Valid) ?: GenUiOwner.Missing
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
                scanner.isFinished() && isTyped && passes { Scanner(raw).frame() } -> GenUiEnvelope.VALID
                scanner.isFinished() && isTyped && passes { Scanner(raw).frame(payloadKey) } -> GenUiEnvelope.INVALID_PAYLOAD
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

        private val slotFirst = 0
        private val slotNext = 1
        private val slotColon = 2
        private val slotValue = 3
        private val slotAfter = 4
        private val arrayFlag = 0x10

        private fun isSpaceChar(char: Char): Boolean = char in " \t\r\n"

        private fun skipStringToken(): Int {
            if (pos >= text.length || text[pos] != '"') return -1
            pos += 1
            while (pos < text.length) {
                val char = text[pos]
                pos += 1
                if (char == '"') return pos - 1
                if (char == '\\') {
                    if (pos >= text.length) return -1
                    pos += 1
                }
            }
            return -1
        }

        private fun decodeKeyToken(start: Int, end: Int): String? {
            val sub = Scanner(text.substring(start, end))
            return try {
                val decoded = sub.string(strict = false, keep = true)
                decoded.takeIf { sub.pos == end - start }
            } catch (malformed: Malformed) {
                null
            }
        }

        private fun peekNextNonSpace(from: Int): Char? {
            var cursor = from
            while (cursor < text.length && isSpaceChar(text[cursor])) cursor += 1
            return if (cursor < text.length) text[cursor] else null
        }

        private fun isEscapedQuote(at: Int, bound: Int): Boolean {
            var slashes = 0
            var cursor = at - 1
            while (cursor >= bound && text[cursor] == '\\') {
                slashes += 1
                cursor -= 1
            }
            return (slashes and 1) == 1
        }

        private fun recordField(
            read: Map<String, MutableList<Field>>,
            key: String?,
            start: Int,
            end: Int,
            isStringToken: Boolean,
            isReadableToken: Boolean,
        ) {
            val values = key?.let { read[it] } ?: return
            if (start >= end || text[start] in "{[") {
                values.add(Field(start, end))
                return
            }
            if (!isReadableToken) {
                values.add(Field(start, end))
                return
            }
            if (isStringToken) {
                val decoded = try {
                    val content = Scanner(text, start).string(strict = false, keep = true)
                    val isStrict = passes { Scanner(text, start).string(strict = true, keep = false) }
                    Field(content, isString = isStrict, isReadable = isStrict, start = start, end = end)
                } catch (malformed: Malformed) {
                    Field(start, end)
                }
                values.add(decoded)
            } else {
                values.add(Field(text.substring(start, end), isString = false, isReadable = true, start = start, end = end))
            }
        }

        fun fields(
            keys: Set<String>,
            strayKeys: Set<String>,
            keepsStrayValues: Boolean = false,
        ): Map<String, List<Field>> {
            val read = keys.associateWith { mutableListOf<Field>() }
            closed = false
            space()
            if (!take('{')) return read
            var stack = ByteArray(16)
            var depth = 1
            stack[0] = slotFirst.toByte()
            var isComplete = true
            var hasDepth1Error = false
            var hasPendingKey = false
            var pendingKeyName: String? = null
            var hasOpenValue = false
            var openValueKey: String? = null
            var openValueStart = 0
            var lastQuotePos = -1
            var lastStringEnd = -1
            var tailStart = -1

            fun push(state: Int) {
                if (depth == stack.size) stack = stack.copyOf(stack.size * 2)
                stack[depth] = state.toByte()
                depth += 1
            }

            fun flushPending(at: Int) {
                if (!hasPendingKey) return
                recordField(read, pendingKeyName, at, at, isStringToken = false, isReadableToken = false)
                hasPendingKey = false
                pendingKeyName = null
            }

            fun flushOpen() {
                if (!hasOpenValue) return
                recordField(read, openValueKey, openValueStart, text.length, isStringToken = false, isReadableToken = false)
                hasOpenValue = false
                openValueKey = null
            }

            while (depth > 0) {
                val top = stack[depth - 1].toInt()
                val isArray = (top and arrayFlag) != 0
                val slot = top and 0x0F
                space()
                if (pos >= text.length) {
                    isComplete = false
                    flushPending(text.length)
                    flushOpen()
                    break
                }
                val char = text[pos]

                if (!isArray && (slot == slotFirst || slot == slotNext)) {
                    if (slot == slotFirst && char == '}') {
                        pos += 1
                        lastStringEnd = -1
                        depth -= 1
                        if (depth == 1 && hasOpenValue) {
                            recordField(read, openValueKey, openValueStart, pos, isStringToken = false, isReadableToken = true)
                            hasOpenValue = false
                            openValueKey = null
                        }
                        continue
                    }
                    if (char == '"') {
                        val keyStart = pos
                        val quotePos = skipStringToken()
                        if (quotePos < 0) {
                            isComplete = false
                            flushOpen()
                            break
                        }
                        val keyName = if (depth == 1) decodeKeyToken(keyStart, pos) else null
                        lastQuotePos = quotePos
                        lastStringEnd = pos
                        stack[depth - 1] = slotColon.toByte()
                        if (depth == 1) {
                            hasPendingKey = true
                            pendingKeyName = keyName
                        }
                        continue
                    }
                    if (depth >= 2 && slot == slotNext && char == ',') {
                        pos += 1
                        lastStringEnd = -1
                        continue
                    }
                    if (char == '}') {
                        if (depth == 1) isComplete = false
                        pos += 1
                        lastStringEnd = -1
                        depth -= 1
                        if (depth == 1 && hasOpenValue) {
                            recordField(read, openValueKey, openValueStart, pos, isStringToken = false, isReadableToken = true)
                            hasOpenValue = false
                            openValueKey = null
                        }
                        continue
                    }
                    isComplete = false
                    flushOpen()
                    tailStart = pos
                    break
                }

                if (!isArray && slot == slotColon) {
                    if (char == ':') {
                        pos += 1
                        lastStringEnd = -1
                        stack[depth - 1] = slotValue.toByte()
                        continue
                    }
                    isComplete = false
                    val errStart = if (lastStringEnd == pos) lastQuotePos else pos
                    flushPending(pos)
                    flushOpen()
                    tailStart = errStart
                    break
                }

                if ((isArray && (slot == slotFirst || slot == slotNext)) || (!isArray && slot == slotValue)) {
                    if (isArray && slot == slotFirst && char == ']') {
                        pos += 1
                        lastStringEnd = -1
                        depth -= 1
                        if (depth == 1 && hasOpenValue) {
                            recordField(read, openValueKey, openValueStart, pos, isStringToken = false, isReadableToken = true)
                            hasOpenValue = false
                            openValueKey = null
                        }
                        continue
                    }
                    val valStart = pos
                    when (char) {
                        '{' -> {
                            pos += 1
                            lastStringEnd = -1
                            stack[depth - 1] = ((if (isArray) arrayFlag else 0) or slotAfter).toByte()
                            if (depth == 1) {
                                hasOpenValue = true
                                openValueKey = pendingKeyName
                                openValueStart = valStart
                                hasPendingKey = false
                                pendingKeyName = null
                            }
                            push(slotFirst)
                        }
                        '[' -> {
                            pos += 1
                            lastStringEnd = -1
                            stack[depth - 1] = ((if (isArray) arrayFlag else 0) or slotAfter).toByte()
                            if (depth == 1) {
                                hasOpenValue = true
                                openValueKey = pendingKeyName
                                openValueStart = valStart
                                hasPendingKey = false
                                pendingKeyName = null
                            }
                            push(arrayFlag or slotFirst)
                        }
                        '"' -> {
                            val quotePos = skipStringToken()
                            if (quotePos < 0) {
                                isComplete = false
                                if (depth == 1 && hasPendingKey) {
                                    recordField(read, pendingKeyName, valStart, text.length, isStringToken = false, isReadableToken = false)
                                    hasPendingKey = false
                                    pendingKeyName = null
                                }
                                flushOpen()
                                tailStart = text.length
                            } else {
                                lastQuotePos = quotePos
                                lastStringEnd = pos
                                if (depth == 1) {
                                    recordField(read, pendingKeyName, valStart, pos, isStringToken = true, isReadableToken = keepsStrayValues || !hasDepth1Error)
                                    hasPendingKey = false
                                    pendingKeyName = null
                                }
                                stack[depth - 1] = ((if (isArray) arrayFlag else 0) or slotAfter).toByte()
                            }
                        }
                        ',', '}', ']', ':' -> {
                            if (!isArray && (char == ',' || char == '}')) {
                                if (depth == 1) {
                                    isComplete = false
                                    hasDepth1Error = true
                                    flushPending(valStart)
                                }
                                stack[depth - 1] = slotAfter.toByte()
                            } else if (isArray && (char == ',' || char == ']') && (
                                    slot == slotNext || (char == ',' && peekNextNonSpace(pos + 1).let { it == ']' || it == ',' })
                                )
                            ) {
                                stack[depth - 1] = (arrayFlag or slotAfter).toByte()
                            } else {
                                isComplete = false
                                flushPending(valStart)
                                flushOpen()
                                tailStart = pos
                            }
                        }
                        else -> {
                            lastStringEnd = -1
                            while (pos < text.length && text[pos] > ' ' && text[pos] !in ",:{}[]\"\\") pos += 1
                            if (pos == valStart) {
                                if (depth == 1) {
                                    isComplete = false
                                    hasDepth1Error = true
                                    flushPending(valStart)
                                }
                                while (pos < text.length && !isSpaceChar(text[pos]) && text[pos] !in ",{}[]\"") pos += 1
                                stack[depth - 1] = ((if (isArray) arrayFlag else 0) or slotAfter).toByte()
                            } else {
                                if (depth == 1) {
                                    recordField(read, pendingKeyName, valStart, pos, isStringToken = false, isReadableToken = keepsStrayValues || !hasDepth1Error)
                                    hasPendingKey = false
                                    pendingKeyName = null
                                }
                                stack[depth - 1] = ((if (isArray) arrayFlag else 0) or slotAfter).toByte()
                            }
                        }
                    }
                    if (tailStart >= 0) break
                    continue
                }

                if (char == ',') {
                    pos += 1
                    lastStringEnd = -1
                    stack[depth - 1] = ((if (isArray) arrayFlag else 0) or slotNext).toByte()
                    continue
                }
                if ((!isArray && char == '}') || (isArray && char == ']')) {
                    pos += 1
                    lastStringEnd = -1
                    depth -= 1
                    if (depth == 1 && hasOpenValue) {
                        recordField(read, openValueKey, openValueStart, pos, isStringToken = false, isReadableToken = true)
                        hasOpenValue = false
                        openValueKey = null
                    }
                    continue
                }
                if (lastStringEnd == pos) {
                    isComplete = false
                    flushOpen()
                    tailStart = lastQuotePos
                    break
                }
                if (char in "{}[]") {
                    isComplete = false
                    flushOpen()
                    tailStart = pos
                    break
                }
                if (depth == 1) {
                    isComplete = false
                    hasDepth1Error = true
                }
                if (char == '"') {
                    val probeStart = pos
                    val probe = Scanner(text, probeStart)
                    if (!isArray && probe.skipStringToken() >= 0) {
                        val afterChar = peekNextNonSpace(probe.pos)
                        if (afterChar == null || afterChar == ':') {
                            stack[depth - 1] = slotNext.toByte()
                            continue
                        }
                        if (depth == 1 && afterChar !in ",}]" && decodeKeyToken(probeStart, probe.pos) in strayKeys) {
                            tailStart = probeStart
                            break
                        }
                    }
                    val quotePos = skipStringToken()
                    if (quotePos < 0) {
                        isComplete = false
                        flushOpen()
                        break
                    }
                    lastQuotePos = quotePos
                    lastStringEnd = pos
                    continue
                }
                lastStringEnd = -1
                while (pos < text.length && !isSpaceChar(text[pos]) && text[pos] !in ",{}[]\"") pos += 1
            }

            if (tailStart < 0 && depth == 0) {
                space()
                if (pos < text.length) {
                    isComplete = false
                    tailStart = pos
                }
            }
            closed = isComplete && depth == 0 && pos == text.length
            if (tailStart >= 0 && tailStart < text.length) {
                scanCorruptedTail(tailStart, strayKeys, keepsStrayValues, read)
            }
            return read
        }

        private fun scanCorruptedTail(
            tailStart: Int,
            keys: Set<String>,
            keepsValues: Boolean,
            read: Map<String, MutableList<Field>>,
        ) {
            var at = text.indexOf('"', tailStart)
            while (at >= 0) {
                if (isEscapedQuote(at, tailStart)) {
                    at = text.indexOf('"', at + 1)
                    continue
                }
                val head = Scanner(text.substring(at, minOf(text.length, at + MAX_KEY_CHARS)))
                val key = try {
                    head.string(strict = false, keep = true)
                } catch (malformed: Malformed) {
                    null
                }
                if (key != null && key in keys) {
                    val rest = Scanner(text, at + head.pos)
                    rest.space()
                    if (rest.pos == text.length) {
                        var back = at - 1
                        while (back >= 0 && isSpaceChar(text[back])) back -= 1
                        if (back < 0 || (text[back] != ':' && text[back] != '[')) {
                            read[key]?.add(Field(text.length, text.length))
                        }
                    } else if (text[rest.pos] !in ",]}") {
                        val isColon = rest.take(':')
                        rest.space()
                        val value = if (keepsValues && isColon) strayValue(rest.pos) else Field(rest.pos, rest.pos)
                        read[key]?.add(value)
                    }
                }
                at = text.indexOf('"', at + 1)
            }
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
