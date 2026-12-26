package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities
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
import com.agentflow.mobile.domain.repository.LiveSurfaceHttpException
import com.agentflow.mobile.domain.repository.LiveSurfaceRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceStreamSession
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import dagger.hilt.android.lifecycle.HiltViewModel
import java.time.Instant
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
    val holdsLocalControlLease: Boolean = false,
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
            holdsLocalControlLease = holdsLocalControlLease,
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
    private var idleRefreshJob: Job? = null
    private var reconnectAttempt: Int = 0
    private var userClosed: Boolean = false
    private var isAppBackgrounded: Boolean = false
    private var pendingControlClaim: Boolean = false
    private var pendingControlAction: PendingControlAction? = null
    private var pendingTextInput: Pair<String, String>? = null

    private sealed interface PendingControlAction {
        data class Key(val key: LiveSurfaceKey) : PendingControlAction
        data object OpenTextInput : PendingControlAction
    }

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

    fun refreshSurfaces(preserveError: Boolean = false) {
        val sid = _state.value.sessionId ?: return
        if (!_state.value.available) return
        val expectedSessionGen = sessionGeneration
        _state.update { it.copy(loading = true, errorMessage = if (preserveError) it.errorMessage else null) }
        viewModelScope.launch {
            repository.listSurfaces(sid)
                .onSuccess { list ->
                    if (sessionGeneration != expectedSessionGen) return@onSuccess
                    _state.update { current ->
                        val merged = if (current.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED) {
                            list.map { incoming ->
                                val existing = current.surfaces.firstOrNull {
                                    it.surfaceId == incoming.surfaceId && it.surfaceId == current.activeSurfaceId
                                }
                                if (existing != null) {
                                    incoming.copy(
                                        controlEpoch = existing.controlEpoch,
                                        controlOwner = existing.controlOwner,
                                        controlOwnerLabel = existing.controlOwnerLabel,
                                        canControl = existing.canControl,
                                        generation = maxOf(existing.generation, incoming.generation),
                                    )
                                } else {
                                    incoming
                                }
                            }
                        } else {
                            list
                        }
                        val nextActiveId = current.activeSurfaceId?.takeIf { id ->
                            merged.any { it.surfaceId == id }
                        } ?: merged.firstOrNull()?.surfaceId
                        val activeChanged = current.activeSurfaceId != nextActiveId
                        val activeBefore = current.activeSurface
                        val activeAfter = merged.firstOrNull { it.surfaceId == nextActiveId } ?: merged.firstOrNull()
                        val keepLease = current.holdsLocalControlLease &&
                            activeBefore != null &&
                            activeAfter != null &&
                            activeBefore.surfaceId == activeAfter.surfaceId &&
                            activeBefore.controlEpoch == activeAfter.controlEpoch &&
                            activeAfter.controlOwner == LiveSurfaceControlOwner.USER &&
                            activeAfter.canControl
                        current.copy(
                            surfaces = merged.toImmutableList(),
                            activeSurfaceId = nextActiveId,
                            holdsLocalControlLease = keepLease,
                            textInputOpen = if (activeChanged || !keepLease) false else current.textInputOpen,
                            textInputDraft = if (activeChanged || !keepLease) "" else current.textInputDraft,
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
        idleRefreshJob?.cancel()
        idleRefreshJob = null
        userClosed = false
        reconnectAttempt = 0
        pendingControlClaim = false
        pendingControlAction = null
        pendingTextInput = null
        val surfaceChanged = current.activeSurfaceId != targetId
        _state.update {
            it.copy(
                activeSurfaceId = targetId,
                isOpen = true,
                textInputOpen = false,
                textInputDraft = if (surfaceChanged) "" else it.textInputDraft,
                holdsLocalControlLease = false,
                errorMessage = null,
                noticeMessage = null,
            )
        }
        refreshSurfaces()
        startStream(targetId)
    }

    fun switchSurface(surfaceId: String) {
        val current = _state.value
        if (current.surfaces.none { it.surfaceId == surfaceId }) return
        if (current.activeSurfaceId == surfaceId && current.isOpen) return
        idleRefreshJob?.cancel()
        idleRefreshJob = null
        closeStreamOnly()
        _frameBytes.value = null
        reconnectAttempt = 0
        userClosed = false
        pendingControlClaim = false
        pendingControlAction = null
        pendingTextInput = null
        _state.update {
            it.copy(
                activeSurfaceId = surfaceId,
                isOpen = true,
                latestFrameHeader = null,
                sensitiveRedacted = false,
                holdsLocalControlLease = false,
                textInputOpen = false,
                textInputDraft = "",
                errorMessage = null,
                noticeMessage = null,
            )
        }
        startStream(surfaceId)
    }

    fun closeOverlay() {
        userClosed = true
        pendingControlClaim = false
        pendingControlAction = null
        pendingTextInput = null
        closeStreamOnly()
        _frameBytes.value = null
        _state.update {
            it.copy(
                isOpen = false,
                connectionStatus = LiveSurfaceConnectionStatus.IDLE,
                textInputOpen = false,
                latestFrameHeader = null,
                sensitiveRedacted = false,
                holdsLocalControlLease = false,
                errorMessage = null,
            )
        }
        refreshSurfaces()
        val expectedSessionGen = sessionGeneration
        idleRefreshJob?.cancel()
        idleRefreshJob = viewModelScope.launch {
            delay(IDLE_DELETE_REFRESH_DELAY_MS)
            if (sessionGeneration == expectedSessionGen && !_state.value.isOpen) {
                refreshSurfaces()
            }
        }
    }

    fun onAppBackgrounded() {
        isAppBackgrounded = true
        reconnectJob?.cancel()
        reconnectJob = null
        activeStream?.pause("backgrounded")
    }

    fun onAppForegrounded() {
        isAppBackgrounded = false
        refreshSurfaces()
        val current = _state.value
        if (current.isOpen && current.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED) {
            activeStream?.resume()
        } else if (
            current.isOpen &&
            !userClosed &&
            current.connectionStatus == LiveSurfaceConnectionStatus.RECONNECTING &&
            reconnectJob == null &&
            activeStream == null
        ) {
            current.activeSurfaceId?.let { startStream(it) }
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
        if (pendingControlClaim || _state.value.isReadOnly || !active.canControl ||
            _state.value.connectionStatus != LiveSurfaceConnectionStatus.CONNECTED
        ) {
            return
        }
        pendingControlClaim = true
        val sent = activeStream?.claimControl(active.controlEpoch) == true
        if (!sent) {
            pendingControlClaim = false
            pendingControlAction = null
            _state.update { it.copy(errorMessage = "제어권을 넘겨받지 못했어요.") }
        }
    }

    fun releaseControl() {
        val active = _state.value.activeSurface ?: return
        if (_state.value.isReadOnly || !_state.value.holdsLocalControlLease) return
        pendingControlClaim = false
        pendingControlAction = null
        if (activeStream?.releaseControl(active.controlEpoch) == true) {
            pendingTextInput = null
            _state.update {
                it.copy(
                    holdsLocalControlLease = false,
                    textInputOpen = false,
                    textInputDraft = "",
                )
            }
        }
    }

    fun acknowledgeFrame(generation: Long, frameSeq: Long) {
        activeStream?.sendFrameAck(generation, frameSeq)
    }

    fun sendTap(x: Double, y: Double) {
        val active = _state.value.activeSurface ?: return
        if (_state.value.isReadOnly || !active.canControl || !active.actions.tap ||
            _state.value.connectionStatus != LiveSurfaceConnectionStatus.CONNECTED
        ) {
            return
        }
        if (!_state.value.holdsLocalControlLease || active.controlOwner != LiveSurfaceControlOwner.USER) {
            _state.update { it.copy(noticeMessage = "넘겨받기를 먼저 눌러 주세요.") }
            return
        }
        if (!_state.value.canSendControlInput || !validateNormalizedPoint(x, y)) return
        val sentId = activeStream?.sendInput(active.controlEpoch, LiveSurfaceInputAction.Tap(x, y))
        if (sentId == null) {
            _state.update { it.copy(errorMessage = "화면 터치를 보내지 못했어요.") }
        }
    }

    fun sendSwipe(startX: Double, startY: Double, endX: Double, endY: Double, durationMs: Int = 250) {
        val active = _state.value.activeSurface ?: return
        if (_state.value.isReadOnly || !active.canControl || !active.actions.swipe ||
            _state.value.connectionStatus != LiveSurfaceConnectionStatus.CONNECTED
        ) {
            return
        }
        if (!_state.value.holdsLocalControlLease || active.controlOwner != LiveSurfaceControlOwner.USER) {
            _state.update { it.copy(noticeMessage = "넘겨받기를 먼저 눌러 주세요.") }
            return
        }
        if (!_state.value.canSendControlInput ||
            !validateNormalizedPoint(startX, startY) ||
            !validateNormalizedPoint(endX, endY)
        ) {
            return
        }
        val sentId = activeStream?.sendInput(
            active.controlEpoch,
            LiveSurfaceInputAction.Swipe(startX, startY, endX, endY, durationMs),
        )
        if (sentId == null) {
            _state.update { it.copy(errorMessage = "화면 밀기를 보내지 못했어요.") }
        }
    }

    fun sendKey(key: LiveSurfaceKey) {
        val active = _state.value.activeSurface ?: return
        if (_state.value.isReadOnly || !active.canControl ||
            _state.value.connectionStatus != LiveSurfaceConnectionStatus.CONNECTED
        ) {
            return
        }
        if (key == LiveSurfaceKey.HOME && !active.actions.home) return
        if (key == LiveSurfaceKey.BACK && !active.actions.back) return
        if (!_state.value.holdsLocalControlLease || active.controlOwner != LiveSurfaceControlOwner.USER) {
            pendingControlAction = PendingControlAction.Key(key)
            claimControl()
            return
        }
        if (!_state.value.canSendControlInput) return
        val sentId = activeStream?.sendInput(active.controlEpoch, LiveSurfaceInputAction.Key(key))
        if (sentId == null) {
            _state.update { it.copy(errorMessage = "키 입력을 보내지 못했어요.") }
        }
    }

    fun setTextInputOpen(open: Boolean) {
        if (!open) {
            if (pendingControlAction == PendingControlAction.OpenTextInput) {
                pendingControlAction = null
            }
            _state.update { it.copy(textInputOpen = false, errorMessage = null) }
            return
        }
        val active = _state.value.activeSurface ?: return
        if (_state.value.isReadOnly || !active.canControl || !active.actions.unicodeText ||
            _state.value.connectionStatus != LiveSurfaceConnectionStatus.CONNECTED
        ) {
            return
        }
        if (!_state.value.holdsLocalControlLease || active.controlOwner != LiveSurfaceControlOwner.USER) {
            pendingControlAction = PendingControlAction.OpenTextInput
            claimControl()
            return
        }
        _state.update { it.copy(textInputOpen = true, errorMessage = null) }
    }

    fun editTextDraft(value: String) {
        _state.update { it.copy(textInputDraft = value, errorMessage = null) }
    }

    fun submitTextInput(isComposing: Boolean = false) {
        val active = _state.value.activeSurface ?: return
        if (!_state.value.canSendControlInput || !active.actions.unicodeText) return
        val text = _state.value.textInputDraft
        val validationError = validateLiveSurfaceText(text, isComposing)
        if (validationError != null) {
            _state.update { it.copy(errorMessage = validationError) }
            return
        }
        val inputId = activeStream?.sendInput(
            active.controlEpoch,
            LiveSurfaceInputAction.Text(text = text, composing = false),
        )
        if (inputId != null) {
            pendingTextInput = inputId to text
            _state.update { it.copy(errorMessage = null) }
        } else {
            _state.update { it.copy(errorMessage = "글자를 보내지 못했어요. 다시 시도해 주세요.") }
        }
    }

    fun reportScreenshotResult(saved: Boolean, message: String? = null) {
        _state.update {
            if (saved) {
                it.copy(noticeMessage = message ?: "현재 화면을 대화 첨부에 넣었어요.", errorMessage = null)
            } else {
                it.copy(errorMessage = message ?: "저장할 화면이 아직 없어요.")
            }
        }
    }

    fun detachSession(expectedSessionId: String? = null) {
        if (expectedSessionId != null && _state.value.sessionId != expectedSessionId) return
        sessionGeneration += 1L
        userClosed = true
        idleRefreshJob?.cancel()
        idleRefreshJob = null
        pendingControlAction = null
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
                val terminalStatus = when (err) {
                    is UnauthorizedSessionException -> 401
                    is LiveSurfaceHttpException -> err.statusCode.takeIf { it in TERMINAL_TICKET_STATUSES }
                    else -> null
                }
                if (terminalStatus != null) {
                    handleTerminalStreamFailure(
                        surfaceId = surfaceId,
                        message = err.message ?: "실행 화면을 열 수 없어요.",
                    )
                } else {
                    _frameBytes.value = null
                    scheduleReconnect(surfaceId, err.message ?: "실행 화면에 연결하지 못했어요.")
                }
                return@launch
            }
            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
            val streamResult = repository.openStream(
                ticket = ticket,
                listener = object : LiveSurfaceEventListener {
                    override fun onConnected() {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            _state.update {
                                it.copy(
                                    connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
                                    errorMessage = null,
                                )
                            }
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
                        actions: LiveSurfaceActionCapabilities?,
                    ) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            reconnectAttempt = 0
                            pendingControlClaim = false
                            pendingControlAction = null
                            updateSurface(surfaceId) { current ->
                                current.copy(
                                    state = state,
                                    generation = generation,
                                    controlEpoch = controlEpoch,
                                    controlOwner = controlOwner,
                                    canControl = canControl,
                                    geometry = geometry ?: current.geometry,
                                    actions = actions ?: current.actions,
                                )
                            }
                            _state.update {
                                it.copy(
                                    connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
                                    sensitiveRedacted = false,
                                    holdsLocalControlLease = false,
                                    errorMessage = null,
                                )
                            }
                        }
                    }

                    override fun onStateChanged(
                        surfaceId: String,
                        state: LiveSurfaceState,
                        lastFrameAt: String?,
                        reasonCode: String?,
                        message: String?,
                    ) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            val redacted = reasonCode == LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN
                            if (redacted) {
                                _frameBytes.value = null
                            }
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
                                    latestFrameHeader = if (redacted) null else it.latestFrameHeader,
                                    sensitiveRedacted = redacted,
                                    errorMessage = if (state == LiveSurfaceState.ERROR) message else it.errorMessage,
                                )
                            }
                        }
                    }

                    override fun onControlChanged(
                        surfaceId: String,
                        controlEpoch: Long,
                        controlOwner: LiveSurfaceControlOwner,
                        controlOwnerLabel: String?,
                        canControl: Boolean,
                    ) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            val previouslyHeld = _state.value.holdsLocalControlLease
                            val previousEpoch = _state.value.surfaces.firstOrNull { it.surfaceId == surfaceId }?.controlEpoch
                            val acquiredLocal = when {
                                !canControl || controlOwner != LiveSurfaceControlOwner.USER -> {
                                    pendingControlClaim = false
                                    pendingControlAction = null
                                    false
                                }
                                pendingControlClaim -> {
                                    pendingControlClaim = false
                                    true
                                }
                                previousEpoch != controlEpoch -> {
                                    pendingControlAction = null
                                    false
                                }
                                else -> previouslyHeld
                            }
                            updateSurface(surfaceId) { current ->
                                current.copy(
                                    controlEpoch = controlEpoch,
                                    controlOwner = controlOwner,
                                    controlOwnerLabel = controlOwnerLabel,
                                    canControl = canControl,
                                )
                            }
                            val gainedLease = acquiredLocal && !previouslyHeld
                            val nextAction = if (gainedLease) pendingControlAction else null
                            if (gainedLease) {
                                pendingControlAction = null
                            }
                            _state.update {
                                it.copy(
                                    holdsLocalControlLease = acquiredLocal,
                                    noticeMessage = if (gainedLease) "이제 내가 다뤄요" else it.noticeMessage,
                                    textInputOpen = when {
                                        !acquiredLocal -> false
                                        nextAction == PendingControlAction.OpenTextInput -> true
                                        else -> it.textInputOpen
                                    },
                                    textInputDraft = if (!acquiredLocal) "" else it.textInputDraft,
                                    errorMessage = if (nextAction == PendingControlAction.OpenTextInput) null else it.errorMessage,
                                )
                            }
                            if (nextAction is PendingControlAction.Key) {
                                sendKey(nextAction.key)
                            }
                        }
                    }

                    override fun onGeometryChanged(surfaceId: String, geometry: LiveSurfaceGeometry) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            updateSurface(surfaceId) { it.copy(geometry = geometry) }
                        }
                    }

                    override fun onInputAck(inputId: String, controlEpoch: Long, accepted: Boolean) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            val pending = pendingTextInput ?: return@launch
                            if (inputId != pending.first) return@launch
                            pendingTextInput = null
                            val sentText = pending.second
                            _state.update {
                                if (accepted) {
                                    it.copy(
                                        textInputDraft = if (it.textInputDraft == sentText) "" else it.textInputDraft,
                                        noticeMessage = "글자를 보냈어요.",
                                        errorMessage = null,
                                    )
                                } else {
                                    it.copy(errorMessage = "글자를 보내지 못했어요. 다시 시도해 주세요.")
                                }
                            }
                        }
                    }

                    override fun onFrame(frame: LiveSurfaceFrame) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            val currentHeader = _state.value.latestFrameHeader
                            if (currentHeader != null &&
                                currentHeader.generation == frame.header.generation &&
                                frame.header.frameSeq <= currentHeader.frameSeq
                            ) {
                                return@launch
                            }
                            _frameBytes.value = frame.payload
                            val frameTimestamp = Instant.ofEpochMilli(frame.header.timestampMs).toString()
                            _state.update {
                                it.copy(
                                    latestFrameHeader = frame.header,
                                    frameSequence = frame.header.frameSeq,
                                    lastFrameAt = frameTimestamp,
                                    sensitiveRedacted = false,
                                )
                            }
                        }
                    }

                    override fun onError(code: String, message: String, retryable: Boolean) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            val normalizedCode = code.trim().lowercase()
                            if (normalizedCode in TERMINAL_ERROR_CODES) {
                                handleTerminalStreamFailure(
                                    surfaceId = surfaceId,
                                    message = message.ifBlank { "실행 화면 연결이 종료됐어요." },
                                )
                                return@launch
                            }
                            val redacted = code == LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN
                            val lostLease = code == LiveSurfaceConstants.ERROR_STALE_CONTROL_EPOCH ||
                                code == LiveSurfaceConstants.ERROR_CONTROL_NOT_HELD
                            if (redacted) {
                                _frameBytes.value = null
                            }
                            if (lostLease) {
                                pendingControlClaim = false
                                pendingControlAction = null
                            }
                            _state.update {
                                it.copy(
                                    latestFrameHeader = if (redacted) null else it.latestFrameHeader,
                                    sensitiveRedacted = it.sensitiveRedacted || redacted,
                                    holdsLocalControlLease = if (lostLease) false else it.holdsLocalControlLease,
                                    textInputOpen = if (lostLease) false else it.textInputOpen,
                                    textInputDraft = if (lostLease) "" else it.textInputDraft,
                                    errorMessage = when (code) {
                                        LiveSurfaceConstants.ERROR_STALE_CONTROL_EPOCH,
                                        LiveSurfaceConstants.ERROR_CONTROL_NOT_HELD,
                                        -> "제어권이 바뀌었어요. 다시 넘겨받은 뒤 조작해 주세요."
                                        LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN ->
                                            "민감한 화면이라 잠시 가렸어요."
                                        LiveSurfaceConstants.ERROR_DEVICE_LOCKED ->
                                            "기기가 잠겨 있어요."
                                        else -> message.ifBlank { "실행 화면 오류가 발생했어요." }
                                    },
                                )
                            }
                        }
                    }

                    override fun onEnded(reasonCode: String?, message: String?) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            handleTerminalStreamFailure(
                                surfaceId = surfaceId,
                                message = message ?: "실행 화면이 종료됐어요.",
                            )
                        }
                    }

                    override fun onDisconnected(reason: String?) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            activeStream = null
                            pendingControlClaim = false
                            pendingControlAction = null
                            pendingTextInput = null
                            _frameBytes.value = null
                            _state.update {
                                it.copy(
                                    holdsLocalControlLease = false,
                                    textInputOpen = false,
                                    textInputDraft = "",
                                    latestFrameHeader = null,
                                )
                            }
                            scheduleReconnect(surfaceId, reason ?: "연결이 끊겼어요.")
                        }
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
            return
        }
        if (isAppBackgrounded) {
            reconnectJob?.cancel()
            reconnectJob = null
            _state.update {
                it.copy(
                    connectionStatus = LiveSurfaceConnectionStatus.RECONNECTING,
                    errorMessage = reason,
                )
            }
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

    private fun handleTerminalStreamFailure(
        surfaceId: String,
        message: String,
    ) {
        streamGeneration += 1L
        connectJob?.cancel()
        connectJob = null
        activeStream?.close("terminal_error")
        activeStream = null
        reconnectJob?.cancel()
        reconnectJob = null
        idleRefreshJob?.cancel()
        idleRefreshJob = null
        pendingControlClaim = false
        pendingControlAction = null
        pendingTextInput = null
        _frameBytes.value = null
        _state.update { current ->
            val remaining = current.surfaces.filterNot { it.surfaceId == surfaceId }.toImmutableList()
            current.copy(
                surfaces = remaining,
                activeSurfaceId = remaining.firstOrNull()?.surfaceId,
                isOpen = false,
                connectionStatus = LiveSurfaceConnectionStatus.IDLE,
                textInputOpen = false,
                textInputDraft = "",
                latestFrameHeader = null,
                holdsLocalControlLease = false,
                errorMessage = message,
            )
        }
        refreshSurfaces(preserveError = true)
    }

    private fun closeStreamOnly() {
        streamGeneration += 1L
        connectJob?.cancel()
        connectJob = null
        reconnectJob?.cancel()
        reconnectJob = null
        pendingControlClaim = false
        pendingControlAction = null
        pendingTextInput = null
        activeStream?.close("user_closed")
        activeStream = null
    }

    companion object {
        const val BASE_RECONNECT_DELAY_MS: Long = 1_000L
        const val MAX_RECONNECT_DELAY_MS: Long = 15_000L
        const val MAX_RECONNECT_ATTEMPTS: Int = 5
        const val IDLE_DELETE_REFRESH_DELAY_MS: Long = 2_500L
        private val TERMINAL_TICKET_STATUSES: Set<Int> = setOf(401, 403, 404, 409, 410)
        private val TERMINAL_ERROR_CODES: Set<String> = setOf(
            "live_surface_closed",
            "mobile_single_surface_limit",
            "unauthorized",
            "forbidden",
            "invalid_live_surface_ticket",
            "not_found",
            "surface_ended",
        )
    }
}
