package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.WorkTaskBoard

interface WorkTaskRepository {
    suspend fun load(host: HostProfile, sessionId: String): Result<WorkTaskBoard?>
    suspend fun resume(host: HostProfile, sessionId: String, taskId: String): Result<Unit>
}
