package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.LiveSurfaceFrame
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTicket

interface LiveSurfaceStreamSession {
    fun claimControl(expectedEpoch: Long): Boolean
    fun releaseControl(controlEpoch: Long): Boolean
    fun sendInput(controlEpoch: Long, action: LiveSurfaceInputAction): Boolean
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
    )
    fun onStateChanged(
        surfaceId: String,
        state: com.agentflow.mobile.core.model.LiveSurfaceState,
        lastFrameAt: String?,
        reasonCode: String?,
        message: String?,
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
    fun onFrame(frame: LiveSurfaceFrame)
    fun onError(code: String, message: String, retryable: Boolean)
    fun onEnded(reasonCode: String?, message: String?)
    fun onDisconnected(reason: String?)
}

interface LiveSurfaceRepository {
    suspend fun listSurfaces(sessionId: String): Result<List<LiveSurfaceSummary>>
    suspend fun issueTicket(surfaceId: String): Result<LiveSurfaceTicket>
    fun openStream(
        ticket: LiveSurfaceTicket,
        listener: LiveSurfaceEventListener,
    ): Result<LiveSurfaceStreamSession>
}
