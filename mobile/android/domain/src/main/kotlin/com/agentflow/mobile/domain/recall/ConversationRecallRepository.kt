package com.agentflow.mobile.domain.recall

import com.agentflow.mobile.core.model.ApproveRecallMemoryInput
import com.agentflow.mobile.core.model.ApproveRecallMemoryResult
import com.agentflow.mobile.core.model.ConversationRecallCapabilities
import com.agentflow.mobile.core.model.ConversationRecallContract
import com.agentflow.mobile.core.model.OwnerItemSource
import com.agentflow.mobile.core.model.OwnerTranscriptSearchResponse
import com.agentflow.mobile.core.model.RecallAuditListResponse
import com.agentflow.mobile.core.model.RecallMemory
import com.agentflow.mobile.core.model.RecallMemoryListResponse
import com.agentflow.mobile.core.model.RevokeRecallMemoryResult

interface ConversationRecallRepository {
    suspend fun loadCapabilities(): Result<ConversationRecallCapabilities>

    suspend fun searchOwnerTranscripts(
        query: String,
        projectId: String? = null,
        sessionId: String? = null,
        role: String? = null,
        includeArchived: Boolean = true,
        limit: Int = ConversationRecallContract.DEFAULT_SEARCH_LIMIT,
        cursor: String? = null,
    ): Result<OwnerTranscriptSearchResponse>

    suspend fun fetchItemSource(
        sessionId: String,
        itemId: String,
    ): Result<OwnerItemSource>

    suspend fun listMemories(
        projectId: String? = null,
        excludeMemoryIds: List<String> = emptyList(),
    ): Result<RecallMemoryListResponse>

    suspend fun getMemory(memoryId: String): Result<RecallMemory>

    suspend fun approveMemory(
        input: ApproveRecallMemoryInput,
    ): Result<ApproveRecallMemoryResult>

    suspend fun revokeMemory(memoryId: String): Result<RevokeRecallMemoryResult>

    suspend fun listAudit(
        limit: Int = ConversationRecallContract.DEFAULT_AUDIT_LIMIT,
    ): Result<RecallAuditListResponse>
}
