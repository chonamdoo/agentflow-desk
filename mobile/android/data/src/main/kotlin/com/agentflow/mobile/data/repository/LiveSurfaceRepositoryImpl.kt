package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceConstants
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.LiveSurfaceFrame
import com.agentflow.mobile.core.model.LiveSurfaceGeometry
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTarget
import com.agentflow.mobile.core.model.LiveSurfaceTicket
import com.agentflow.mobile.core.network.api.CreateLiveSurfaceRequestDto
import com.agentflow.mobile.core.network.api.LiveSurfaceApi
import com.agentflow.mobile.core.network.api.LiveSurfaceSummaryDto
import com.agentflow.mobile.core.network.api.LiveSurfaceTicketResponseDto
import com.agentflow.mobile.core.network.realtime.LiveSurfaceServerEvent
import com.agentflow.mobile.core.network.realtime.LiveSurfaceStreamListener
import com.agentflow.mobile.core.network.realtime.LiveSurfaceWsClient
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.LiveSurfaceEventListener
import com.agentflow.mobile.domain.repository.LiveSurfaceHttpException
import com.agentflow.mobile.domain.repository.LiveSurfaceRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceStreamSession
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import retrofit2.Response

@Singleton
class LiveSurfaceRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: LiveSurfaceApi,
    private val wsClient: LiveSurfaceWsClient,
) : LiveSurfaceRepository {

    override suspend fun listSurfaces(sessionId: String): Result<List<LiveSurfaceSummary>> = runCatchingSuspend {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
        val response = api.listSurfaces(sessionId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw httpFailure(response, "실행 화면 목록을 불러오지 못했습니다")
        }
        body.surfaces.map(::mapSummary)
    }

    override suspend fun createSurface(
        sessionId: String,
        kind: LiveSurfaceKind,
        targetId: String?,
    ): Result<LiveSurfaceSummary> = runCatchingSuspend {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
        val response = api.createSurface(
            sessionId,
            CreateLiveSurfaceRequestDto(
                kind = kind.wire,
                targetId = targetId,
                viewerMode = LiveSurfaceConstants.VIEWER_MODE,
                maxFps = LiveSurfaceConstants.MAX_FPS,
            ),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null || body.surfaceId.isBlank()) {
            throw httpFailure(response, "실행 화면을 열지 못했습니다")
        }
        mapSummary(body)
    }

    override suspend fun deleteSurface(surfaceId: String): Result<Unit> = runCatchingSuspend {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
        val response = api.deleteSurface(surfaceId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (!response.isSuccessful) throw httpFailure(response, "실행 화면을 닫지 못했습니다")
    }

    override suspend fun listAndroidTargets(): Result<List<LiveSurfaceTarget>> = runCatchingSuspend {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
        val response = api.listMobileDevices()
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw httpFailure(response, "Android 에뮬레이터 목록을 불러오지 못했습니다")
        }
        body.devices
            .mapNotNull { device ->
                if (device.platform != LiveSurfaceKind.ANDROID.wire) return@mapNotNull null
                val id = device.deviceId
                when {
                    device.state == ANDROID_READY_STATE && id.startsWith(ANDROID_EMULATOR_PREFIX) ->
                        LiveSurfaceTarget(
                            id = id,
                            name = device.name.ifBlank { id },
                            isStopped = false,
                        )
                    device.state == ANDROID_STOPPED_STATE &&
                        id.startsWith(ANDROID_AVD_PREFIX) &&
                        isValidAvdName(id.removePrefix(ANDROID_AVD_PREFIX)) ->
                        LiveSurfaceTarget(
                            id = id,
                            name = device.name.ifBlank { id.removePrefix(ANDROID_AVD_PREFIX) },
                            isStopped = true,
                            canBoot = device.canBoot,
                            bootBlockedReason = device.bootBlockedReason,
                        )
                    else -> null
                }
            }
            .distinctBy { it.id }
            .sortedBy { it.isStopped }
    }

    override suspend fun listIosTargets(): Result<List<LiveSurfaceTarget>> = runCatchingSuspend {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
        val response = api.listMobileDevices()
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw httpFailure(response, "iOS 시뮬레이터 목록을 불러오지 못했습니다")
        }
        body.devices
            .filter {
                it.platform == LiveSurfaceKind.IOS.wire &&
                    it.state.equals(IOS_BOOTED_STATE, ignoreCase = true) &&
                    IOS_UDID_REGEX.matches(it.deviceId)
            }
            .map { LiveSurfaceTarget(id = it.deviceId, name = it.name.ifBlank { it.deviceId }, isStopped = false) }
            .distinctBy { it.id }
    }

    override suspend fun shutdownDevice(kind: LiveSurfaceKind, targetId: String): Result<Unit> = runCatchingSuspend {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
        val allowed = (kind == LiveSurfaceKind.ANDROID && targetId.startsWith(ANDROID_EMULATOR_PREFIX)) ||
            (kind == LiveSurfaceKind.IOS && IOS_UDID_REGEX.matches(targetId))
        if (!allowed) {
            throw LiveSurfaceHttpException(
                statusCode = 400,
                message = "이 대상은 전원 종료를 지원하지 않습니다",
                code = "invalid_target_id",
            )
        }
        val response = api.shutdownMobileDevice(kind.wire, targetId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (!response.isSuccessful) throw httpFailure(response, "기기 전원을 끄지 못했습니다")
    }

    override suspend fun issueTicket(surfaceId: String): Result<LiveSurfaceTicket> = runCatchingSuspend {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
        val response = api.issueTicket(surfaceId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw httpFailure(response, "실행 화면 연결 표를 발급하지 못했습니다")
        }
        mapTicket(body, surfaceId)
    }

    override fun openStream(
        ticket: LiveSurfaceTicket,
        listener: LiveSurfaceEventListener,
    ): Result<LiveSurfaceStreamSession> {
        val active = hostRepository.activeProfile.value ?: return Result.failure(HostNotConnectedException())
        if (ticket.ticketScope != LiveSurfaceConstants.TICKET_SCOPE || ticket.ticket.isBlank()) {
            return Result.failure(IllegalArgumentException("유효하지 않은 실행 화면 연결 표입니다."))
        }
        val handle = wsClient.connect(
            baseUrl = active.baseUrl,
            ticket = ticket,
            autoAckFrames = false,
            listener = object : LiveSurfaceStreamListener {
                override fun onOpen() = listener.onConnected()
                override fun onEvent(event: LiveSurfaceServerEvent) {
                    when (event) {
                        is LiveSurfaceServerEvent.Ready -> listener.onReady(
                            surfaceId = event.surfaceId,
                            state = event.state,
                            generation = event.generation,
                            controlEpoch = event.controlEpoch,
                            controlOwner = event.controlOwner,
                            canControl = event.canControl,
                            geometry = event.geometry,
                            actions = event.actions,
                        )
                        is LiveSurfaceServerEvent.StateChanged -> listener.onStateChanged(
                            surfaceId = event.surfaceId,
                            state = event.state,
                            lastFrameAt = event.lastFrameAt,
                            reasonCode = event.reasonCode,
                            message = event.message,
                            generation = event.generation,
                        )
                        is LiveSurfaceServerEvent.ControlChanged -> listener.onControlChanged(
                            surfaceId = event.surfaceId,
                            controlEpoch = event.controlEpoch,
                            controlOwner = event.controlOwner,
                            controlOwnerLabel = event.controlOwnerLabel,
                            canControl = event.canControl,
                        )
                        is LiveSurfaceServerEvent.GeometryChanged -> listener.onGeometryChanged(
                            surfaceId = event.surfaceId,
                            geometry = event.geometry,
                        )
                        is LiveSurfaceServerEvent.InputAck -> listener.onInputAck(
                            inputId = event.inputId,
                            controlEpoch = event.controlEpoch,
                            accepted = event.accepted,
                        )
                        is LiveSurfaceServerEvent.ErrorEvent -> listener.onError(
                            code = event.code,
                            message = event.message,
                            retryable = event.retryable,
                        )
                        is LiveSurfaceServerEvent.Ended -> listener.onEnded(
                            reasonCode = event.reasonCode,
                            message = event.message,
                        )
                    }
                }
                override fun onFrame(frame: LiveSurfaceFrame) = listener.onFrame(frame)
                override fun onClosed(reason: String?) = listener.onDisconnected(reason)
                override fun onFailure(error: Throwable) = listener.onDisconnected(error.message)
            },
        )
        return Result.success(
            object : LiveSurfaceStreamSession {
                override fun claimControl(expectedEpoch: Long): Boolean = handle.claimControl(expectedEpoch)
                override fun releaseControl(controlEpoch: Long): Boolean = handle.releaseControl(controlEpoch)
                override fun sendInput(controlEpoch: Long, action: LiveSurfaceInputAction): String? =
                    handle.sendInput(controlEpoch, action)
                override fun pause(reason: String): Boolean = handle.pause(reason)
                override fun resume(): Boolean = handle.resume()
                override fun sendFrameAck(generation: Long, frameSeq: Long): Boolean =
                    handle.sendFrameAck(generation, frameSeq)
                override fun close(reason: String) = handle.close(reason)
            },
        )
    }

    private fun httpFailure(response: Response<*>, fallback: String): LiveSurfaceHttpException {
        val detail = parseApiError(response.errorBody()?.string())
        return LiveSurfaceHttpException(
            statusCode = response.code(),
            message = "$fallback (HTTP ${response.code()})",
            code = detail?.code?.trim()?.lowercase()?.takeIf { it.isNotEmpty() },
            reason = detail?.reason?.trim()?.lowercase()?.takeIf { it.isNotEmpty() },
        )
    }

    private fun mapSummary(dto: LiveSurfaceSummaryDto): LiveSurfaceSummary = LiveSurfaceSummary(
        surfaceId = dto.surfaceId,
        sessionId = dto.sessionId,
        kind = LiveSurfaceKind.fromWire(dto.kind),
        state = LiveSurfaceState.fromWire(dto.state),
        displayName = dto.displayName.ifBlank { dto.surfaceId },
        subtitle = dto.subtitle,
        actions = LiveSurfaceActionCapabilities(
            tap = dto.actions.tap,
            swipe = dto.actions.swipe,
            unicodeText = dto.actions.unicodeText,
            home = dto.actions.home,
            back = dto.actions.back,
            enter = dto.actions.enter,
        ),
        controlEpoch = dto.controlEpoch,
        controlOwner = LiveSurfaceControlOwner.fromWire(dto.controlOwner),
        controlOwnerLabel = dto.controlOwnerLabel,
        canControl = dto.canControl,
        geometry = dto.geometry?.let { LiveSurfaceGeometry(it.width, it.height, it.rotationDeg) }
            ?.takeIf { it.isValid },
        lastFrameAt = dto.lastFrameAt,
        activeViewers = dto.activeViewers,
        generation = dto.generation,
        reasonCode = dto.reasonCode,
        message = dto.message,
    )

    private fun mapTicket(dto: LiveSurfaceTicketResponseDto, expectedSurfaceId: String): LiveSurfaceTicket {
        if (dto.ticketScope != LiveSurfaceConstants.TICKET_SCOPE) {
            throw IllegalStateException("연결 표 권한 범위가 올바르지 않습니다.")
        }
        if (dto.surfaceId != expectedSurfaceId || dto.ticket.isBlank()) {
            throw IllegalStateException("연결 표 응답이 올바르지 않습니다.")
        }
        return LiveSurfaceTicket(
            surfaceId = dto.surfaceId,
            ticket = dto.ticket,
            wsPath = dto.wsPath,
            expiresAt = dto.expiresAt,
            ttlSecs = dto.ttlSecs,
            ticketScope = dto.ticketScope,
            canControl = dto.canControl,
        )
    }

    private inline fun <T> runCatchingSuspend(block: () -> T): Result<T> = try {
        Result.success(block())
    } catch (ce: CancellationException) {
        throw ce
    } catch (t: Throwable) {
        Result.failure(t)
    }

    private fun isValidAvdName(name: String): Boolean {
        if (name.isEmpty() || name.length > MAX_AVD_NAME_LENGTH) return false
        val first = name[0]
        if (!isAsciiAlphaNumeric(first)) return false
        return name.all { isAsciiAlphaNumeric(it) || it == '-' || it == '_' || it == '.' }
    }

    private fun isAsciiAlphaNumeric(ch: Char): Boolean =
        ch in '0'..'9' || ch in 'A'..'Z' || ch in 'a'..'z'

    private companion object {
        const val ANDROID_READY_STATE = "device"
        const val ANDROID_STOPPED_STATE = "stopped"
        const val IOS_BOOTED_STATE = "booted"
        const val ANDROID_EMULATOR_PREFIX = "emulator-"
        const val ANDROID_AVD_PREFIX = "avd:"
        const val MAX_AVD_NAME_LENGTH = 128
        val IOS_UDID_REGEX = Regex("^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$")
    }
}
