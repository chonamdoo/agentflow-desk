package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.api.ChannelPairingsResponseDto
import com.agentflow.mobile.core.network.api.PairedChannelDto
import com.agentflow.mobile.core.network.api.PendingChannelPairingDto
import com.agentflow.mobile.domain.repository.ChannelPairingItem
import com.agentflow.mobile.domain.repository.ChannelPairingsOverview
import java.time.Instant
import java.time.OffsetDateTime
import java.util.Locale

object ChannelPairingsMapper {
    private const val MAX_DISPLAY_LABEL_CODE_POINTS = 48
    private val whitespaceRegex = Regex("\\s+")
    private val uuidRegex = Regex("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
    private val hexHashRegex = Regex("^[0-9a-fA-F]{16,}$")
    private val confirmCodeRegex = Regex("^[A-HJ-NP-Z2-9]{8}$")
    private val splitCodeRegex = Regex("^[A-Z0-9]{4}-[A-Z0-9]{4}$")
    private val slackIdRegex = Regex("^[UWCDG][A-Z0-9]{7,}$")
    private val matrixIdRegex = Regex("^@[^:\\s]+:[^:\\s]+$")
    private val phoneOrNumericRegex = Regex("^\\+?\\d[\\d\\s\\-()]{4,}$")
    private val botTokenRegex = Regex("^\\d{6,}:[A-Za-z0-9_-]{16,}$")
    private val upperIdCodeRegex = Regex("^[A-Z0-9_-]{6,32}$")
    private val opaqueTokenAllowed = setOf('.', '_', '~', '+', '/', '=', '-')
    private val secretFragments = listOf(
        "cdc_",
        "cds_",
        "afp_",
        "pair_",
        "sk-",
        "sk_",
        "pk_",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xapp-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "glpat-",
        "eyj",
        "bearer ",
        "basic ",
        "token=",
        "secret=",
        "api_key=",
        "apikey=",
        "password=",
        "http://",
        "https://",
    )

    fun map(dto: ChannelPairingsResponseDto): ChannelPairingsOverview {
        val pendingKeys = HashSet<String>()
        val pendingItems = ArrayList<ChannelPairingItem>()

        dto.pending.forEach { entry ->
            if (!isPendingStatus(entry.status)) return@forEach
            val dedupKey = firstNonBlank(entry.pairingId, entry.id)
            if (dedupKey != null && !pendingKeys.add(dedupKey)) return@forEach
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
                if (!ch.isISOControl()) append(ch) else append(' ')
            }
        }
        val normalized = whitespaceRegex.replace(stripped, " ").trim()
        if (normalized.isEmpty()) return fallbackLabel

        val blocked = blockedRawIds.map { it.trim() }.filter { it.isNotEmpty() }
        if (blocked.any { raw ->
                normalized.equals(raw, ignoreCase = true) ||
                    (raw.length >= 6 && normalized.contains(raw, ignoreCase = true))
            }
        ) {
            return fallbackLabel
        }

        if (looksUnsafeText(normalized)) return fallbackLabel
        return truncateCodePoints(normalized, MAX_DISPLAY_LABEL_CODE_POINTS)
    }

    private fun looksUnsafeText(text: String): Boolean {
        val lower = text.lowercase(Locale.ROOT)
        if (secretFragments.any { lower.contains(it) }) return true
        if (phoneOrNumericRegex.matches(text)) return true
        if (uuidRegex.matches(text) || hexHashRegex.matches(text)) return true
        if (confirmCodeRegex.matches(text) || splitCodeRegex.matches(text)) return true
        if (slackIdRegex.matches(text) || matrixIdRegex.matches(text) || botTokenRegex.matches(text)) return true

        val tokens = text.split(' ')
        for (rawToken in tokens) {
            val token = rawToken.trim('(', ')', '[', ']', '{', '}', ',', ';', ':', '"', '\'')
            if (token.isEmpty()) continue
            if (uuidRegex.matches(token) || hexHashRegex.matches(token)) return true
            if (confirmCodeRegex.matches(token) || splitCodeRegex.matches(token)) return true
            if (slackIdRegex.matches(token) || matrixIdRegex.matches(token) || botTokenRegex.matches(token)) return true
            if (phoneOrNumericRegex.matches(token)) return true
            if (upperIdCodeRegex.matches(token) && token.any(Char::isDigit) && token.any(Char::isLetter)) return true
            if (token.length >= 24 &&
                token.all { it.isLetterOrDigit() || it in opaqueTokenAllowed } &&
                token.any(Char::isDigit) &&
                token.any(Char::isLetter)
            ) {
                return true
            }
        }
        return false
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

    private fun firstNonBlank(vararg values: String?): String? =
        values.firstNotNullOfOrNull { it?.trim()?.takeIf(String::isNotEmpty) }
}
