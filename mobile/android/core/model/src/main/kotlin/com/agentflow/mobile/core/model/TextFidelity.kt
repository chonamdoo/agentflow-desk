package com.agentflow.mobile.core.model

/**
 * Unicode codepoint and UTF-8 boundary-safe text truncation helpers plus
 * indentation-preserving transcript utilities.
 */
object TextFidelity {
    fun truncateCodepoints(text: String, maxCodePoints: Int, ellipsis: String = ""): String {
        if (maxCodePoints <= 0) return ""
        val total = text.codePointCount(0, text.length)
        if (total <= maxCodePoints) return text
        val endIndex = text.offsetByCodePoints(0, maxCodePoints)
        return text.substring(0, endIndex) + ellipsis
    }

    fun truncateUtf8Bytes(text: String, maxBytes: Int, ellipsis: String = ""): String {
        if (maxBytes <= 0 || text.isEmpty()) return ""
        var usedBytes = 0
        var index = 0
        while (index < text.length) {
            val codePoint = Character.codePointAt(text, index)
            val charBytes = utf8ByteLength(codePoint)
            if (usedBytes + charBytes > maxBytes) {
                return text.substring(0, index) + ellipsis
            }
            usedBytes += charBytes
            index += Character.charCount(codePoint)
        }
        return text
    }

    fun preserveTranscriptBlock(raw: String): String = raw.replace("\r\n", "\n")

    private fun utf8ByteLength(codePoint: Int): Int = when {
        codePoint <= 0x7F -> 1
        codePoint <= 0x7FF -> 2
        codePoint <= 0xFFFF -> 3
        else -> 4
    }
}
