package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile

interface QueuedTurnRepository {
    suspend fun sendNow(host: HostProfile, sessionId: String, queueId: String): Result<Unit>
    suspend fun delete(host: HostProfile, sessionId: String, queueId: String): Result<Unit>
}
