package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable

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
