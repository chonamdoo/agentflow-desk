package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.ResumeRecoveryResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Tag

@Serializable
data class WorkTaskChildrenCountsDto(
    val running: Int = 0,
    val waiting: Int = 0,
    val blocked: Int = 0,
    val done: Int = 0,
    val failed: Int = 0,
    val cancelled: Int = 0,
    val unconfirmed: Int = 0,
)

@Serializable
data class WorkTaskTeamSummaryDto(
    val state: String = "",
    val stopReason: String? = null,
    val usedTokens: Long = 0L,
    val limitTokens: Long = 0L,
    val usageComplete: Boolean = false,
)

@Serializable
data class WorkTaskChildItemDto(
    val id: String = "",
    val parentId: String? = null,
    val title: String = "",
    val role: String? = null,
    val model: String? = null,
    val status: String = "",
    val waiting: String? = null,
    val unconfirmed: Boolean = false,
    val summary: String? = null,
    val totalTokens: Long? = null,
    val startedAt: String? = null,
    val endedAt: String? = null,
)

@Serializable
data class WorkTaskPmSummaryDto(
    val answerCount: Int = 0,
    val latestAnswerAt: String? = null,
    val children: WorkTaskChildrenCountsDto? = null,
    val team: WorkTaskTeamSummaryDto? = null,
    val unobserved: List<String> = emptyList(),
)

@Serializable
data class WorkTaskWaitingForDto(
    val ref: String = "",
    val title: String = "",
)

@Serializable
data class WorkTaskTodoDto(
    val done: Int = 0,
    val total: Int = 0,
)

@Serializable
data class WorkTaskRequestOptionDto(
    val id: String = "",
    val title: String = "",
)

@Serializable
data class WorkTaskRequestSummaryDto(
    val id: String = "",
    val type: String = "",
    val sessionId: String? = null,
    val title: String = "",
    val options: List<WorkTaskRequestOptionDto> = emptyList(),
    val createdAt: String? = null,
)

@Serializable
data class WorkTaskRequestDetailDto(
    val id: String = "",
    val type: String = "",
    val sessionId: String? = null,
    val title: String = "",
    val options: List<WorkTaskRequestOptionDto> = emptyList(),
    val createdAt: String? = null,
    val content: JsonElement? = null,
)

@Serializable
data class WorkTaskSelectedChoiceDto(
    val id: String = "",
    val title: String = "",
)

@Serializable
data class WorkTaskResultDto(
    val type: String = "",
    val title: String = "",
    val content: JsonElement? = null,
    val choice: WorkTaskSelectedChoiceDto? = null,
)

@Serializable
data class WorkTaskAttemptDto(
    val attempt: Int = 0,
    val sessionId: String? = null,
    val status: String = "",
    val reason: String? = null,
    val startedAt: String? = null,
    val endedAt: String? = null,
    val skillEvidence: JsonElement? = null,
)

@Serializable
data class WorkTaskItemDto(
    val id: String = "",
    val ref: String = "",
    val batchId: String = "",
    val kind: String = "",
    val title: String = "",
    val status: String = "",
    val reason: String? = null,
    val activity: String? = null,
    val completion: String = "checks",
    val waitingFor: List<WorkTaskWaitingForDto> = emptyList(),
    val todo: WorkTaskTodoDto? = null,
    val provider: String = "",
    val model: String? = null,
    val effort: String? = null,
    val attempt: Int = 1,
    val sessionId: String? = null,
    val runId: String? = null,
    val changedFiles: Int? = null,
    val startedAt: String? = null,
    val endedAt: String? = null,
    val elapsedMs: Long? = null,
    val canPause: Boolean = false,
    val canResume: Boolean = false,
    val unblock: String? = null,
    val children: WorkTaskChildrenCountsDto? = null,
    val team: WorkTaskTeamSummaryDto? = null,
    val unobserved: List<String> = emptyList(),
    val request: WorkTaskRequestSummaryDto? = null,
    val skillEvidence: JsonElement? = null,
)

@Serializable
data class WorkTasksListResponseDto(
    val schema: String = "",
    val sessionId: String = "",
    val projectId: String = "",
    val revision: String = "",
    val pm: WorkTaskPmSummaryDto? = null,
    val tasks: List<WorkTaskItemDto> = emptyList(),
)

@Serializable
data class WorkTaskDetailResponseDto(
    val task: WorkTaskItemDto? = null,
    val request: WorkTaskRequestDetailDto? = null,
    val result: WorkTaskResultDto? = null,
    val attempts: List<WorkTaskAttemptDto>? = null,
    val childItems: List<WorkTaskChildItemDto> = emptyList(),
)

@Serializable
data class WorkTaskMutationResponseDto(
    val task: WorkTaskItemDto? = null,
)

@Serializable
data class EnsureProjectPmResponseDto(
    val session: SessionDto? = null,
    val seq: Long = 0L,
    val archivedSessionId: String? = null,
)

interface PmWorkTasksApi {

    @POST("/api/orchestration/projects/{projectId}/pm")
    suspend fun ensureProjectPm(
        @Path("projectId") projectId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
        @Tag binding: HostBinding? = null,
    ): Response<EnsureProjectPmResponseDto>

    @GET("/api/sessions/{sessionId}/work-tasks")
    suspend fun listWorkTasks(
        @Path("sessionId") sessionId: String,
        @Tag binding: HostBinding? = null,
    ): Response<WorkTasksListResponseDto>

    @GET("/api/sessions/{sessionId}/work-tasks/{taskId}")
    suspend fun getWorkTask(
        @Path("sessionId") sessionId: String,
        @Path("taskId") taskId: String,
        @Tag binding: HostBinding? = null,
    ): Response<WorkTaskDetailResponseDto>

    @POST("/api/sessions/{sessionId}/work-tasks/{taskId}/pause")
    suspend fun pauseWorkTask(
        @Path("sessionId") sessionId: String,
        @Path("taskId") taskId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
        @Tag binding: HostBinding? = null,
    ): Response<WorkTaskMutationResponseDto>

    @POST("/api/sessions/{sessionId}/work-tasks/{taskId}/resume")
    suspend fun resumeWorkTask(
        @Path("sessionId") sessionId: String,
        @Path("taskId") taskId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
        @Tag binding: HostBinding? = null,
    ): Response<WorkTaskMutationResponseDto>

    @POST("/api/sessions/{sessionId}/resume-recovery")
    suspend fun continuePmTeam(
        @Path("sessionId") sessionId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
        @Tag binding: HostBinding? = null,
    ): Response<ResumeRecoveryResponseDto>
}
