package com.agentflow.mobile.core.model

import java.net.URI
import java.nio.charset.StandardCharsets
import java.security.MessageDigest

/**
 * Six-character comparison code the desktop and the phone both derive from the same QR facts.
 * Formula `af-pair-sas-v1`: SHA-256 of `af-pair-sas-v1|code|host|env|scope`, first three bytes as `ABC — DEF`.
 */
object PairingSas {
    const val READONLY_SCOPE = "mobile:readonly"
    const val STANDARD_SCOPE = "mobile:standard"
    private const val PREIMAGE_TAG = "af-pair-sas-v1"
    private const val GROUP_SEPARATOR = " \u2014 "

    fun verificationCode(code: String, host: String, environmentId: String?, scope: String?): String? {
        val trimmedCode = code.trim()
        if (trimmedCode.isEmpty()) return null
        val normalizedHost = normalizeHost(host) ?: return null
        val preimage = listOf(
            PREIMAGE_TAG,
            trimmedCode,
            normalizedHost,
            environmentId?.trim().orEmpty(),
            normalizeScope(scope),
        ).joinToString("|")
        val digest = MessageDigest.getInstance("SHA-256").digest(preimage.toByteArray(StandardCharsets.UTF_8))
        val hex = digest.take(3).joinToString("") { byte -> "%02X".format(byte.toInt() and 0xFF) }
        return hex.substring(0, 3) + GROUP_SEPARATOR + hex.substring(3, 6)
    }

    fun normalizeScope(scope: String?): String = if (scope == READONLY_SCOPE) READONLY_SCOPE else STANDARD_SCOPE

    fun normalizeHost(rawHost: String): String? {
        val trimmed = rawHost.trim().trimEnd('/')
        if (trimmed.isEmpty()) return null
        val uri = runCatching { URI(trimmed) }.getOrNull() ?: return null
        val scheme = uri.scheme?.lowercase() ?: return null
        val host = uri.host?.lowercase()?.trimEnd('.') ?: return null
        val isDefaultPort = uri.port == -1 ||
            (scheme == "https" && uri.port == 443) ||
            (scheme == "http" && uri.port == 80)
        val portPart = if (isDefaultPort) "" else ":${uri.port}"
        return "$scheme://$host$portPart"
    }
}
