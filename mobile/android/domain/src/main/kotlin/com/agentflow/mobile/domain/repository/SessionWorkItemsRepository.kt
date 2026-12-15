package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.CreateSessionWorkItemRequest
import com.agentflow.mobile.core.model.SessionWorkItemHistorySnapshot
import com.agentflow.mobile.core.model.SessionWorkItemsSnapshot
import com.agentflow.mobile.core.model.TransitionSessionWorkItemRequest

interface SessionWorkItemsRepository {
    suspend fun listWorkItems(sessionId: String): Result<SessionWorkItemsSnapshot>

    suspend fun createWorkItem(
        sessionId: String,
        request: CreateSessionWorkItemRequest,
    ): Result<SessionWorkItemsSnapshot>

    suspend fun transitionWorkItem(
        sessionId: String,
        itemId: String,
        request: TransitionSessionWorkItemRequest,
    ): Result<SessionWorkItemsSnapshot>

    suspend fun listHistory(
        sessionId: String,
        itemId: String? = null,
    ): Result<SessionWorkItemHistorySnapshot>
}
