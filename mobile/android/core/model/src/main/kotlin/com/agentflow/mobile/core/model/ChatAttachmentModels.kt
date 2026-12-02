package com.agentflow.mobile.core.model

data class ChatAttachmentDraft(
    val id: String,
    val name: String,
    val mimeType: String,
    val dataBase64: String,
    val sizeBytes: Long,
) {
    val isImage: Boolean
        get() = mimeType.startsWith("image/", ignoreCase = true)

    companion object {
        const val MAX_ATTACHMENTS = 4
        const val MAX_SINGLE_BYTES = 8L * 1024L * 1024L
        const val MAX_TOTAL_BYTES = 12L * 1024L * 1024L
    }
}
