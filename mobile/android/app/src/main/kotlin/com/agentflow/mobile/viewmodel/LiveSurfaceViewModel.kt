package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.LiveSurfaceConstants
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.LiveSurfaceFrame
import com.agentflow.mobile.core.model.LiveSurfaceFrameHeader
import com.agentflow.mobile.core.model.LiveSurfaceGeometry
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceKey
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.formatLiveSurfaceChipLabel
import com.agentflow.mobile.core.model.validateLiveSurfaceText
import com.agentflow.mobile.core.model.validateNormalizedPoint
import com.agentflow.mobile.domain.repository.LiveSurfaceEventListener
import com.agentflow.mobile.domain.repository.LiveSurfaceRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceStreamSession
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

enum class LiveSurfaceConnectionStatus {
    IDLE,
    CONNECTING,
    CONNECTED,
    RECONNECTING,
    DISCONNECTED,
}

@Immutable
data class LiveSurfaceUiState(
    val sessionId: String? = null,
    val available: Boolean = false,
    val isReadOnly: Boolean = true,
    val surfaces: ImmutableList<LiveSurfaceSummary> = persistentListOf(),
    val activeSurfaceId: String? = null,
    val isOpen: Boolean = false,
    val connectionStatus: LiveSurfaceConnectionStatus = LiveSurfaceConnectionStatus.IDLE,
    val lastFrameAt: String? = null,
    val latestFrameHeader: LiveSurfaceFrameHeader? = null,
    val frameSequence: Long = 0L,
    val textInputOpen: Boolean = false,
    val textInputDraft: String = "",
    val sensitiveRedacted: Boolean = false,
    val errorMessage: String? = null,
    val noticeMessage: String? = null,
    val loading: Boolean = false,
) {
    val activeSurface: LiveSurfaceSummary?
        get() = surfaces.firstOrNull { it.surfaceId == activeSurfaceId } ?: surfaces.firstOrNull()

    val isReconnecting: Boolean
        get() = connectionStatus == LiveSurfaceConnectionStatus.RECONNECTING ||
            activeSurface?.state == LiveSurfaceState.RECONNECTING

    val isDisconnected: Boolean
        get() = connectionStatus == LiveSurfaceConnectionStatus.DISCONNECTED ||
            activeSurface?.state == LiveSurfaceState.ERROR ||
            activeSurface?.state == LiveSurfaceState.ENDED

    val canSendControlInput: Boolean
        get() = activeSurface?.canSendControlInput(
            isReadOnly = isReadOnly,
            isConnected = connectionStatus == LiveSurfaceConnectionStatus.CONNECTED,
        ) == true

    val chipLabel: String
        get() = formatLiveSurfaceChipLabel(
            surfaces = surfaces,
            activeSurface = activeSurface,
            reconnecting = isReconnecting,
            disconnected = isDisconnected,
        )
}

@HiltViewModel
class LiveSurfaceViewModel @Inject constructor(
    private val repository: LiveSurfaceRepository,
) : ViewModel() {
    private val _state = MutableStateFlow(LiveSurfaceUiState())
    val state: StateFlow<LiveSurfaceUiState> = _state.asStateFlow()

    private val _frameBytes = MutableStateFlow<ByteArray?>(null)
    val frameBytes: StateFlow<ByteArray?> = _frameBytes.asStateFlow()

    private var sessionGeneration: Long = 0L
    private var streamGeneration: Long = 0L
    private var activeStream: LiveSurfaceStreamSession? = null
    private var connectJob: Job? = null
    private var reconnectJob: Job? = null
    private var reconnectAttempt: Int = 0
    private var userClosed: Boolean = false

    fun attachSession(sessionId: String, available: Boolean, isReadOnly: Boolean) {
        val cleanSession = sessionId.trim()
        val current = _state.value
        if (current.sessionId == cleanSession && current.available == available) {
            if (current.isReadOnly != isReadOnly) {
                _state.update { it.copy(isReadOnly = isReadOnly) }
            }
            return
        }
        detachSession()
        if (cleanSession.isEmpty() || !available) {
            _state.value = LiveSurfaceUiState(
                sessionId = cleanSession.ifEmpty { null },
                available = available,
                isReadOnly = isReadOnly,
            )
            return
        }
        _state.value = LiveSurfaceUiState(
            sessionId = cleanSession,
            available = true,
            isReadOnly = isReadOnly,
        )
        refreshSurfaces()
    }

    fun updateReadOnly(isReadOnly: Boolean) {
        if (_state.value.isReadOnly != isReadOnly) {
            _state.update { it.copy(isReadOnly = isReadOnly) }
        }
    }

    fun refreshSurfaces() {
        val sid = _state.value.sessionId ?: return
        if (!_state.value.available) return
        val expectedSessionGen = sessionGeneration
        _state.update { it.copy(loading = true, errorMessage = null) }
        viewModelScope.launch {
            repository.listSurfaces(sid)
                .onSuccess { list ->
                    if (sessionGeneration != expectedSessionGen) return@onSuccess
                    _state.update { current ->
                        val nextActiveId = current.activeSurfaceId?.takeIf { id ->
                            list.any { it.surfaceId == id }
                        } ?: list.firstOrNull()?.surfaceId
                        current.copy(
                            surfaces = list.toImmutableList(),
                            activeSurfaceId = nextActiveId,
                            loading = false,
                        )
                    }
                }
                .onFailure { err ->
                    if (sessionGeneration != expectedSessionGen) return@onFailure
                    _state.update { it.copy(loading = false, errorMessage = err.message) }
                }
        }
    }

    fun openOverlay(surfaceId: String? = null) {
        val current = _state.value
        val targetId = surfaceId?.takeIf { id -> current.surfaces.any { it.surfaceId == id } }
            ?: current.activeSurfaceId
            ?: current.surfaces.firstOrNull()?.surfaceId
            ?: return
        userClosed = false
        reconnectAttempt = 0
        _state.update {
            it.copy(
                activeSurfaceId = targetId,
                isOpen = true,
                textInputOpen = false,
                errorMessage = null,
                noticeMessage = null,
            )
        }
        startStream(targetId)
    }

    fun switchSurface(surfaceId: String) {
        val current = _state.value
        if (current.surfaces.none { it.surfaceId == surfaceId }) return
        if (current.activeSurfaceId == surfaceId && current.isOpen) return
        closeStreamOnly()
        _frameBytes.value = null
        reconnectAttempt = 0
        userClosed = false
        _state.update {
            it.copy(
                activeSurfaceId = surfaceId,
                isOpen = true,
                latestFrameHeader = null,
                sensitiveRedacted = false,
                textInputOpen = false,
                errorMessage = null,
                noticeMessage = null,
            )
        }
        startStream(surfaceId)
    }

    fun closeOverlay() {
        userClosed = true
        closeStreamOnly()
        _frameBytes.value = null
        _state.update {
            it.copy(
                isOpen = false,
                connectionStatus = LiveSurfaceConnectionStatus.IDLE,
                textInputOpen = false,
                latestFrameHeader = null,
                sensitiveRedacted = false,
                errorMessage = null,
            )
        }
    }

    fun reconnect() {
        val targetId = _state.value.activeSurfaceId ?: return
        userClosed = false
        reconnectAttempt = 0
        _state.update { it.copy(errorMessage = null, noticeMessage = null) }
        startStream(targetId)
    }

    fun claimControl() {
        val active = _state.value.activeSurface ?: return
        if (_state.value.isReadOnly || !active.canControl ||
            _state.value.connectionStatus != LiveSurfaceConnectionStatus.CONNECTED
        ) {
            return
        }
        val sent = activeStream?.claimControl(active.controlEpoch) == true
        if (!sent) {
            _state.update { it.copy(errorMessage = "제어권을 넘겨받지 못했어요.") }
        }
    }

    fun releaseControl() {
        val active = _state.value.activeSurface ?: return
        if (_state.value.isReadOnly || active.controlOwner != LiveSurfaceControlOwner.USER) return
        activeStream?.releaseControl(active.controlEpoch)
    }

    fun sendTap(x: Double, y: Double) {
        val active = _state.value.activeSurface ?: return
        if (!_state.value.canSendControlInput || !validateNormalizedPoint(x, y)) return
        val sent = activeStream?.sendInput(active.controlEpoch, LiveSurfaceInputAction.Tap(x, y)) == true
        if (!sent) {
            _state.update { it.copy(errorMessage = "화면 터치를 보내지 못했어요.") }
        }
    }

    fun sendSwipe(startX: Double, startY: Double, endX: Double, endY: Double, durationMs: Int = 250) {
        val active = _state.value.activeSurface ?: return
        if (!_state.value.canSendControlInput ||
            !validateNormalizedPoint(startX, startY) ||
            !validateNormalizedPoint(endX, endY)
        ) {
            return
        }
        val sent = activeStream?.sendInput(
            active.controlEpoch,
            LiveSurfaceInputAction.Swipe(startX, startY, endX, endY, durationMs),
        ) == true
        if (!sent) {
            _state.update { it.copy(errorMessage = "화면 밀기를 보내지 못했어요.") }
        }
    }

    fun sendKey(key: LiveSurfaceKey) {
        val active = _state.value.activeSurface ?: return
        if (!_state.value.canSendControlInput) return
        if (key == LiveSurfaceKey.BACK && !active.kind.supportsBackButton) return
        val sent = activeStream?.sendInput(active.controlEpoch, LiveSurfaceInputAction.Key(key)) == true
        if (!sent) {
            _state.update { it.copy(errorMessage = "키 입력을 보내지 못했어요.") }
        }
    }

    fun setTextInputOpen(open: Boolean) {
        if (open && !_state.value.canSendControlInput) return
        _state.update { it.copy(textInputOpen = open, errorMessage = null) }
    }

    fun editTextDraft(value: String) {
        _state.update { it.copy(textInputDraft = value, errorMessage = null) }
    }

    fun submitTextInput(isComposing: Boolean = false) {
        val active = _state.value.activeSurface ?: return
        if (!_state.value.canSendControlInput) return
        val text = _state.value.textInputDraft
        val validationError = validateLiveSurfaceText(text, isComposing)
        if (validationError != null) {
            _state.update { it.copy(errorMessage = validationError) }
            return
        }
        val sent = activeStream?.sendInput(
            active.controlEpoch,
            LiveSurfaceInputAction.Text(text = text, composing = false),
        ) == true
        if (sent) {
            _state.update {
                it.copy(
                    textInputDraft = "",
                    noticeMessage = "글자를 보냈어요.",
                    errorMessage = null,
                )
            }
        } else {
            _state.update { it.copy(errorMessage = "글자를 보내지 못했어요. 다시 시도해 주세요.") }
        }
    }

    fun reportScreenshotResult(saved: Boolean) {
        _state.update {
            if (saved) {
                it.copy(noticeMessage = "화면을 복사했어요.", errorMessage = null)
            } else {
                it.copy(errorMessage = "저장할 화면이 아직 없어요.")
            }
        }
    }

    fun detachSession() {
        sessionGeneration += 1L
        userClosed = true
        closeStreamOnly()
        _frameBytes.value = null
        _state.value = LiveSurfaceUiState()
    }

    override fun onCleared() {
        detachSession()
        super.onCleared()
    }

    private fun startStream(surfaceId: String) {
        closeStreamOnly()
        val expectedSessionGen = sessionGeneration
        val expectedStreamGen = ++streamGeneration
        _state.update {
            it.copy(
                connectionStatus = if (reconnectAttempt > 0) {
                    LiveSurfaceConnectionStatus.RECONNECTING
                } else {
                    LiveSurfaceConnectionStatus.CONNECTING
                },
            )
        }
        connectJob = viewModelScope.launch {
            val ticket = repository.issueTicket(surfaceId).getOrElse { err ->
                if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                scheduleReconnect(surfaceId, err.message ?: "실행 화면에 연결하지 못했어요.")
                return@launch
            }
            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
            val streamResult = repository.openStream(
                ticket = ticket,
                listener = object : LiveSurfaceEventListener {
                    override fun onConnected() {
                        if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return
                        reconnectAttempt = 0
                        _state.update {
                            it.copy(
                                connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
                                errorMessage = null,
                            )
                        }
                    }

                    override fun onReady(
                        surfaceId: String,
                        state: LiveSurfaceState,
                        generation: Long,
                        controlEpoch: Long,
                        controlOwner: LiveSurfaceControlOwner,
                        canControl: Boolean,
                        geometry: LiveSurfaceGeometry?,
                    ) {
                        if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return
                        reconnectAttempt = 0
                        updateSurface(surfaceId) { current ->
                            current.copy(
                                state = state,
                                generation = generation,
                                controlEpoch = controlEpoch,
                                controlOwner = controlOwner,
                                canControl = canControl,
                                geometry = geometry ?: current.geometry,
                            )
                        }
                        _state.update {
                            it.copy(
                                connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
                                sensitiveRedacted = false,
                                errorMessage = null,
                            )
                        }
                    }

                    override fun onStateChanged(
                        surfaceId: String,
                        state: LiveSurfaceState,
                        lastFrameAt: String?,
                        reasonCode: String?,
                        message: String?,
                    ) {
                        if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return
                        val redacted = reasonCode == LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN
                        updateSurface(surfaceId) { current ->
                            current.copy(
                                state = state,
                                lastFrameAt = lastFrameAt ?: current.lastFrameAt,
                                reasonCode = reasonCode,
                                message = message,
                            )
                        }
                        _state.update {
                            it.copy(
                                lastFrameAt = lastFrameAt ?: it.lastFrameAt,
                                sensitiveRedacted = redacted,
                                errorMessage = if (state == LiveSurfaceState.ERROR) message else it.errorMessage,
                            )
                        }
                    }

                    override fun onControlChanged(
                        surfaceId: String,
                        controlEpoch: Long,
                        controlOwner: LiveSurfaceControlOwner,
                        controlOwnerLabel: String?,
                        canControl: Boolean,
                    ) {
                        if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return
                        updateSurface(surfaceId) { current ->
                            current.copy(
                                controlEpoch = controlEpoch,
                                controlOwner = controlOwner,
                                controlOwnerLabel = controlOwnerLabel,
                                canControl = canControl,
                            )
                        }
                    }

                    override fun onGeometryChanged(surfaceId: String, geometry: LiveSurfaceGeometry) {
                        if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return
                        updateSurface(surfaceId) { it.copy(geometry = geometry) }
                    }

                    override fun onFrame(frame: LiveSurfaceFrame) {
                        if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return
                        _frameBytes.value = frame.payload
                        _state.update {
                            it.copy(
                                latestFrameHeader = frame.header,
                                frameSequence = frame.header.frameSeq,
                                sensitiveRedacted = false,
                            )
                        }
                    }

                    override fun onError(code: String, message: String, retryable: Boolean) {
                        if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return
                        _state.update {
                            it.copy(
                                sensitiveRedacted = it.sensitiveRedacted ||
                                    code == LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN,
                                errorMessage = when (code) {
                                    LiveSurfaceConstants.ERROR_STALE_CONTROL_EPOCH ->
                                        "제어권이 바뀌었어요. 다시 넘겨받은 뒤 조작해 주세요."
                                    LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN ->
                                        "민감한 화면이라 잠시 가렸어요."
                                    else -> message.ifBlank { "실행 화면 오류가 발생했어요." }
                                },
                            )
                        }
                    }

                    override fun onEnded(reasonCode: String?, message: String?) {
                        if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return
                        activeStream = null
                        _state.update {
                            it.copy(
                                connectionStatus = LiveSurfaceConnectionStatus.DISCONNECTED,
                                errorMessage = message ?: "실행 화면이 종료됐어요.",
                            )
                        }
                    }

                    override fun onDisconnected(reason: String?) {
                        if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return
                        activeStream = null
                        scheduleReconnect(surfaceId, reason ?: "연결이 끊겼어요.")
                    }
                },
            )
            streamResult.onSuccess { session ->
                if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) {
                    session.close("stale_session")
                } else {
                    activeStream = session
                }
            }.onFailure { err ->
                if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                scheduleReconnect(surfaceId, err.message ?: "실행 화면 스트림을 열지 못했어요.")
            }
        }
    }

    private fun scheduleReconnect(surfaceId: String, reason: String) {
        if (userClosed || !_state.value.isOpen) {
            _state.update { it.copy(connectionStatus = LiveSurfaceConnectionStatus.DISCONNECTED) }
            return
        }
        val attempt = reconnectAttempt
        if (attempt >= MAX_RECONNECT_ATTEMPTS) {
            _state.update {
                it.copy(
                    connectionStatus = LiveSurfaceConnectionStatus.DISCONNECTED,
                    errorMessage = reason,
                )
            }
            return
        }
        reconnectAttempt = attempt + 1
        val delayMs = (BASE_RECONNECT_DELAY_MS shl attempt.coerceAtMost(4)).coerceAtMost(MAX_RECONNECT_DELAY_MS)
        val expectedSessionGen = sessionGeneration
        val expectedStreamGen = streamGeneration
        _state.update {
            it.copy(
                connectionStatus = LiveSurfaceConnectionStatus.RECONNECTING,
                errorMessage = reason,
            )
        }
        reconnectJob?.cancel()
        reconnectJob = viewModelScope.launch {
            delay(delayMs)
            if (isCurrentStream(expectedSessionGen, expectedStreamGen) && !userClosed && _state.value.isOpen) {
                startStream(surfaceId)
            }
        }
    }

    private fun isCurrentStream(expectedSessionGen: Long, expectedStreamGen: Long): Boolean =
        sessionGeneration == expectedSessionGen && streamGeneration == expectedStreamGen

    private fun updateSurface(
        surfaceId: String,
        transform: (LiveSurfaceSummary) -> LiveSurfaceSummary,
    ) {
        _state.update { current ->
            current.copy(
                surfaces = current.surfaces.map { item ->
                    if (item.surfaceId == surfaceId) transform(item) else item
                }.toImmutableList(),
            )
        }
    }

    private fun closeStreamOnly() {
        streamGeneration += 1L
        connectJob?.cancel()
        connectJob = null
        reconnectJob?.cancel()
        reconnectJob = null
        activeStream?.close("user_closed")
        activeStream = null
    }

    companion object {
        const val BASE_RECONNECT_DELAY_MS: Long = 1_000L
        const val MAX_RECONNECT_DELAY_MS: Long = 15_000L
        const val MAX_RECONNECT_ATTEMPTS: Int = 5
    }
}
