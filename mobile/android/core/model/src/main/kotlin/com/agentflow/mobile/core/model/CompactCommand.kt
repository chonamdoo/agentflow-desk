package com.agentflow.mobile.core.model

object CompactCommand {
    const val TOKEN = "/compact"
    const val FOCUS_MAX_BYTES = 512
    const val READ_ONLY_REFUSAL = "보기만 권한에서는 압축할 수 없어요."
    const val LINKED_TARGET_REFUSAL = "압축하기 전에 대상이나 인용 연결을 해제해 주세요."
    const val ATTACHMENT_REFUSAL = "문맥 압축에는 파일을 첨부할 수 없어요."
    const val UNSUPPORTED_REFUSAL = "이 프로바이더는 수동 문맥 압축을 지원하지 않아요."
    const val FOCUS_TOO_LONG_REFUSAL = "압축 초점은 ${FOCUS_MAX_BYTES}바이트 이하여야 해요."
    const val PENDING_NOTICE = "문맥 압축을 요청하는 중이에요."
    const val REQUESTED_NOTICE = "문맥 압축을 요청했어요."
    const val FAILED_NOTICE = "문맥을 압축하지 못했어요."

    fun focusOf(draft: String): String? {
        val text = draft.trim { isWireSpace(it.code) }
        val token = text.takeWhile { !isWireSpace(it.code) }
        if (!token.equals(TOKEN, ignoreCase = true)) return null
        return sanitizeFocus(text.substring(token.length))
    }

    fun sanitizeFocus(raw: String): String {
        val collapsed = StringBuilder(raw.length)
        var pendingSpace = false
        var index = 0
        while (index < raw.length) {
            val codePoint = Character.codePointAt(raw, index)
            index += Character.charCount(codePoint)
            val lineSeparator = codePoint == 0x2028 || codePoint == 0x2029
            val space = isWireSpace(codePoint)
            val control = Character.isISOControl(codePoint)
            if (!lineSeparator && ((control && !space) || isInvisibleControl(codePoint))) continue
            if (space || control) {
                pendingSpace = collapsed.isNotEmpty()
                continue
            }
            if (pendingSpace) {
                collapsed.append(' ')
                pendingSpace = false
            }
            collapsed.appendCodePoint(codePoint)
        }
        return collapsed.toString()
    }

    private fun isWireSpace(codePoint: Int): Boolean =
        codePoint in 0x09..0x0D || codePoint == 0x20 || codePoint == 0x85 || codePoint == 0xA0 ||
            codePoint == 0x1680 || codePoint in 0x2000..0x200A || codePoint == 0x2028 || codePoint == 0x2029 ||
            codePoint == 0x202F || codePoint == 0x205F || codePoint == 0x3000

    private fun isInvisibleControl(codePoint: Int): Boolean =
        codePoint == 0x061C || codePoint in 0x200B..0x200F || codePoint in 0x2028..0x202E ||
            codePoint == 0x2060 || codePoint in 0x2066..0x2069 || codePoint == 0xFEFF || codePoint in 0xE0000..0xE007F

    fun refusal(
        focus: String,
        writable: Boolean,
        hasAttachments: Boolean,
        hasLinkedTarget: Boolean,
        provider: String?,
        providers: ProviderDirectory,
    ): String? {
        val entry = providers.entry(providers.idOf(provider)?.wire)
        return when {
            !writable -> READ_ONLY_REFUSAL
            hasLinkedTarget -> LINKED_TARGET_REFUSAL
            hasAttachments -> ATTACHMENT_REFUSAL
            entry?.supportsCompact == false -> UNSUPPORTED_REFUSAL
            focus.toByteArray(Charsets.UTF_8).size > FOCUS_MAX_BYTES -> FOCUS_TOO_LONG_REFUSAL
            else -> null
        }
    }
}
