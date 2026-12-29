package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import kotlinx.serialization.Serializable
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.DELETE
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Path

@Serializable
data class LiveSurfaceActionCapabilitiesDto(
    val tap: Boolean = false,
    val swipe: Boolean = false,
    val unicodeText: Boolean = false,
    val home: Boolean = false,
    val back: Boolean = false,
    val enter: Boolean = false,
)

@Serializable
data class LiveSurfaceGeometryDto(
    val width: Int = 0,
    val height: Int = 0,
    val rotationDeg: Int = 0,
)

@Serializable
data class LiveSurfaceSummaryDto(
    val surfaceId: String = "",
    val sessionId: String = "",
    val kind: String = "unknown",
    val state: String = "unknown",
    val displayName: String = "",
    val subtitle: String? = null,
    val actions: LiveSurfaceActionCapabilitiesDto = LiveSurfaceActionCapabilitiesDto(),
    val controlEpoch: Long = 0L,
    val controlOwner: String = "none",
    val controlOwnerLabel: String? = null,
    val canControl: Boolean = false,
    val geometry: LiveSurfaceGeometryDto? = null,
    val lastFrameAt: String? = null,
    val activeViewers: Int = 0,
    val generation: Long = 0L,
    val reasonCode: String? = null,
    val message: String? = null,
)

@Serializable
data class LiveSurfaceListResponseDto(
    val surfaces: List<LiveSurfaceSummaryDto> = emptyList(),
    val mobileSingleSurfaceEnforced: Boolean = true,
)

@Serializable
data class LiveSurfaceTicketResponseDto(
    val surfaceId: String = "",
    val ticket: String = "",
    val wsPath: String = "",
    val expiresAt: String = "",
    val ttlSecs: Long = 0L,
    val ticketScope: String = "",
    val canControl: Boolean = false,
)

@Serializable
data class CreateLiveSurfaceRequestDto(
    val kind: String,
    val targetId: String? = null,
    val viewerMode: String,
    val maxFps: Int,
)

@Serializable
data class MobileDeviceDto(
    val platform: String = "",
    val deviceId: String = "",
    val name: String = "",
    val state: String = "",
    val canBoot: Boolean? = null,
    val bootBlockedReason: String? = null,
)

@Serializable
data class MobileDeviceListResponseDto(
    val devices: List<MobileDeviceDto> = emptyList(),
)

interface LiveSurfaceApi {
    @GET("/api/sessions/{sessionId}/live-surfaces")
    suspend fun listSurfaces(
        @Path("sessionId") sessionId: String,
    ): Response<LiveSurfaceListResponseDto>

    @POST("/api/sessions/{sessionId}/live-surfaces")
    suspend fun createSurface(
        @Path("sessionId") sessionId: String,
        @Body body: CreateLiveSurfaceRequestDto,
    ): Response<LiveSurfaceSummaryDto>

    @DELETE("/api/live-surfaces/{surfaceId}")
    suspend fun deleteSurface(
        @Path("surfaceId") surfaceId: String,
    ): Response<Unit>

    @GET("/api/qa/mobile/devices")
    suspend fun listMobileDevices(): Response<MobileDeviceListResponseDto>

    @POST("/api/qa/mobile/devices/{platform}/{deviceId}/shutdown")
    suspend fun shutdownMobileDevice(
        @Path("platform") platform: String,
        @Path("deviceId") deviceId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<Unit>

    @POST("/api/live-surfaces/{surfaceId}/ticket")
    suspend fun issueTicket(
        @Path("surfaceId") surfaceId: String,
        @Body body: EmptyJsonBodyDto = EmptyJsonBodyDto(),
    ): Response<LiveSurfaceTicketResponseDto>
}
