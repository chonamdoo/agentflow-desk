package com.agentflow.mobile.core.network.recall

import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Singleton
import kotlinx.serialization.Serializable
import retrofit2.Response
import retrofit2.Retrofit
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Query
import retrofit2.http.Tag

@Serializable
data class RecallSnapshotCapabilitiesResponseDto(
    val capabilities: CapabilitiesSnapshotDto? = null,
)

@Serializable
data class OwnerTranscriptSearchHitDto(
    val sessionId: String = "",
    val threadId: String = "",
    val itemId: String = "",
    val anchorItemId: String = "",
    val kind: String = "",
    val speakerOrigin: String = "",
    val projectId: String? = null,
    val visibilityScope: String = "",
    val snippet: String = "",
    val createdAt: String = "",
)

@Serializable
data class OwnerTranscriptSearchResponseDto(
    val query: String = "",
    val hits: List<OwnerTranscriptSearchHitDto> = emptyList(),
    val nextCursor: String? = null,
)

@Serializable
data class OwnerItemSourceResponseDto(
    val sessionId: String = "",
    val threadId: String = "",
    val itemId: String = "",
    val kind: String = "",
    val speakerOrigin: String = "",
    val projectId: String? = null,
    val visibilityScope: String = "",
    val contentRevision: Long = 0L,
    val contentSha256: String = "",
    val text: String = "",
    val createdAt: String = "",
    val updatedAt: String = "",
)

@Serializable
data class RecallMemoryDto(
    val memoryId: String = "",
    val approvedBy: String = "",
    val sourceSessionId: String = "",
    val sourceItemId: String = "",
    val contentRevision: Long = 0L,
    val contentSha256: String = "",
    val projectId: String? = null,
    val targetKind: String = "",
    val visibilityScope: String = "",
    val pinned: Boolean = false,
    val approvedAt: String = "",
    val status: String = "",
    val supersedesId: String? = null,
    val statusReason: String? = null,
    val updatedAt: String = "",
)

@Serializable
data class RecallSkippedMemoryDto(
    val memoryId: String = "",
    val reasonCode: String = "",
)

@Serializable
data class RecallNextSessionPlanDto(
    val memoryIds: List<String> = emptyList(),
    val skipped: List<RecallSkippedMemoryDto> = emptyList(),
    val totalBytes: Int = 0,
)

@Serializable
data class RecallMemoryListResponseDto(
    val items: List<RecallMemoryDto> = emptyList(),
    val nextSession: RecallNextSessionPlanDto? = null,
)

@Serializable
data class RecallMemoryEnvelopeDto(
    val memory: RecallMemoryDto,
)

@Serializable
data class ApproveRecallMemoryRequestDto(
    val sessionId: String,
    val itemId: String,
    val contentRevision: Long,
    val contentSha256: String,
    val pinned: Boolean = false,
    val supersedesId: String? = null,
    val targetKind: String = "new_session",
)

@Serializable
data class ApproveRecallMemoryResponseDto(
    val memory: RecallMemoryDto,
    val duplicate: Boolean = false,
    val supersededId: String? = null,
)

@Serializable
data class RevokeRecallMemoryResponseDto(
    val memory: RecallMemoryDto,
    val alreadyRevoked: Boolean = false,
)

@Serializable
data class RecallAuditEntryDto(
    val auditId: String = "",
    val actor: String = "",
    val action: String = "",
    val sourceSessionId: String? = null,
    val sourceItemId: String? = null,
    val memoryId: String? = null,
    val targetSessionId: String? = null,
    val clientMessageId: String? = null,
    val at: String = "",
    val decision: String = "",
    val reasonCode: String? = null,
)

@Serializable
data class RecallAuditListResponseDto(
    val items: List<RecallAuditEntryDto> = emptyList(),
)

interface ConversationRecallApiService {
    @GET("/api/snapshot")
    suspend fun getSnapshotCapabilities(
        @Tag binding: HostBinding,
    ): Response<RecallSnapshotCapabilitiesResponseDto>

    @GET("/api/search/transcripts")
    suspend fun searchOwnerTranscripts(
        @Query("q") query: String,
        @Query("speaker") speaker: String = "owner",
        @Query("projectId") projectId: String? = null,
        @Query("sessionId") sessionId: String? = null,
        @Query("role") role: String? = null,
        @Query("includeArchived") includeArchived: Boolean = true,
        @Query("limit") limit: Int = 20,
        @Query("cursor") cursor: String? = null,
        @Tag binding: HostBinding,
    ): Response<OwnerTranscriptSearchResponseDto>

    @GET("/api/sessions/{sessionId}/items/{itemId}/source")
    suspend fun getItemSource(
        @Path("sessionId") sessionId: String,
        @Path("itemId") itemId: String,
        @Tag binding: HostBinding,
    ): Response<OwnerItemSourceResponseDto>

    @GET("/api/recall/memories")
    suspend fun listMemories(
        @Query("projectId") projectId: String? = null,
        @Query("excludeMemoryIds") excludeMemoryIds: String? = null,
        @Tag binding: HostBinding,
    ): Response<RecallMemoryListResponseDto>

    @GET("/api/recall/memories/{memoryId}")
    suspend fun getMemory(
        @Path("memoryId") memoryId: String,
        @Tag binding: HostBinding,
    ): Response<RecallMemoryEnvelopeDto>

    @POST("/api/recall/memories")
    suspend fun approveMemory(
        @Body request: ApproveRecallMemoryRequestDto,
        @Tag binding: HostBinding,
    ): Response<ApproveRecallMemoryResponseDto>

    @POST("/api/recall/memories/{memoryId}/revoke")
    suspend fun revokeMemory(
        @Path("memoryId") memoryId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
        @Tag binding: HostBinding,
    ): Response<RevokeRecallMemoryResponseDto>

    @GET("/api/recall/audit")
    suspend fun listAudit(
        @Query("limit") limit: Int = 50,
        @Tag binding: HostBinding,
    ): Response<RecallAuditListResponseDto>
}

@Module
@InstallIn(SingletonComponent::class)
object ConversationRecallNetworkModule {
    @Provides
    @Singleton
    fun provideConversationRecallApiService(retrofit: Retrofit): ConversationRecallApiService =
        retrofit.create(ConversationRecallApiService::class.java)
}
