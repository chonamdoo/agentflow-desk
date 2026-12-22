package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable

@Serializable
data class WorkTasksResponseDto(
    val schema: String = "",
    val sessionId: String = "",
    val revision: String = "",
    val pm: WorkTaskPmDto = WorkTaskPmDto(),
    val tasks: List<WorkTaskDto> = emptyList(),
)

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
)

@Serializable
data class WorkTaskOptionDto(val id: String, val title: String = "")
