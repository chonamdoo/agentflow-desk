package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.api.ChannelPairingsResponseDto
import com.agentflow.mobile.core.network.api.PairedChannelDto
import com.agentflow.mobile.core.network.api.PendingChannelPairingDto
import com.agentflow.mobile.domain.repository.ChannelPairingItem
import com.agentflow.mobile.domain.repository.ChannelPairingsOverview
import java.text.Normalizer
import java.time.Instant
import java.time.OffsetDateTime
import java.util.Locale

object ChannelPairingsMapper {
    private const val MAX_DISPLAY_LABEL_CODE_POINTS = 48
    private const val CONFIRM_CODE_SYMBOL_CLASS = "[A-HJ-NP-Z2-9]"
    private const val PHONE_PUNCT_CHARS = "\\-\\u2010-\\u2015\\u2212\\uFF0D\\u00B7\\u318D\\u30FB."
    private const val SENSITIVE_CONTEXT_LOOKBACK_CHARS = 16
    private val whitespaceRegex = Regex("[\\s\\p{Z}]+")
    private val asciiAlnumRunRegex = Regex("[A-Za-z0-9]+")
    private val digitRunRegex = Regex("\\d+")
    private val confirmCodeGrammarRegex = Regex("^$CONFIRM_CODE_SYMBOL_CLASS{8}$")
    private val embeddedUuidRegex = Regex(
        "(?<![A-Za-z0-9])[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}(?![A-Za-z0-9])",
    )
    private val embeddedHexHashRegex = Regex("(?<![A-Za-z0-9])[0-9a-fA-F]{16,}(?![A-Za-z0-9])")
    private val embeddedConfirmCodeRegex = Regex("(?<![A-Za-z0-9])$CONFIRM_CODE_SYMBOL_CLASS{8}(?![A-Za-z0-9])")
    private val embeddedSlackIdRegex = Regex("(?<![A-Za-z0-9])[UWCDG][A-Z0-9]{7,}(?![A-Za-z0-9])")
    private val embeddedMatrixIdRegex = Regex(
        "(?<![A-Za-z0-9._-])@[A-Za-z0-9._=+/-]+:[A-Za-z0-9][A-Za-z0-9.-]{2,}(?::\\d+)?(?![A-Za-z0-9.-])",
    )
    private val embeddedBotTokenRegex = Regex("(?<![A-Za-z0-9])\\d{6,}:[A-Za-z0-9_-]{16,}(?![A-Za-z0-9_-])")
    private val embeddedContiguousNumericRegex = Regex(
        "(?<![A-Za-z0-9])(?:\\+?\\d{8,}(?![A-Za-z0-9])|\\+?\\d{6,}(?![\\p{L}\\p{N}]))",
    )
    private val embeddedPunctuatedNumericRegex = Regex(
        "(?<![A-Za-z0-9])(?:\\+\\d{1,3}[ \\t$PHONE_PUNCT_CHARS]*)?(?:\\(\\d{2,4}\\)[ \\t$PHONE_PUNCT_CHARS]*)?\\d{2,5}(?:[ \\t]*[$PHONE_PUNCT_CHARS][ \\t]*\\d{2,5}){1,3}(?![A-Za-z0-9])",
    )
    private val embeddedSpacedPhoneRegex = Regex(
        "(?<![A-Za-z0-9])(?:(?:\\+\\d{1,3}(?:[ \\t]+\\(\\d{2,4}\\))?|\\(\\d{2,4}\\))(?:[ \\t]+\\d{2,4}){1,3}|\\d{2,4}(?:[ \\t]+\\d{2,4}){2,3})(?![\\p{L}\\p{N}])",
    )
    private val embeddedUpperIdCodeRegex = Regex("(?<![A-Za-z0-9])[A-Z0-9][A-Z0-9_-]{4,30}[A-Z0-9](?![A-Za-z0-9])")
    private val embeddedOpaqueTokenRegex = Regex(
        "(?<![A-Za-z0-9._~+/=-])[A-Za-z0-9._~+/=-]{24,}(?![A-Za-z0-9._~+/=-])",
    )
    private val secretPrefixRegex = Regex(
        "(?<![A-Za-z0-9_])(?:(?:cdc|cds|afp|pair|gh[pousr])_[A-Za-z0-9_-]+|(?:xox[bpoa]|xapp|glpat)-[A-Za-z0-9_-]+|(?:sk-|sk_|pk_)[A-Za-z0-9_-]{3,})",
        RegexOption.IGNORE_CASE,
    )
    private val jwtRegex = Regex("(?<![A-Za-z0-9_])eyJ[A-Za-z0-9_-]{6,}(?:\\.[A-Za-z0-9_-]+)*")
    private val lowerJwtRegex = Regex(
        "(?<![A-Za-z0-9_])eyj[a-z0-9_-]{8,}\\.[a-z0-9_-]{8,}",
        RegexOption.IGNORE_CASE,
    )
    private val bearerAuthRegex = Regex(
        "(?<![A-Za-z0-9_])bearer(?:[ \\t]*[:=][ \\t]*|[ \\t]+)[A-Za-z0-9._~+/=-]{4,}",
        RegexOption.IGNORE_CASE,
    )
    private val basicAuthRegex = Regex(
        "(?<![A-Za-z0-9_])(authorization[ \\t]*[:=]?[ \\t]+)?basic(?:[ \\t]*[:=][ \\t]*|[ \\t]+)([A-Za-z0-9._~+/=:-]{4,})",
        RegexOption.IGNORE_CASE,
    )
    private val secretKeyValueRegex = Regex(
        "(?<![A-Za-z0-9])(?:[a-z]+_)?(?:token|secret|api_key|apikey|password)(?:[ \\t]*=|[ \\t]*:[ \\t]*[A-Za-z0-9._~+/=-]{4,})",
        RegexOption.IGNORE_CASE,
    )
    private val urlSchemeRegex = Regex("(?<![A-Za-z0-9])https?://", RegexOption.IGNORE_CASE)
    private val explicitConfirmCodeContextRegex = Regex(
        "(?:(?:확인|인증|페어링|보안)[ \\t_\\-]*(?:코드|번호)|(?<![A-Za-z0-9])(?:confirm(?:ation)?|verif(?:y|ication)|pairing|security|auth(?:entication)?|one[ \\t_\\-]*time)[ \\t_\\-]*(?:code|pin|passcode)(?![A-Za-z0-9]))",
        RegexOption.IGNORE_CASE,
    )
    private val sensitiveCodeContextRegex = Regex(
        "(?:코드|번호|인증|확인|페어링|보안|토큰|비밀|키|(?<![A-Za-z0-9])(?:code|pin|otp|passcode|token|secret|key|confirm(?:ation)?|verif(?:y|ication)?|pairing|auth)(?![A-Za-z0-9]))",
        RegexOption.IGNORE_CASE,
    )

    fun map(dto: ChannelPairingsResponseDto): ChannelPairingsOverview {
        val pendingKeys = HashSet<String>()
        val pendingItems = ArrayList<ChannelPairingItem>()

        dto.pending.forEach { entry ->
            if (!isPendingStatus(entry.status)) return@forEach
            val keys = listOf(entry.pairingId, entry.id)
                .map { it.trim() }
                .filter { it.isNotEmpty() }
                .distinct()
            if (keys.any { it in pendingKeys }) return@forEach
            pendingKeys.addAll(keys)
            pendingItems += mapPending(entry)
        }

        val connectedKeys = HashSet<String>()
        val connectedItems = ArrayList<ChannelPairingItem>()

        dto.pairings.forEach { entry ->
            if (!entry.revokedAt.isNullOrBlank()) return@forEach
            val normalizedStatus = entry.status?.trim()?.lowercase(Locale.ROOT).orEmpty()
            if (normalizedStatus in setOf("revoked", "rejected", "expired")) return@forEach
            if (normalizedStatus == "pending") {
                val dedupKey = entry.id.trim().takeIf { it.isNotEmpty() }
                if (dedupKey != null && !pendingKeys.add(dedupKey)) return@forEach
                pendingItems += mapPaired(entry, pending = true)
                return@forEach
            }
            val dedupKey = entry.id.trim().takeIf { it.isNotEmpty() }
            if (dedupKey != null && !connectedKeys.add(dedupKey)) return@forEach
            connectedItems += mapPaired(entry, pending = false)
        }

        return ChannelPairingsOverview(
            pending = pendingItems,
            connected = connectedItems,
        )
    }

    private fun mapPending(entry: PendingChannelPairingDto): ChannelPairingItem {
        val providerLabel = mapProviderLabel(entry.provider)
        val fallbackLabel = "$providerLabel 페어링 요청"
        val blocked = listOf(entry.id, entry.pairingId, entry.senderId)
        return ChannelPairingItem(
            providerLabel = providerLabel,
            displayLabel = sanitizeDisplayName(entry.displayName, blocked, fallbackLabel),
            scopeLabels = mapScopes(entry.requestedScopes),
            projectScopeLabel = mapAllowedProjects(entry.allowedProjects),
            expiresAtEpochMs = parseTimestampMs(entry.expiresAt),
            isOwner = false,
        )
    }

    private fun mapPaired(entry: PairedChannelDto, pending: Boolean): ChannelPairingItem {
        val providerLabel = mapProviderLabel(entry.provider)
        val fallbackLabel = if (pending) "$providerLabel 페어링 요청" else "$providerLabel 연결"
        val blocked = listOf(entry.id, entry.senderId)
        return ChannelPairingItem(
            providerLabel = providerLabel,
            displayLabel = sanitizeDisplayName(entry.displayName, blocked, fallbackLabel),
            scopeLabels = mapScopes(entry.scopes),
            projectScopeLabel = mapAllowedProjects(entry.allowedProjects),
            expiresAtEpochMs = parseTimestampMs(entry.expiresAt),
            isOwner = !pending && entry.isOwner,
        )
    }

    internal fun mapProviderLabel(raw: String?): String = when (raw?.trim()?.lowercase(Locale.ROOT).orEmpty()) {
        "telegram" -> "Telegram"
        "slack" -> "Slack"
        "discord" -> "Discord"
        "whatsapp" -> "WhatsApp"
        "matrix" -> "Matrix"
        "webhook" -> "Webhook"
        else -> "외부 채널"
    }

    internal fun mapScopes(rawScopes: List<String>): List<String> = rawScopes
        .mapNotNull { raw ->
            val normalized = raw.trim().lowercase(Locale.ROOT)
            if (normalized.isEmpty()) return@mapNotNull null
            when (normalized) {
                "board:read" -> "보드 조회"
                "request:start" -> "작업 요청"
                "action:approve" -> "승인 처리"
                "run:abort" -> "실행 중단"
                else -> "추가 권한"
            }
        }
        .distinct()

    internal fun mapAllowedProjects(allowedProjects: List<String>?): String {
        val count = allowedProjects.orEmpty()
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .distinct()
            .size
        return if (count == 0) "모든 프로젝트" else "허용 프로젝트 ${count}개"
    }

    internal fun sanitizeDisplayName(
        rawDisplayName: String?,
        blockedRawIds: List<String>,
        fallbackLabel: String,
    ): String {
        if (rawDisplayName.isNullOrBlank()) return fallbackLabel
        val stripped = buildString(rawDisplayName.length) {
            rawDisplayName.forEach { ch ->
                when {
                    ch.isISOControl() || ch.isWhitespace() || ch.category == CharCategory.SPACE_SEPARATOR -> append(' ')
                    isUnsafeInvisibleChar(ch) -> Unit
                    else -> append(ch)
                }
            }
        }
        val normalized = whitespaceRegex.replace(stripped, " ").trim()
        if (normalized.isEmpty()) return fallbackLabel

        val detectionText = normalizeForDetection(normalized)
        if (detectionText.isEmpty()) return fallbackLabel

        val blocked = blockedRawIds
            .map { normalizeForDetection(it) }
            .filter { it.isNotEmpty() }
        if (blocked.any { raw ->
                detectionText.equals(raw, ignoreCase = true) ||
                    (raw.length >= 6 && detectionText.contains(raw, ignoreCase = true))
            }
        ) {
            return fallbackLabel
        }

        if (looksUnsafeText(normalized) || (detectionText != normalized && looksUnsafeText(detectionText))) {
            return fallbackLabel
        }
        return truncateCodePoints(normalized, MAX_DISPLAY_LABEL_CODE_POINTS)
    }

    private fun looksUnsafeText(text: String): Boolean {
        if (explicitConfirmCodeContextRegex.containsMatchIn(text)) return true
        if (secretPrefixRegex.containsMatchIn(text)) return true
        if (jwtRegex.containsMatchIn(text) || lowerJwtRegex.containsMatchIn(text)) return true
        if (bearerAuthRegex.containsMatchIn(text) || hasBasicAuthCredential(text)) return true
        if (secretKeyValueRegex.containsMatchIn(text) || urlSchemeRegex.containsMatchIn(text)) return true
        if (embeddedUuidRegex.containsMatchIn(text) || embeddedHexHashRegex.containsMatchIn(text)) return true
        if (embeddedConfirmCodeRegex.containsMatchIn(text)) return true
        if (embeddedSlackIdRegex.containsMatchIn(text) || embeddedMatrixIdRegex.containsMatchIn(text)) return true
        if (embeddedBotTokenRegex.containsMatchIn(text)) return true
        if (hasPhoneOrNumericSecret(text)) return true
        if (embeddedUpperIdCodeRegex.findAll(text).any { hasDigit(it.value) && hasLetter(it.value) }) return true
        if (embeddedOpaqueTokenRegex.findAll(text).any { hasDigit(it.value) && hasLetter(it.value) }) return true
        if (hasEmbeddedSplitConfirmCode(text)) return true
        return false
    }

    private fun hasPhoneOrNumericSecret(text: String): Boolean {
        if (embeddedContiguousNumericRegex.containsMatchIn(text)) return true
        if (embeddedPunctuatedNumericRegex.findAll(text).any { match ->
                val digitCount = match.value.count { it in '0'..'9' }
                if (digitCount < 6) return@any false
                val afterChar = text.getOrNull(match.range.last + 1)
                if (afterChar != null && afterChar.isLetter()) {
                    val hasPhonePrefix = match.value.startsWith("+") || match.value.contains('(')
                    val groupCount = digitRunRegex.findAll(match.value).count()
                    digitCount >= 8 && (groupCount >= 3 || hasPhonePrefix)
                } else {
                    true
                }
            }
        ) {
            return true
        }
        return embeddedSpacedPhoneRegex.findAll(text).any { match ->
            val digitCount = match.value.count { it in '0'..'9' }
            val hasPhonePrefix = match.value.startsWith("+") || match.value.startsWith("(")
            (hasPhonePrefix && digitCount >= 7) || digitCount >= 9
        }
    }

    private fun hasBasicAuthCredential(text: String): Boolean =
        basicAuthRegex.findAll(text).any { match ->
            val hasAuthPrefix = match.groupValues[1].isNotEmpty()
            val value = match.groupValues[2]
            isLikelyBasicAuthCredential(value, hasAuthPrefix)
        }

    private fun isLikelyBasicAuthCredential(value: String, hasAuthPrefix: Boolean): Boolean {
        if (hasAuthPrefix) return true
        if (value.contains(':')) {
            val parts = value.split(':')
            if (parts.size >= 2 && parts[0].isNotEmpty() && parts[1].isNotEmpty()) return true
        }
        if (value.length < 8) return false
        if (!value.all { it in 'A'..'Z' || it in 'a'..'z' || it in '0'..'9' || it == '+' || it == '/' || it == '=' || it == '_' || it == '-' }) {
            return false
        }
        if (value.any { it in '0'..'9' || it == '+' || it == '/' || it == '=' }) return true
        val upperCount = value.count { it in 'A'..'Z' }
        val hasLower = value.any { it in 'a'..'z' }
        return (upperCount >= 3 && hasLower) || upperCount == value.length
    }

    private fun hasEmbeddedSplitConfirmCode(text: String): Boolean {
        val runs = asciiAlnumRunRegex.findAll(text).toList()
        if (runs.size < 2) return false

        for (start in 0 until runs.size - 1) {
            val firstRun = runs[start]
            if (firstRun.value.length >= 8) continue

            var totalLen = firstRun.value.length
            var end = start
            var hasPunctSep = false

            while (end + 1 < runs.size && totalLen < 8) {
                val nextRun = runs[end + 1]
                val sep = text.substring(runs[end].range.last + 1, nextRun.range.first)
                if (!isCodeSplitSeparator(sep)) break
                if (sep.any { !it.isWhitespace() }) hasPunctSep = true
                totalLen += nextRun.value.length
                end++
            }

            if (totalLen != 8 || end == start) continue

            val groupRuns = runs.subList(start, end + 1)
            val joined = buildString(8) {
                groupRuns.forEach { append(it.value) }
            }
            val upperJoined = joined.uppercase(Locale.ROOT)
            if (!confirmCodeGrammarRegex.matches(upperJoined)) continue

            val allUpper = groupRuns.all { isUpperAlnum(it.value) }
            val allLower = groupRuns.all { isLowerAlnum(it.value) }
            if (!allUpper && !allLower) continue

            val uniformShape = groupRuns.all { it.value.length == firstRun.value.length }
            val sensitiveContext = hasSensitiveCodeContext(text, firstRun.range.first)

            if (allUpper) {
                if (sensitiveContext) return true
                if (uniformShape) {
                    if (hasDigit(joined) || groupRuns.size >= 4) return true
                    if (hasPunctSep && isStandaloneCodeSpan(text, runs, start, end)) return true
                }
            } else {
                if (sensitiveContext && hasDigit(joined)) return true
                if (uniformShape && hasPunctSep && groupRuns.all { hasLetter(it.value) && hasDigit(it.value) }) {
                    return true
                }
            }
        }

        return false
    }

    private fun isCodeSplitSeparator(sep: String): Boolean {
        if (sep.isEmpty() || sep.length > 5) return false
        var nonSpaceCount = 0
        for (ch in sep) {
            if (ch.isLetterOrDigit()) return false
            if (!ch.isWhitespace()) {
                nonSpaceCount++
                if (nonSpaceCount > 3) return false
            }
        }
        return true
    }

    private fun isStandaloneCodeSpan(text: String, runs: List<MatchResult>, start: Int, end: Int): Boolean {
        if (start > 0) {
            val prevSep = text.substring(runs[start - 1].range.last + 1, runs[start].range.first)
            if (isCodeSplitSeparator(prevSep) && prevSep.any { !it.isWhitespace() }) return false
        }
        if (end + 1 < runs.size) {
            val nextSep = text.substring(runs[end].range.last + 1, runs[end + 1].range.first)
            if (isCodeSplitSeparator(nextSep) && nextSep.any { !it.isWhitespace() }) return false
        }
        return true
    }

    private fun hasSensitiveCodeContext(text: String, beforeIndex: Int): Boolean {
        if (beforeIndex <= 0) return false
        val minEnd = beforeIndex - SENSITIVE_CONTEXT_LOOKBACK_CHARS
        return sensitiveCodeContextRegex.findAll(text).any { match ->
            match.range.last < beforeIndex && match.range.last >= minEnd
        }
    }

    private fun isUpperAlnum(value: String): Boolean = value.all { it in 'A'..'Z' || it in '0'..'9' }

    private fun isLowerAlnum(value: String): Boolean = value.all { it in 'a'..'z' || it in '0'..'9' }

    private fun hasDigit(value: String): Boolean = value.any { it in '0'..'9' }

    private fun hasLetter(value: String): Boolean = value.any { it in 'A'..'Z' || it in 'a'..'z' }

    private fun isUnsafeInvisibleChar(ch: Char): Boolean =
        ch in '\u200B'..'\u200C' ||
            ch in '\u200E'..'\u200F' ||
            ch in '\u202A'..'\u202E' ||
            ch in '\u2060'..'\u2069' ||
            ch == '\uFEFF' ||
            ch == '\u00AD'

    private fun normalizeForDetection(text: String): String {
        val nfkc = Normalizer.normalize(text, Normalizer.Form.NFKC)
        val cleaned = buildString(nfkc.length) {
            nfkc.forEach { ch ->
                when {
                    ch.isISOControl() || ch.isWhitespace() || ch.category == CharCategory.SPACE_SEPARATOR -> append(' ')
                    ch.category == CharCategory.FORMAT -> Unit
                    else -> append(ch)
                }
            }
        }
        return whitespaceRegex.replace(cleaned, " ").trim()
    }

    private fun truncateCodePoints(text: String, maxCodePoints: Int): String {
        val count = text.codePointCount(0, text.length)
        if (count <= maxCodePoints) return text
        val endIndex = text.offsetByCodePoints(0, maxCodePoints)
        return text.substring(0, endIndex).trimEnd() + "…"
    }

    private fun parseTimestampMs(raw: String?): Long? {
        val trimmed = raw?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        return runCatching { Instant.parse(trimmed).toEpochMilli() }
            .recoverCatching { OffsetDateTime.parse(trimmed).toInstant().toEpochMilli() }
            .getOrNull()
    }

    private fun isPendingStatus(raw: String): Boolean {
        val normalized = raw.trim().lowercase(Locale.ROOT)
        return normalized.isEmpty() || normalized == "pending"
    }
}
