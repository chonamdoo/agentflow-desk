package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.BotPageBundleResponseDto
import com.agentflow.mobile.core.network.dto.BotPageRevokeResponseDto
import com.agentflow.mobile.core.network.dto.BotPagesResponseDto
import com.agentflow.mobile.core.network.dto.ChecklistPatchRequestDto
import com.agentflow.mobile.core.network.dto.ChecklistResponseDto
import com.agentflow.mobile.core.network.dto.CompactReceiptDto
import com.agentflow.mobile.core.network.dto.DashboardConfirmReceiptDto
import com.agentflow.mobile.core.network.dto.DashboardConfirmRequestDto
import com.agentflow.mobile.core.network.dto.DashboardDecisionsRequestDto
import com.agentflow.mobile.core.network.dto.DashboardDecisionsResponseDto
import com.agentflow.mobile.core.network.dto.DashboardDeleteResponseDto
import com.agentflow.mobile.core.network.dto.DashboardMetricsResponseDto
import com.agentflow.mobile.core.network.dto.DashboardPreviewRequestDto
import com.agentflow.mobile.core.network.dto.DashboardPreviewResponseDto
import com.agentflow.mobile.core.network.dto.DashboardResponseDto
import com.agentflow.mobile.core.network.dto.DashboardRestoreResponseDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.EmptyProjectRequestDto
import com.agentflow.mobile.core.network.dto.MemoryApproveRequestDto
import com.agentflow.mobile.core.network.dto.MemoryCreateRequestDto
import com.agentflow.mobile.core.network.dto.MemoryForgetReceiptDto
import com.agentflow.mobile.core.network.dto.MemoryListResponseDto
import com.agentflow.mobile.core.network.dto.MemoryReceiptDto
import com.agentflow.mobile.core.network.dto.MemoryUpdateRequestDto
import com.agentflow.mobile.core.network.dto.ProjectAddReceiptDto
import com.agentflow.mobile.core.network.dto.ProjectAddRequestDto
import com.agentflow.mobile.core.network.dto.ReviewFloorReceiptDto
import com.agentflow.mobile.core.network.dto.ReviewFloorRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageResponseDto
import com.agentflow.mobile.core.network.dto.SendNowQueueResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionQueueResponseDto
import com.agentflow.mobile.core.network.dto.SessionApprovalResponseRequestDto
import com.agentflow.mobile.core.network.dto.SessionQuestionReceiptDto
import com.agentflow.mobile.core.network.dto.SessionQuestionResponseRequestDto
import com.agentflow.mobile.core.network.dto.SessionToolApprovalsListDto
import com.agentflow.mobile.core.network.dto.SideChatRequestDto
import com.agentflow.mobile.core.network.dto.SideChatResponseDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.dto.ToneResponseDto
import com.agentflow.mobile.core.network.dto.ToolDecisionRequestDto
import com.agentflow.mobile.core.network.dto.ToolDecisionResponseDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.serialization.json.JsonObject
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.DELETE
import retrofit2.http.GET
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.PUT
import retrofit2.http.Path
import retrofit2.http.Query
import retrofit2.http.Tag

interface BotParityApi {
    @GET("/api/snapshot")
    suspend fun snapshot(@Tag host: HostBinding): Response<SnapshotResponseDto>

    @GET("/api/bots/{id}/tone")
    suspend fun tone(
        @Tag host: HostBinding,
        @Path("id") id: String,
    ): Response<ToneResponseDto>

    @PUT("/api/bots/{id}/tone")
    suspend fun putTone(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body request: JsonObject,
    ): Response<JsonObject>

    @DELETE("/api/bots/{id}/tone")
    suspend fun deleteTone(
        @Tag host: HostBinding,
        @Path("id") id: String,
    ): Response<JsonObject>

    @GET("/api/bots/{id}/pages")
    suspend fun pages(
        @Tag host: HostBinding,
        @Path("id") id: String,
    ): Response<BotPagesResponseDto>

    @GET("/api/bots/{id}/pages/{pageId}/bundle")
    suspend fun bundle(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Path("pageId") pageId: String,
    ): Response<BotPageBundleResponseDto>

    @POST("/api/bots/{id}/pages/{pageId}/revoke")
    suspend fun revokePage(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Path("pageId") pageId: String,
        @Body request: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<BotPageRevokeResponseDto>

    @GET("/api/bots/{id}/result-checklists/{blockId}")
    suspend fun checklist(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Path("blockId") blockId: String,
    ): Response<ChecklistResponseDto>

    @PATCH("/api/bots/{id}/result-checklists/{blockId}/items/{itemId}")
    suspend fun setChecked(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Path("blockId") blockId: String,
        @Path("itemId") itemId: String,
        @Body request: ChecklistPatchRequestDto,
    ): Response<ChecklistResponseDto>

    @GET("/api/bots/{id}/dashboard")
    suspend fun dashboard(
        @Tag host: HostBinding,
        @Path("id") id: String,
    ): Response<DashboardResponseDto>

    @POST("/api/bots/{id}/dashboard/preview")
    suspend fun previewDashboard(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body request: DashboardPreviewRequestDto,
    ): Response<DashboardPreviewResponseDto>

    @POST("/api/bots/{id}/dashboard/confirm")
    suspend fun confirmDashboard(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body request: DashboardConfirmRequestDto,
    ): Response<DashboardConfirmReceiptDto>

    @POST("/api/bots/{id}/dashboard/decisions")
    suspend fun updateDecisions(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body request: DashboardDecisionsRequestDto,
    ): Response<DashboardDecisionsResponseDto>

    @POST("/api/bots/{id}/dashboard/metrics")
    suspend fun recordMetrics(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body request: JsonObject,
    ): Response<DashboardMetricsResponseDto>

    @POST("/api/bots/{id}/dashboard/delete")
    suspend fun deleteDashboard(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body request: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<DashboardDeleteResponseDto>

    @POST("/api/bots/{id}/dashboard/restore")
    suspend fun restoreDashboard(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body request: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<DashboardRestoreResponseDto>

    @GET("/api/bots/{id}/memory")
    suspend fun memory(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Query("includeInactive") includeInactive: Boolean,
    ): Response<MemoryListResponseDto>

    @POST("/api/bots/{id}/memory")
    suspend fun createMemory(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Body request: MemoryCreateRequestDto,
    ): Response<MemoryReceiptDto>

    @PATCH("/api/bots/{id}/memory/{noteId}")
    suspend fun updateMemory(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Path("noteId") noteId: String,
        @Body request: MemoryUpdateRequestDto,
    ): Response<MemoryReceiptDto>

    @POST("/api/bots/{id}/memory/{noteId}/approve")
    suspend fun approveMemory(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Path("noteId") noteId: String,
        @Body request: MemoryApproveRequestDto,
    ): Response<MemoryReceiptDto>

    @DELETE("/api/bots/{id}/memory/{noteId}")
    suspend fun forgetMemory(
        @Tag host: HostBinding,
        @Path("id") id: String,
        @Path("noteId") noteId: String,
        @Query("expectedRev") expectedRev: Long,
    ): Response<MemoryForgetReceiptDto>

    @POST("/api/sessions/{sessionId}/compact")
    suspend fun compactSession(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
        @Body request: JsonObject,
    ): Response<CompactReceiptDto>

    @PATCH("/api/sessions/{sessionId}")
    suspend fun patchSessionCompaction(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
        @Body request: JsonObject,
    ): Response<SessionDto>

    @GET("/api/sessions/{sessionId}/queue")
    suspend fun getSessionQueue(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
    ): Response<SessionQueueResponseDto>

    @DELETE("/api/sessions/{sessionId}/queue/{messageId}")
    suspend fun deleteQueuedMessage(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
        @Path("messageId") messageId: String,
    ): Response<SessionQueueResponseDto>

    @POST("/api/sessions/{sessionId}/queue/{messageId}/send-now")
    suspend fun sendNowQueuedMessage(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
        @Path("messageId") messageId: String,
        @Body request: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<SendNowQueueResponseDto>

    @POST("/api/sessions/{sessionId}/side-chat")
    suspend fun createSideChat(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
        @Body request: SideChatRequestDto,
    ): Response<SideChatResponseDto>

    @GET("/api/sessions/{sessionId}/export")
    suspend fun exportSession(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
    ): Response<JsonObject>

    @POST("/api/orchestration/projects/{projectId}/pm/messages")
    suspend fun sendProjectPmMessage(
        @Tag host: HostBinding,
        @Path("projectId") projectId: String,
        @Body request: SendMessageRequestDto,
    ): Response<SendMessageResponseDto>

    @GET("/api/tool-approvals")
    suspend fun allToolApprovals(
        @Tag host: HostBinding,
        @Query("status") status: String? = null,
    ): Response<SessionToolApprovalsListDto>

    @GET("/api/sessions/{sessionId}/tool-approvals")
    suspend fun toolApprovals(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
        @Query("status") status: String? = null,
    ): Response<SessionToolApprovalsListDto>

    @POST("/api/sessions/{sessionId}/tool-approvals/{approvalId}/decision")
    suspend fun decideToolApproval(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
        @Path("approvalId") approvalId: String,
        @Body request: ToolDecisionRequestDto,
    ): Response<ToolDecisionResponseDto>

    @POST("/api/sessions/{sessionId}/respond")
    suspend fun respondToQuestion(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
        @Body request: SessionQuestionResponseRequestDto,
    ): Response<SessionQuestionReceiptDto>

    @POST("/api/sessions/{sessionId}/respond")
    suspend fun respondToApproval(
        @Tag host: HostBinding,
        @Path("sessionId") sessionId: String,
        @Body request: SessionApprovalResponseRequestDto,
    ): Response<SessionQuestionReceiptDto>

    @GET("/api/af/review/status")
    suspend fun reviewStatus(
        @Tag host: HostBinding,
        @Query("projectId") projectId: String,
        @Query("refresh") refresh: Int? = null,
    ): Response<JsonObject>

    @POST("/api/af/review/floor")
    suspend fun setReviewFloor(
        @Tag host: HostBinding,
        @Body request: ReviewFloorRequestDto,
    ): Response<ReviewFloorReceiptDto>

    @POST("/api/af/project-add")
    suspend fun projectAdd(
        @Tag host: HostBinding,
        @Body request: ProjectAddRequestDto,
    ): Response<ProjectAddReceiptDto>

    @POST("/api/projects/empty")
    suspend fun createEmptyProject(
        @Tag host: HostBinding,
        @Body request: EmptyProjectRequestDto,
    ): Response<ProjectAddReceiptDto>
}
