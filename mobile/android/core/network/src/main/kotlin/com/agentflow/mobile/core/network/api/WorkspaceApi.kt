package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.ConnectionsCapabilitiesResponseDto
import com.agentflow.mobile.core.network.dto.DeskSettingsDto
import com.agentflow.mobile.core.network.dto.SessionGithubResponseDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.ProjectDto
import com.agentflow.mobile.core.network.dto.ProviderAccountEnvelopeDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionQueueResponseDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.PUT
import retrofit2.http.Path
import retrofit2.http.Query
import retrofit2.http.Tag

@Serializable
data class TranscriptHitDto(val sessionId: String, val snippet: String, val itemId: String)

@Serializable
data class TranscriptPageDto(val hits: List<TranscriptHitDto>, val nextCursor: String? = null)

@Serializable
data class ArchivePageDto(val sessions: List<SessionDto>, val nextCursor: String? = null)

@Serializable
data class ProjectCreatedDto(val project: ProjectDto)

@Serializable
data class SessionResultDto(val session: SessionDto, val worktree: SessionWorktreeDto? = null)

@Serializable
data class VisionDto(val projectId: String, val vision: String)

@Serializable
data class ImageEngineDto(val id: String, val label: String, val available: Boolean, val defaultModel: String? = null)

@Serializable
data class ActiveImageEngineDto(val engine: String? = null)

@Serializable
data class ImageEnginesDto(val engines: List<ImageEngineDto>, val active: ActiveImageEngineDto)

@Serializable
data class ConnectionCatalogDto(val entries: List<ConnectionEntryDto>)

@Serializable
data class ConnectionEntryDto(
    val id: String,
    val titleKo: String,
    val name: String,
    val summaryKo: String,
    val publisher: String,
    val transport: String,
    val riskTier: String,
)

@Serializable
data class TicketListDto(val tickets: List<TicketDto>)

@Serializable
data class TicketDto(val provider: String, val expiresAt: String, val consumedAt: String? = null)

@Serializable
data class PendingChannelPairingDto(
    val id: String? = null,
    val pairingId: String? = null,
    val status: String? = null,
    val provider: String? = null,
    val requestedScopes: List<String>? = null,
    val allowedProjects: List<String>? = null,
    val expiresAt: String? = null,
)

@Serializable
data class PairedChannelDto(
    val id: String? = null,
    val provider: String? = null,
    val scopes: List<String>? = null,
    val allowedProjects: List<String>? = null,
    val isOwner: Boolean = false,
    val expiresAt: String? = null,
    val revokedAt: String? = null,
    val status: String? = null,
)

@Serializable
data class ChannelPairingsResponseDto(
    val pairings: List<PairedChannelDto>? = null,
    val pending: List<PendingChannelPairingDto>? = null,
)

@Serializable
data class WorkspaceChangeDto(val path: String, val status: String)

@Serializable
data class WorkspaceStatusDto(
    val branch: String? = null,
    val ahead: Int,
    val behind: Int,
    val files: List<WorkspaceChangeDto>,
    val truncated: Boolean,
)

@Serializable
data class RefreshModelsResponseDto(
    val id: String = "",
    val status: String = "",
    val error: String? = null,
    val fetchedAt: String? = null,
    val discoveryFailureKind: String? = null,
    val omittedModelCount: Int? = null,
    val omittedModelReasons: List<com.agentflow.mobile.core.network.dto.OmittedModelReasonDto>? = null,
)

@Serializable
data class SessionCheckpointDto(
    val sessionId: String = "",
    val index: Int = 0,
    @SerialName("ref") val ref: String = "",
    val commit: String = "",
    val turnId: String? = null,
    val createdAt: String? = null,
)

@Serializable
data class SessionCheckpointsResponseDto(
    val checkpoints: List<SessionCheckpointDto> = emptyList(),
)

@Serializable
data class SessionRestoreResponseDto(
    val index: Int = 0,
    val restored: List<String> = emptyList(),
    val deleted: List<String> = emptyList(),
    val lessonCaptureFailed: Boolean = false,
)

@Serializable
data class SessionPromoteResponseDto(
    val target: String = "",
    val fileName: String? = null,
    val path: String? = null,
    val markdown: String? = null,
    val action: String? = null,
    val projectId: String? = null,
    val projectPath: String? = null,
    val title: String? = null,
    val prdMarkdown: String? = null,
    val prdPath: String? = null,
)

interface WorkspaceApi {
    @GET("/api/sessions/{id}")
    suspend fun session(@Tag host: HostBinding, @Path("id") id: String): Response<SessionDetailResponseDto>

    @GET("/api/sessions/{id}/github")
    suspend fun sessionGithub(@Tag host: HostBinding, @Path("id") id: String): Response<SessionGithubResponseDto>

    @GET("/api/af/compositions")
    suspend fun compositions(@Tag host: HostBinding, @Query("project") project: String): Response<JsonObject>

    @PUT("/api/af/compositions/{id}")
    suspend fun saveComposition(@Tag host: HostBinding, @Path("id") id: String, @Body body: JsonObject): Response<JsonObject>

    @POST("/api/af/start")
    suspend fun startRun(@Tag host: HostBinding, @Body body: JsonObject): Response<JsonObject>

    @GET("/api/projects/{id}/github/prs")
    suspend fun pullRequests(@Tag host: HostBinding, @Path("id") id: String, @Query("state") state: String): Response<JsonObject>

    @POST("/api/projects/{id}/github/sync")
    suspend fun syncPullRequests(@Tag host: HostBinding, @Path("id") id: String, @Body body: JsonObject): Response<JsonObject>

    @GET("/api/prs/{id}")
    suspend fun pullRequest(@Tag host: HostBinding, @Path("id") id: String, @Query("projectId") project: String): Response<JsonObject>

    @POST("/api/prs/{id}/merge")
    suspend fun mergePullRequest(@Tag host: HostBinding, @Path("id") id: String, @Body body: JsonObject): Response<JsonObject>

    @POST("/api/sessions/{id}/git/commit")
    suspend fun commit(@Tag host: HostBinding, @Path("id") id: String, @Body body: JsonObject): Response<JsonObject>

    @POST("/api/sessions/{id}/git/push")
    suspend fun push(@Tag host: HostBinding, @Path("id") id: String, @Body body: JsonObject): Response<JsonObject>

    @GET("/api/sessions/{id}/git/status")
    suspend fun changes(@Tag host: HostBinding, @Path("id") id: String): Response<WorkspaceStatusDto>

    @GET("/api/mcp-marketplace/catalog")
    suspend fun catalog(@Tag host: HostBinding): Response<ConnectionCatalogDto>

    @GET("/api/mcp-marketplace/installs")
    suspend fun installs(@Tag host: HostBinding): Response<com.agentflow.mobile.core.network.dto.McpInstallsResponseDto>

    @GET("/api/connectors")
    suspend fun connectors(@Tag host: HostBinding): Response<com.agentflow.mobile.core.network.dto.ConnectorsResponseDto>

    @GET("/api/connections/capabilities")
    suspend fun connectionsCapabilities(@Tag host: HostBinding): Response<ConnectionsCapabilitiesResponseDto>

    @GET("/api/channels/tickets")
    suspend fun tickets(@Tag host: HostBinding): Response<TicketListDto>

    @GET("/api/channels/pairings")
    suspend fun channelPairings(@Tag host: HostBinding): Response<ChannelPairingsResponseDto>

    @GET("/api/bots/workflows")
    suspend fun flowRuns(
        @Tag host: HostBinding,
        @Query("includeDelegation") includeDelegation: Int = 1,
    ): Response<com.agentflow.mobile.core.network.dto.WorkflowRunsResponseDto>

    @GET("/api/bots/{botId}/workflows")
    suspend fun flows(@Tag host: HostBinding, @Path("botId") bot: String): Response<com.agentflow.mobile.core.network.dto.WorkflowDefinitionsResponseDto>

    @GET("/api/bots/workflows/{runId}/steps")
    suspend fun flowRunSteps(
        @Tag host: HostBinding,
        @Path("runId") runId: String,
        @Query("includeDelegation") includeDelegation: Int = 1,
    ): Response<com.agentflow.mobile.core.network.dto.WorkflowRunStepsResponseDto>

    @GET("/api/providers/models")
    suspend fun providerModels(@Tag host: HostBinding): Response<com.agentflow.mobile.core.network.dto.ProviderModelsResponseDto>

    @GET("/api/images/engines")
    suspend fun imageEngines(@Tag host: HostBinding): Response<ImageEnginesDto>

    @POST("/api/provider-accounts")
    suspend fun addAccount(@Tag host: HostBinding, @Body body: JsonObject): Response<ProviderAccountEnvelopeDto>

    @GET("/api/usage/settings")
    suspend fun usageSettings(@Tag host: HostBinding): Response<JsonObject>

    @GET("/api/settings")
    suspend fun deskSettings(@Tag host: HostBinding): Response<DeskSettingsDto>

    @PATCH("/api/settings")
    suspend fun updateSettings(@Tag host: HostBinding, @Body body: JsonObject): Response<JsonObject>

    @GET("/api/search/transcripts")
    suspend fun search(
        @Tag host: HostBinding,
        @Query("q") query: String,
        @Query("projectId") project: String?,
        @Query("cursor") cursor: String?,
        @Query("speaker") speaker: String? = null,
        @Query("includeArchived") includeArchived: Boolean? = null,
    ): Response<TranscriptPageDto>

    @GET("/api/projects/{id}/sessions/archived")
    suspend fun archive(@Tag host: HostBinding, @Path("id") id: String, @Query("cursor") cursor: String?): Response<ArchivePageDto>

    @POST("/api/projects")
    suspend fun create(@Tag host: HostBinding, @Body body: JsonObject): Response<ProjectCreatedDto>

    @PATCH("/api/projects/{id}")
    suspend fun update(@Tag host: HostBinding, @Path("id") id: String, @Body body: JsonObject): Response<ProjectDto>

    @POST("/api/projects/{id}/refresh")
    suspend fun refreshGit(@Tag host: HostBinding, @Path("id") id: String): Response<ProjectDto>

    @POST("/api/projects/{id}/disconnect-github")
    suspend fun disconnectGit(@Tag host: HostBinding, @Path("id") id: String): Response<ProjectDto>

    @GET("/api/projects/{id}/vision")
    suspend fun vision(@Tag host: HostBinding, @Path("id") id: String): Response<VisionDto>

    @PUT("/api/projects/{id}/vision")
    suspend fun saveVision(@Tag host: HostBinding, @Path("id") id: String, @Body body: JsonObject): Response<VisionDto>

    @POST("/api/sessions")
    suspend fun start(@Tag host: HostBinding, @Body body: JsonObject): Response<SessionResultDto>

    @PATCH("/api/sessions/{id}")
    suspend fun rename(@Tag host: HostBinding, @Path("id") id: String, @Body body: JsonObject): Response<SessionDto>

    @POST("/api/sessions/{id}/archive")
    suspend fun archiveSession(@Tag host: HostBinding, @Path("id") id: String): Response<SessionResultDto>

    @POST("/api/sessions/{id}/unarchive")
    suspend fun restoreSession(@Tag host: HostBinding, @Path("id") id: String): Response<SessionResultDto>

    @GET("/api/sessions/{id}/queue")
    suspend fun sessionQueue(@Tag host: HostBinding, @Path("id") id: String): Response<SessionQueueResponseDto>

    @GET("/api/snapshot")
    suspend fun snapshot(@Tag host: HostBinding): Response<SnapshotResponseDto>

    @GET("/api/sessions/{id}/checkpoints")
    suspend fun checkpoints(@Tag host: HostBinding, @Path("id") id: String): Response<SessionCheckpointsResponseDto>

    @POST("/api/sessions/{id}/restore")
    suspend fun restoreSessionFiles(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body body: JsonObject,
    ): Response<SessionRestoreResponseDto>

    @POST("/api/sessions/{id}/promote")
    suspend fun promoteSession(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body body: JsonObject,
    ): Response<SessionPromoteResponseDto>

    @POST("/api/providers/{providerId}/refresh-models")
    suspend fun refreshProviderModels(
        @Tag host: HostBinding,
        @Path("providerId") providerId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<RefreshModelsResponseDto>
}
