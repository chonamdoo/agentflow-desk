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

private fun validPersonalText(text: String): Boolean {
    val trimmed = text.trim()
    return trimmed.codePointCount(0, trimmed.length) in 1..1000 &&
        text.none { it.isISOControl() && it !in "\n\r\t" }
}

interface ReplyStyleSession {
    val count: Int
    val access: Any
    fun canSave(text: String): Boolean = count < 10 && validPersonalText(text)
    suspend fun save(text: String, isCurrent: () -> Boolean): ReplyStyleResult
    suspend fun revoke(isCurrent: () -> Boolean): ReplyStyleResult
    fun canRequestDraft(input: String): Boolean = validPersonalText(input)
    suspend fun createDraft(
        key: String,
        input: String,
        isCurrent: () -> Boolean,
    ): PersonalDraftOutcome<PersonalDraftSource>
    suspend fun applyStyle(draft: PersonalDraftSource, isCurrent: () -> Boolean): PersonalDraftOutcome<StyledPersonalDraft>
    suspend fun checkExamples(): PersonalDraftOutcome<List<String>>
}
