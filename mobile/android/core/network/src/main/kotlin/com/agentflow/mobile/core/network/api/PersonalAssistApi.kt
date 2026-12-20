package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.BotsStatusDto
import com.agentflow.mobile.core.network.dto.ConnectorsResponseDto
import com.agentflow.mobile.core.network.dto.DevicePresenceRequestDto
import com.agentflow.mobile.core.network.dto.DevicePresenceResponseDto
import com.agentflow.mobile.core.network.dto.DeviceRespondRequestDto
import com.agentflow.mobile.core.network.dto.DeviceRespondResponseDto
import com.agentflow.mobile.core.network.dto.PendingDeviceQueriesResponseDto
import com.agentflow.mobile.core.network.dto.PersonalActionApproveResponseDto
import com.agentflow.mobile.core.network.dto.PersonalActionBoundDecisionRequestDto
import com.agentflow.mobile.core.network.dto.PersonalActionDetailResponseDto
import com.agentflow.mobile.core.network.dto.PersonalActionExecuteResponseDto
import com.agentflow.mobile.core.network.dto.PersonalActionReconcileRequestDto
import com.agentflow.mobile.core.network.dto.PersonalActionRejectRequestDto
import com.agentflow.mobile.core.network.dto.PersonalActionRejectResponseDto
import com.agentflow.mobile.core.network.dto.PersonalActionsListResponseDto
import com.agentflow.mobile.core.network.dto.PersonalWebHandoffSessionStatusDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.PUT
import retrofit2.http.Path
import retrofit2.http.Tag

interface PersonalAssistApi {
    @GET("/api/snapshot")
    suspend fun getSnapshot(
        @Tag binding: HostBinding,
    ): Response<SnapshotResponseDto>

    @GET("/api/bots/status")
    suspend fun getBotsStatus(
        @Tag binding: HostBinding,
    ): Response<BotsStatusDto>

    @GET("/api/connectors")
    suspend fun getConnectors(
        @Tag binding: HostBinding,
    ): Response<ConnectorsResponseDto>

    @PUT("/api/personal-connections/device-presence")
    suspend fun putDevicePresence(
        @Body request: DevicePresenceRequestDto,
        @Tag binding: HostBinding,
    ): Response<DevicePresenceResponseDto>

    @GET("/api/personal-connections/device/pending")
    suspend fun getPendingDeviceQueries(
        @Tag binding: HostBinding,
    ): Response<PendingDeviceQueriesResponseDto>

    @POST("/api/personal-connections/device/respond")
    suspend fun respondDeviceQuery(
        @Body request: DeviceRespondRequestDto,
        @Tag binding: HostBinding,
    ): Response<DeviceRespondResponseDto>

    @GET("/api/personal-connections/actions")
    suspend fun listPersonalActions(
        @Tag binding: HostBinding,
    ): Response<PersonalActionsListResponseDto>

    @GET("/api/personal-connections/actions/{actionId}")
    suspend fun getPersonalAction(
        @Path("actionId") actionId: String,
        @Tag binding: HostBinding,
    ): Response<PersonalActionDetailResponseDto>

    @POST("/api/personal-connections/actions/{actionId}/approve")
    suspend fun approvePersonalAction(
        @Path("actionId") actionId: String,
        @Body request: PersonalActionBoundDecisionRequestDto,
        @Tag binding: HostBinding,
    ): Response<PersonalActionApproveResponseDto>

    @POST("/api/personal-connections/actions/{actionId}/reject")
    suspend fun rejectPersonalAction(
        @Path("actionId") actionId: String,
        @Body request: PersonalActionRejectRequestDto,
        @Tag binding: HostBinding,
    ): Response<PersonalActionRejectResponseDto>

    @POST("/api/personal-connections/actions/{actionId}/execute")
    suspend fun executePersonalAction(
        @Path("actionId") actionId: String,
        @Body request: PersonalActionBoundDecisionRequestDto,
        @Tag binding: HostBinding,
    ): Response<PersonalActionExecuteResponseDto>

    @POST("/api/personal-connections/actions/{actionId}/reconcile")
    suspend fun reconcilePersonalAction(
        @Path("actionId") actionId: String,
        @Body request: PersonalActionReconcileRequestDto,
        @Tag binding: HostBinding,
    ): Response<PersonalActionExecuteResponseDto>

    @GET("/api/personal-connections/handoff/sessions/{sessionId}")
    suspend fun getWebHandoffSessionStatus(
        @Path("sessionId") sessionId: String,
        @Tag binding: HostBinding,
    ): Response<PersonalWebHandoffSessionStatusDto>
}
