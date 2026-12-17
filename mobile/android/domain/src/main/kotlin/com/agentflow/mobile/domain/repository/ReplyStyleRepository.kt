package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile

sealed interface ReplyStyleResult {
    data class Ready(val session: ReplyStyleSession) : ReplyStyleResult
    data object Denied : ReplyStyleResult
    data object Retry : ReplyStyleResult
    data object Rejected : ReplyStyleResult
}

interface ReplyStyleRepository {
    fun onInvalidation(block: () -> Unit): () -> Unit
    suspend fun open(host: HostProfile): ReplyStyleResult
}

interface ReplyStyleSession {
    val count: Int
    fun canSave(text: String): Boolean {
        val trimmed = text.trim()
        return count < 10 && trimmed.codePointCount(0, trimmed.length) in 1..1000 &&
            text.none { it.isISOControl() && it !in "\n\r\t" }
    }
    suspend fun save(text: String): ReplyStyleResult
    suspend fun revoke(): ReplyStyleResult
}
