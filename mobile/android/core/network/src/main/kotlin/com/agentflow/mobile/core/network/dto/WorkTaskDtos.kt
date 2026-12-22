package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement

@Serializable
data class WorkTasksResponseDto(
    val schema: String = "",
    val sessionId: String = "",
    val projectId: String = "",
    val revision: String = "",
    val pm: WorkTaskPmDto = WorkTaskPmDto(),
    val tasks: List<WorkTaskDto> = emptyList(),
)

@Serializable
data class OpenWorkTasksDto(val tasks: List<WorkTaskDto> = emptyList())

@Serializable
data class WorkTaskPmDto(val answerCount: Int = 0)

@Serializable
data class WorkTaskDto(
    val id: String,
    val title: String = "",
    val status: String = "",
    val reason: String? = null,
    val activity: String? = null,
    val waitingFor: List<WorkTaskDependencyDto> = emptyList(),
    val todo: WorkTaskTodoDto? = null,
    val sessionId: String? = null,
    val startedAt: String? = null,
    val endedAt: String? = null,
    val canResume: Boolean = false,
    val request: WorkTaskRequestDto? = null,
    val batchId: String? = null,
)

@Serializable
data class WorkTaskDependencyDto(val ref: String = "", val title: String = "")

@Serializable
data class WorkTaskTodoDto(val done: Int, val total: Int)

@Serializable
data class WorkTaskRequestDto(
    val id: String,
    val type: String = "",
    val title: String = "",
    val options: List<WorkTaskOptionDto> = emptyList(),
    val content: JsonElement? = null,
)

@Serializable
data class WorkTaskOptionDto(val id: String, val title: String = "")

@Serializable
data class WorkTaskDetailDto(
    val task: WorkTaskDto,
    val request: WorkTaskRequestDto? = null,
    val result: WorkTaskResultDto? = null,
)

@Serializable
data class WorkTaskResultDto(
    val type: String = "",
    val title: String = "",
    val content: JsonElement? = null,
    val choice: WorkTaskOptionDto? = null,
)

@Serializable
data class WorkTaskAnswerRequestDto(val requestId: String, val response: WorkTaskAnswerDto)

@Serializable
data class WorkTaskAnswerDto(
    val kind: String,
    val answers: Map<String, List<String>>? = null,
    val decision: String? = null,
    val message: String? = null,
)

@Serializable
data class WorkPlansResponseDto(val batches: List<WorkPlanDto> = emptyList())

@Serializable
data class WorkPlanDto(val batchId: String, val slices: List<WorkPlanItemDto> = emptyList())

@Serializable
data class WorkPlanItemDto(
    val ref: String,
    val task: String = "",
    val title: String? = null,
    val completion: String? = null,
    val dependsOn: List<String> = emptyList(),
    val acceptanceCommand: String? = null,
    val ownedPaths: List<String> = emptyList(),
)
