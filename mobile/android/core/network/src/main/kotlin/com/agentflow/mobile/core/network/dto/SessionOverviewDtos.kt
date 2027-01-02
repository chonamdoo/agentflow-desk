package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement

@Serializable
data class SessionFlowStepDto(
    val id: String = "",
    val label: String = "",
    val title: String = "",
    val ownerKind: String = "",
    val ownerName: String = "",
    val owner: String = "",
    val providerId: String? = null,
    val state: String? = null,
    val status: String? = null,
)

@Serializable
data class SessionFlowResponseDto(
    val sessionId: String = "",
    val editable: Boolean = false,
    val steps: List<SessionFlowStepDto> = emptyList(),
)

@Serializable
data class ArtifactResponseDto(
    val id: String = "",
    val kind: String = "",
    val name: String = "",
    val mediaType: String = "",
    val path: String = "",
    val sizeBytes: Long = 0L,
    val sha256: String? = null,
    val projectId: String? = null,
    val sessionId: String? = null,
    val threadId: String? = null,
    val itemId: String? = null,
    val createdAt: String = "",
    val isExecutable: Boolean = false,
)

@Serializable
data class SessionGithubIssueDto(
    val number: Int = 0,
    val url: String = "",
    val title: String? = null,
)

@Serializable
data class SessionGithubPrDto(
    val id: String = "",
    val number: Int = 0,
    val title: String = "",
    val url: String? = null,
    val state: String = "",
    val headBranch: String = "",
    val baseBranch: String = "",
)

@Serializable
data class SessionGithubResponseDto(
    val issue: SessionGithubIssueDto? = null,
    val pr: SessionGithubPrDto? = null,
)

@Serializable
data class SessionSchedulesAccessDto(
    val canManage: Boolean = false,
    val reason: String? = null,
)

@Serializable
data class SessionScheduleQuestionDto(
    val field: String = "",
    val reason: String = "",
)

@Serializable
data class SessionScheduleDraftDto(
    val id: String = "",
    val sessionId: String = "",
    val sourceMessageId: String? = null,
    val proposedBy: String = "",
    val revision: String = "",
    val state: String = "",
    val title: String = "",
    val promptMd: String = "",
    val nextRunsMs: List<Long> = emptyList(),
    val schedule: JsonElement? = null,
    val questions: List<SessionScheduleQuestionDto> = emptyList(),
    val autonomy: String? = null,
    val scheduleId: String? = null,
)

@Serializable
data class SessionScheduleItemDto(
    val id: String = "",
    val sessionId: String = "",
    val revision: String = "",
    val state: String = "",
    val pauseReason: String? = null,
    val title: String = "",
    val promptMd: String = "",
    val schedule: JsonElement? = null,
    val autonomy: String = "",
    val nextRunsMs: List<Long> = emptyList(),
    val allowedActions: List<String> = emptyList(),
)

@Serializable
data class SessionSchedulesResponseDto(
    val schema: String = "",
    val sessionId: String = "",
    val revision: String = "",
    val schedulesRevision: String = "",
    val automationsEnabled: Boolean = true,
    val access: SessionSchedulesAccessDto = SessionSchedulesAccessDto(),
    val drafts: List<SessionScheduleDraftDto> = emptyList(),
    val schedules: List<SessionScheduleItemDto> = emptyList(),
)

@Serializable
data class SessionScheduleConfirmDraftRequestDto(
    val requestId: String,
    val expectedRevision: String,
    val confirmedNextRunsMs: List<Long>,
    val confirmedAutonomy: String,
)

@Serializable
data class SessionScheduleActionRequestDto(
    val requestId: String,
    val expectedRevision: String,
)
