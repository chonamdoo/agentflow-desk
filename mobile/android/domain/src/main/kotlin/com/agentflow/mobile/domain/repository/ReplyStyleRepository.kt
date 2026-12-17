package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile

interface ReplyStyleRepository {
    suspend fun open(host: HostProfile): ReplyStyleSession?
}

interface ReplyStyleSession {
    val count: Int
    fun canSave(text: String): Boolean {
        val trimmed = text.trim()
        return count < 10 && trimmed.codePointCount(0, trimmed.length) in 1..1000 &&
            text.none { it.isISOControl() && it !in "\n\r\t" }
    }
    suspend fun save(text: String): ReplyStyleSession?
    suspend fun revoke(): ReplyStyleSession?
}
