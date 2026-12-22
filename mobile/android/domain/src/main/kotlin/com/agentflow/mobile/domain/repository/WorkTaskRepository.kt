package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.WorkPlan
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskBoard
import com.agentflow.mobile.core.model.WorkTaskDetail

interface WorkTaskRepository {
    suspend fun load(host: HostProfile, sessionId: String): Result<WorkTaskBoard?>
    suspend fun resume(host: HostProfile, sessionId: String, taskId: String): Result<Unit>
    suspend fun detail(host: HostProfile, sessionId: String, taskId: String): Result<WorkTaskDetail>
    suspend fun answer(host: HostProfile, taskSessionId: String, requestId: String, answer: WorkTaskAnswer): Result<Unit>
    suspend fun plans(host: HostProfile, projectId: String): Result<List<WorkPlan>>
}
