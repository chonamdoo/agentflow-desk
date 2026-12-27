package com.agentflow.mobile.ui

import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** Display formatting only; no decisions are made from these values. */
object UiFormat {
    fun relativeAgo(nowMs: Long, thenMs: Long): String {
        if (thenMs <= 0L) return ""
        val minutes = ((nowMs - thenMs) / 60_000L).coerceAtLeast(0)
        return when {
            minutes < 1 -> "방금"
            minutes < 60 -> "${minutes}분 전"
            minutes < 60 * 24 -> "${minutes / 60}시간 전"
            else -> "${minutes / (60 * 24)}일 전"
        }
    }

    fun waitedLabel(nowMs: Long, sinceMs: Long): String =
        "${((nowMs - sinceMs) / 60_000L).coerceAtLeast(0)}분 대기"

    fun expiresLabel(nowMs: Long, expiresAtMs: Long): String {
        val minutes = (expiresAtMs - nowMs) / 60_000L
        return when {
            expiresAtMs <= 0L -> "만료 시각 없음"
            minutes < 0 -> "만료됨"
            minutes < 60 -> "${minutes}분 뒤 만료"
            else -> "${minutes / 60}시간 뒤 만료"
        }
    }

    fun usd(value: Double): String = String.format(Locale.US, "$%,.2f", value)

    fun bytes(value: Long): String {
        val safe = value.coerceAtLeast(0L)
        return when {
            safe < 1024L -> "$safe B"
            safe < 1024L * 1024L -> String.format(Locale.US, "%.1f KB", safe / 1024.0)
            else -> String.format(Locale.US, "%.1f MB", safe / (1024.0 * 1024.0))
        }
    }

    fun clock(epochMs: Long, zone: ZoneId = ZoneId.systemDefault()): String =
        DateTimeFormatter.ofPattern("HH:mm", Locale.KOREA).format(Instant.ofEpochMilli(epochMs).atZone(zone))

    fun lastSeenLabel(nowMs: Long, epochMs: Long, zone: ZoneId = ZoneId.systemDefault()): String {
        val seen = Instant.ofEpochMilli(epochMs).atZone(zone)
        val isToday = seen.toLocalDate() == Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate()
        return DateTimeFormatter.ofPattern(if (isToday) "HH:mm" else "M월 d일 HH:mm", Locale.KOREA).format(seen)
    }

    fun resetsLabel(nowMs: Long, resetsAtMs: Long?): String {
        if (resetsAtMs == null) return "초기화 시각 미확인"
        if (resetsAtMs < nowMs) return "초기화 시각 지남"
        val remainingMin = (resetsAtMs - nowMs) / 60_000L
        val days = remainingMin / (24 * 60)
        val hours = remainingMin % (24 * 60) / 60
        return when {
            days > 0 && hours > 0 -> "${days}일 ${hours}시간 뒤 초기화"
            days > 0 -> "${days}일 뒤 초기화"
            hours > 0 -> "${hours}시간 ${remainingMin % 60}분 뒤 초기화"
            else -> "${remainingMin % 60}분 뒤 초기화"
        }
    }

    /** `m5-studio.tail8f2.ts.net` -> `tail8f2`; null when the host is not a MagicDNS name. */
    fun tailnetName(host: String): String? {
        val parts = host.substringBefore(":").split(".")
        return if (parts.size >= 4 && parts[parts.size - 2] == "ts") parts[parts.size - 3] else null
    }

    fun hostLabel(baseUrl: String, displayName: String = ""): String {
        val authority = baseUrl.trim().substringAfter("://", baseUrl.trim()).substringBefore("/").trim()
        if (authority.isEmpty()) return displayName.trim()
        val hostPart = if (authority.startsWith("[")) {
            authority.substringAfter("[").substringBefore("]")
        } else {
            authority.substringBefore(":")
        }
        val normalizedHost = hostPart.lowercase(Locale.ROOT)
        if (normalizedHost == "127.0.0.1" || normalizedHost == "10.0.2.2" || normalizedHost == "::1" || normalizedHost == "localhost") {
            return "로컬 Nara ($authority)"
        }
        if (isIpLiteral(hostPart)) {
            return authority
        }
        return hostPart.substringBefore(".").ifBlank { displayName.trim().ifBlank { authority } }
    }

    private fun isIpLiteral(host: String): Boolean {
        if (host.contains(":")) return true
        val octets = host.split(".")
        if (octets.size != 4) return false
        return octets.all { part ->
            val value = part.toIntOrNull()
            value != null && value in 0..255
        }
    }
}
