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
        val text = draft.trim()
        val token = text.takeWhile { !it.isWhitespace() }
        if (!token.equals(TOKEN, ignoreCase = true)) return null
        return text.substring(token.length).trim()
    }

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
