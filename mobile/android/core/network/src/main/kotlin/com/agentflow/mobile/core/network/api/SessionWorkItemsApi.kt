package com.agentflow.mobile.core.network.api

import kotlinx.serialization.Serializable
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.Path

@Serializable
data class SessionWorkItemDto(
    val id: String,
    val sessionId: String = "",
    val projectId: String? = null,
    val originTurnSeq: Long = 0L,
    val title: String = "",
    val assignee: String? = null,
    val dependsOn: List<String> = emptyList(),
    val verbatimConstraint: String? = null,
    val status: String = "open",
    val evidenceRef: String? = null,
    val revision: Long = 1L,
    val createdAt: String = "",
    val updatedAt: String = "",
    val pinned: Boolean? = null,
    val humanProtected: Boolean? = null,
    val lastEditor: String? = null,
)

@Serializable
data class SessionWorkItemHistoryEntryDto(
    val id: Long = 0L,
    val sessionId: String = "",
    val workItemId: String = "",
    val revision: Long = 1L,
    val action: String = "",
    val actor: String = "",
    val fromStatus: String? = null,
    val toStatus: String = "open",
    val title: String = "",
    val assignee: String? = null,
    val dependsOn: List<String> = emptyList(),
    val verbatimConstraint: String? = null,
    val evidenceRef: String? = null,
    val idempotencyKey: String? = null,
    val createdAt: String = "",
)

@Serializable
data class SessionWorkItemsResponseDto(
    val sessionId: String = "",
    val workItem: SessionWorkItemDto? = null,
    val workItems: List<SessionWorkItemDto> = emptyList(),
    val seq: Long = 0L,
    val deduplicated: Boolean = false,
    val completionAuthority: String = "session_work_item_ledger",
    val isRunDoneTruth: Boolean = false,
)

@Serializable
data class SessionWorkItemHistoryResponseDto(
    val sessionId: String = "",
    val workItemId: String? = null,
    val workItem: SessionWorkItemDto? = null,
    val history: List<SessionWorkItemHistoryEntryDto> = emptyList(),
    val completionAuthority: String = "session_work_item_ledger",
    val isRunDoneTruth: Boolean = false,
)

@Serializable
data class CreateSessionWorkItemBodyDto(
    val title: String,
    val assignee: String? = null,
    val dependsOn: List<String>? = null,
    val verbatimConstraint: String? = null,
    val idempotencyKey: String? = null,
)

@Serializable
data class TransitionSessionWorkItemBodyDto(
    val status: String,
    val expectedRevision: Long,
    val evidenceRef: String? = null,
    val idempotencyKey: String? = null,
    val allowReopen: Boolean? = null,
)

interface SessionWorkItemsApi {

    @GET("/api/sessions/{id}/work-items")
    suspend fun listWorkItems(
        @Path("id") sessionId: String,
    ): Response<SessionWorkItemsResponseDto>

    @POST("/api/sessions/{id}/work-items")
    suspend fun createWorkItem(
        @Path("id") sessionId: String,
        @Body body: CreateSessionWorkItemBodyDto,
    ): Response<SessionWorkItemsResponseDto>

    @PATCH("/api/sessions/{id}/work-items/{itemId}")
    suspend fun transitionWorkItem(
        @Path("id") sessionId: String,
        @Path("itemId") itemId: String,
        @Body body: TransitionSessionWorkItemBodyDto,
    ): Response<SessionWorkItemsResponseDto>

    @GET("/api/sessions/{id}/work-items/history")
    suspend fun listSessionHistory(
        @Path("id") sessionId: String,
    ): Response<SessionWorkItemHistoryResponseDto>

    @GET("/api/sessions/{id}/work-items/{itemId}/history")
    suspend fun listItemHistory(
        @Path("id") sessionId: String,
        @Path("itemId") itemId: String,
    ): Response<SessionWorkItemHistoryResponseDto>
}
