package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.EnsureProjectPmResult
import com.agentflow.mobile.core.model.PmTeamContinueReceipt
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskAnswerReceipt
import com.agentflow.mobile.core.model.WorkTaskDetailSnapshot
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.WorkTaskListSnapshot

interface PmWorkTasksRepository {
    suspend fun ensureProjectPm(projectId: String): Result<EnsureProjectPmResult>

    suspend fun listWorkTasks(sessionId: String): Result<WorkTaskListSnapshot>

    suspend fun getWorkTask(
        sessionId: String,
        taskId: String,
    ): Result<WorkTaskDetailSnapshot>

    suspend fun pauseWorkTask(
        sessionId: String,
        taskId: String,
    ): Result<WorkTaskItem>

    suspend fun resumeWorkTask(
        sessionId: String,
        taskId: String,
    ): Result<WorkTaskItem>

    suspend fun answerWorkRequest(
        sessionId: String,
        requestId: String,
        answer: WorkTaskAnswer,
    ): Result<WorkTaskAnswerReceipt>

    suspend fun continuePmTeam(
        sessionId: String,
    ): Result<PmTeamContinueReceipt>
}
