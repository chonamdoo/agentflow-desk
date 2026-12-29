package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.LiveSurfaceFrame
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTarget
import com.agentflow.mobile.core.model.LiveSurfaceTicket

class LiveSurfaceHttpException(
    val statusCode: Int,
    override val message: String,
    val code: String? = null,
    val reason: String? = null,
) : IllegalStateException(message)

interface LiveSurfaceStreamSession {
    fun claimControl(expectedEpoch: Long): Boolean
    fun releaseControl(controlEpoch: Long): Boolean
    fun sendInput(controlEpoch: Long, action: LiveSurfaceInputAction): String?
    fun pause(reason: String = "backgrounded"): Boolean
    fun resume(): Boolean
    fun sendFrameAck(generation: Long, frameSeq: Long): Boolean = false
    fun close(reason: String = "user_closed")
}

interface LiveSurfaceEventListener {
    fun onConnected()
    fun onReady(
        surfaceId: String,
        state: com.agentflow.mobile.core.model.LiveSurfaceState,
        generation: Long,
        controlEpoch: Long,
        controlOwner: com.agentflow.mobile.core.model.LiveSurfaceControlOwner,
        canControl: Boolean,
        geometry: com.agentflow.mobile.core.model.LiveSurfaceGeometry?,
        actions: com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities? = null,
    )
    fun onStateChanged(
        surfaceId: String,
        state: com.agentflow.mobile.core.model.LiveSurfaceState,
        lastFrameAt: String?,
        reasonCode: String?,
        message: String?,
        generation: Long = 0L,
    )
    fun onControlChanged(
        surfaceId: String,
        controlEpoch: Long,
        controlOwner: com.agentflow.mobile.core.model.LiveSurfaceControlOwner,
        controlOwnerLabel: String?,
        canControl: Boolean,
    )
    fun onGeometryChanged(
        surfaceId: String,
        geometry: com.agentflow.mobile.core.model.LiveSurfaceGeometry,
    )
    fun onInputAck(
        inputId: String,
        controlEpoch: Long,
        accepted: Boolean,
    )
    fun onFrame(frame: LiveSurfaceFrame)
    fun onError(code: String, message: String, retryable: Boolean)
    fun onEnded(reasonCode: String?, message: String?)
    fun onDisconnected(reason: String?)
}

interface LiveSurfaceRepository {
    suspend fun listSurfaces(sessionId: String): Result<List<LiveSurfaceSummary>>
    suspend fun createSurface(sessionId: String, kind: LiveSurfaceKind, targetId: String?): Result<LiveSurfaceSummary>
    suspend fun deleteSurface(surfaceId: String): Result<Unit>
    suspend fun listAndroidTargets(): Result<List<LiveSurfaceTarget>>
    suspend fun listIosTargets(): Result<List<LiveSurfaceTarget>> = Result.success(emptyList())
    suspend fun shutdownDevice(kind: LiveSurfaceKind, targetId: String): Result<Unit> =
        Result.failure(UnsupportedOperationException("shutdown not configured"))
    suspend fun issueTicket(surfaceId: String): Result<LiveSurfaceTicket>
    fun openStream(
        ticket: LiveSurfaceTicket,
        listener: LiveSurfaceEventListener,
    ): Result<LiveSurfaceStreamSession>
}
