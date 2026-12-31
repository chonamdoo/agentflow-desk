package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceConstants
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.LiveSurfaceFrame
import com.agentflow.mobile.core.model.LiveSurfaceFrameHeader
import com.agentflow.mobile.core.model.LiveSurfaceGeometry
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceKey
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTarget
import com.agentflow.mobile.core.model.formatLiveSurfaceChipLabel
import com.agentflow.mobile.core.model.liveCapabilityReasonText
import com.agentflow.mobile.core.model.liveSurfaceBootBlockedText
import com.agentflow.mobile.core.model.liveSurfaceKindLabel
import com.agentflow.mobile.core.model.liveSurfaceOpenErrorText
import com.agentflow.mobile.core.model.liveSurfaceShutdownErrorText
import com.agentflow.mobile.core.model.liveSurfaceStateErrorText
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
import kotlin.random.Random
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
    val capabilities: LiveSurfaceCapabilities = LiveSurfaceCapabilities(),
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
    val deviceLocked: Boolean = false,
    val holdsLocalControlLease: Boolean = false,
    val errorMessage: String? = null,
    val noticeMessage: String? = null,
    val loading: Boolean = false,
    val pickerOpen: Boolean = false,
    val openingKind: LiveSurfaceKind? = null,
    val targetChoices: ImmutableList<LiveSurfaceTarget> = persistentListOf(),
    val targetChoicesKind: LiveSurfaceKind = LiveSurfaceKind.ANDROID,
    val openFailure: String? = null,
) {
    val available: Boolean
        get() = capabilities.surfaceAvailable

    val controlBlocked: Boolean
        get() = isReadOnly || !capabilities.remoteControlAvailable

    val isPaused: Boolean
        get() = activeSurface?.state == LiveSurfaceState.PAUSED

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
            isReadOnly = controlBlocked,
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

    fun surfaceOfKind(kind: LiveSurfaceKind): LiveSurfaceSummary? =
        surfaces.firstOrNull { it.kind == kind && it.state !in TERMINAL_SURFACE_STATES }
}

private val TERMINAL_SURFACE_STATES: Set<LiveSurfaceState> = setOf(LiveSurfaceState.ENDED, LiveSurfaceState.ERROR)

@HiltViewModel
class LiveSurfaceViewModel internal constructor(
    private val repository: LiveSurfaceRepository,
    private val jitterRandom: () -> Double = { Random.nextDouble() },
) : ViewModel() {

    @Inject
    constructor(
        repository: LiveSurfaceRepository,
    ) : this(
        repository = repository,
        jitterRandom = { Random.nextDouble() },
    )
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
    private var attachedHostKey: String = ""
    private var openSequence: Long = 0L
    private var resumeOnLive: Boolean = false
    private var listEpoch: Long = 0L
    private var suspendedSurfaceId: String? = null
    private var failureBeforeRestore: String? = null
    private var stoppingSurfaceId: String? = null
    private var shuttingDownSurfaceId: String? = null
    private var reopenPickerOnClose: Boolean = false

    private sealed interface PendingControlAction {
        data class Key(val key: LiveSurfaceKey) : PendingControlAction
        data class Swipe(
            val startX: Double,
            val startY: Double,
            val endX: Double,
            val endY: Double,
            val durationMs: Int,
        ) : PendingControlAction
        data object OpenTextInput : PendingControlAction
    }

    fun attachSession(
        sessionId: String,
        capabilities: LiveSurfaceCapabilities,
        isReadOnly: Boolean,
        hostKey: String = "",
    ) {
        val cleanSession = sessionId.trim().ifEmpty { null }
        val current = _state.value
        if (current.sessionId == cleanSession &&
            attachedHostKey == hostKey &&
            current.available == capabilities.surfaceAvailable
        ) {
            if (current.capabilities != capabilities || current.isReadOnly != isReadOnly) {
                _state.update { it.copy(capabilities = capabilities, isReadOnly = isReadOnly) }
                dropLeaseWhenControlIsBlocked()
                cancelOpeningWhenBlocked()
                if (current.capabilities.isReported != capabilities.isReported) closePicker()
            }
            return
        }
        detachSession()
        attachedHostKey = hostKey
        _state.value = LiveSurfaceUiState(
            sessionId = cleanSession,
            capabilities = capabilities,
            isReadOnly = isReadOnly,
        )
        refreshSurfaces()
    }

    private fun dropLeaseWhenControlIsBlocked() {
        val current = _state.value
        if (!current.controlBlocked) return
        pendingControlClaim = false
        pendingControlAction = null
        pendingTextInput = null
        if (current.holdsLocalControlLease) {
            current.activeSurface?.let { activeStream?.releaseControl(it.controlEpoch) }
        }
        _state.update { it.copy(holdsLocalControlLease = false, textInputOpen = false, textInputDraft = "") }
    }

    private fun cancelOpeningWhenBlocked() {
        val current = _state.value
        val pendingKind = current.openingKind
            ?: current.targetChoicesKind.takeIf { current.targetChoices.isNotEmpty() }
            ?: return
        val reason = openBlockReason(pendingKind) ?: return
        openSequence += 1L
        _state.update {
            it.copy(openingKind = null, targetChoices = persistentListOf(), openFailure = reason)
        }
        restoreSuspendedStream(reason)
    }

    private fun openBlockReason(kind: LiveSurfaceKind): String? {
        val current = _state.value
        if (current.isReadOnly) return READ_ONLY_OPEN_MESSAGE
        return liveCapabilityReasonText(kind, current.capabilities.forKind(kind))
    }

    private fun restoreSuspendedStream(reason: String): Boolean {
        val surfaceId = suspendedSurfaceId ?: return false
        suspendedSurfaceId = null
        if (!_state.value.isOpen || userClosed) return false
        if (activeStream != null) {
            if (!isAppBackgrounded) activeStream?.resume()
            return true
        }
        startStream(surfaceId)
        failureBeforeRestore = reason
        return true
    }

    fun openPicker() {
        val current = _state.value
        if (current.sessionId == null || !current.capabilities.isReported) return
        reopenPickerOnClose = true
        _state.update { it.copy(pickerOpen = true, openFailure = null, targetChoices = persistentListOf()) }
        refreshSurfaces()
    }

    fun closePicker() {
        openSequence += 1L
        reopenPickerOnClose = false
        val resumeId = suspendedSurfaceId
        _state.update {
            it.copy(
                pickerOpen = false,
                openingKind = null,
                openFailure = null,
                targetChoices = persistentListOf(),
            )
        }
        if (resumeId != null && _state.value.isOpen && !userClosed && activeStream == null) {
            suspendedSurfaceId = null
            startStream(resumeId)
        }
    }

    fun openKind(kind: LiveSurfaceKind, targetId: String? = null) {
        val current = _state.value
        val sessionId = current.sessionId ?: return
        if (!current.available || kind == LiveSurfaceKind.UNKNOWN || current.openingKind != null) return
        if (targetId != null && kind == current.targetChoicesKind) {
            val blockedChoice = current.targetChoices.firstOrNull { it.id == targetId && it.isBootBlocked }
            if (blockedChoice != null) {
                failOpen(liveSurfaceBootBlockedText(blockedChoice.bootBlockedReason))
                return
            }
        }
        val sessionGen = sessionGeneration
        val sequence = ++openSequence
        _state.update { it.copy(openingKind = kind, openFailure = null, targetChoices = persistentListOf()) }
        viewModelScope.launch {
            val listed = repository.listSurfaces(sessionId).getOrElse { err ->
                if (isCurrentOpen(sessionGen, sequence)) failOpen(openFailureText(kind, err))
                return@launch
            }
            if (!isCurrentOpen(sessionGen, sequence)) return@launch
            applySurfaces(listed)
            val existing = if (targetId == null) _state.value.surfaceOfKind(kind) else null
            if (existing != null) {
                showOpened(existing.surfaceId)
                return@launch
            }
            openBlockReason(kind)?.let { reason ->
                failOpen(reason)
                return@launch
            }
            val target = when {
                targetId != null || kind == LiveSurfaceKind.CHROME -> targetId
                kind == LiveSurfaceKind.ANDROID -> {
                    val targets = repository.listAndroidTargets().getOrElse { err ->
                        if (isCurrentOpen(sessionGen, sequence)) failOpen(targetFailureText(kind, err))
                        return@launch
                    }
                    if (!isCurrentOpen(sessionGen, sequence)) return@launch
                    openBlockReason(kind)?.let { reason ->
                        failOpen(reason)
                        return@launch
                    }
                    if (targets.isEmpty()) {
                        failOpen(NO_ANDROID_TARGET_MESSAGE)
                        return@launch
                    }
                    val single = targets.singleOrNull()
                    if (single != null && !single.isStopped) {
                        single.id
                    } else {
                        offerTargets(targets, LiveSurfaceKind.ANDROID)
                        return@launch
                    }
                }
                kind == LiveSurfaceKind.IOS -> {
                    val targets = repository.listIosTargets().getOrElse { err ->
                        if (isCurrentOpen(sessionGen, sequence)) failOpen(targetFailureText(kind, err))
                        return@launch
                    }
                    if (!isCurrentOpen(sessionGen, sequence)) return@launch
                    openBlockReason(kind)?.let { reason ->
                        failOpen(reason)
                        return@launch
                    }
                    when {
                        targets.size > 1 -> {
                            offerTargets(targets, LiveSurfaceKind.IOS)
                            return@launch
                        }
                        targets.size == 1 -> targets.single().id
                        else -> null
                    }
                }
                else -> targetId
            }
            createAndShow(sessionId, kind, target, sessionGen, sequence)
        }
    }

    private suspend fun createAndShow(
        sessionId: String,
        kind: LiveSurfaceKind,
        targetId: String?,
        sessionGen: Long,
        sequence: Long,
    ) {
        val hostKey = attachedHostKey
        val activeBeforeCreate = _state.value.activeSurfaceId.takeIf { _state.value.isOpen }
        suspendedSurfaceId = activeBeforeCreate
        if (activeBeforeCreate != null) {
            activeStream?.pause("switching")
        }
        val created = repository.createSurface(sessionId, kind, targetId)
        if (!isCurrentOpen(sessionGen, sequence)) {
            created.getOrNull()?.takeIf { attachedHostKey == hostKey }?.let { repository.deleteSurface(it.surfaceId) }
            if (sessionGeneration == sessionGen && _state.value.isOpen && !isAppBackgrounded) activeStream?.resume()
            return
        }
        created.onSuccess { surface ->
            suspendedSurfaceId = null
            listEpoch += 1L
            _state.update { state ->
                state.copy(
                    surfaces = (state.surfaces.filterNot { it.surfaceId == surface.surfaceId } + surface).toImmutableList(),
                )
            }
            showOpened(surface.surfaceId)
        }.onFailure { err ->
            val reason = openFailureText(kind, err)
            failOpen(reason)
            if (!restoreSuspendedStream(reason)) refreshSurfaces(preserveError = true)
        }
    }

    private fun showOpened(surfaceId: String) {
        val before = _state.value
        _state.update {
            it.copy(
                openingKind = null,
                openFailure = null,
                pickerOpen = false,
            )
        }
        if (before.isOpen && before.activeSurfaceId == surfaceId && activeStream != null) return
        openOverlay(surfaceId)
        if (before.isOpen) scheduleIdleRefresh()
    }

    private fun failOpen(message: String) {
        _state.update { it.copy(openingKind = null, openFailure = message) }
    }

    private fun offerTargets(targets: List<LiveSurfaceTarget>, kind: LiveSurfaceKind = LiveSurfaceKind.ANDROID) {
        _state.update {
            it.copy(
                pickerOpen = true,
                openingKind = null,
                targetChoices = targets.toImmutableList(),
                targetChoicesKind = kind,
            )
        }
    }

    private fun isCurrentOpen(expectedSessionGen: Long, sequence: Long): Boolean =
        sessionGeneration == expectedSessionGen && openSequence == sequence

    private fun openFailureText(kind: LiveSurfaceKind, error: Throwable): String = when (error) {
        is LiveSurfaceHttpException -> liveSurfaceOpenErrorText(
            kind = kind,
            statusCode = error.statusCode,
            code = error.code,
            reason = error.reason,
            isReadOnly = _state.value.isReadOnly,
        )
        is UnauthorizedSessionException -> liveSurfaceOpenErrorText(kind, 401, null, null)
        else -> "컴퓨터와 연결되지 않아 ${liveSurfaceKindLabel(kind)} 화면을 열지 못했어요."
    }

    private fun targetFailureText(kind: LiveSurfaceKind, error: Throwable): String = when {
        error is LiveSurfaceHttpException && error.code == "capability_unavailable" ->
            openFailureText(kind, error)
        error is LiveSurfaceHttpException && kind == LiveSurfaceKind.IOS ->
            "iOS 시뮬레이터 목록을 받지 못했어요. 잠시 뒤 다시 눌러 주세요."
        error is LiveSurfaceHttpException -> "Android 에뮬레이터 목록을 받지 못했어요. 잠시 뒤 다시 눌러 주세요."
        else -> openFailureText(kind, error)
    }

    fun refreshSurfaces(preserveError: Boolean = false) {
        val sid = _state.value.sessionId ?: return
        if (!_state.value.available) return
        val expectedSessionGen = sessionGeneration
        val expectedListEpoch = listEpoch
        _state.update { it.copy(loading = true, errorMessage = if (preserveError) it.errorMessage else null) }
        viewModelScope.launch {
            repository.listSurfaces(sid)
                .onSuccess { list ->
                    if (sessionGeneration != expectedSessionGen) return@onSuccess
                    if (listEpoch == expectedListEpoch) applySurfaces(list)
                    _state.update { it.copy(loading = false) }
                }
                .onFailure { err ->
                    if (sessionGeneration != expectedSessionGen) return@onFailure
                    _state.update { it.copy(loading = false, errorMessage = err.message) }
                }
        }
    }

    private fun applySurfaces(list: List<LiveSurfaceSummary>) {
        _state.update { current ->
            val mergedBase = if (current.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED) {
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
                            state = existing.state,
                            reasonCode = existing.reasonCode,
                            message = existing.message,
                        )
                    } else {
                        incoming
                    }
                }
            } else {
                list
            }
            val inFlightRemovalId = current.activeSurfaceId?.takeIf {
                it == shuttingDownSurfaceId || it == stoppingSurfaceId
            }
            val merged = if (inFlightRemovalId != null && mergedBase.none { it.surfaceId == inFlightRemovalId }) {
                val preserved = current.surfaces.firstOrNull { it.surfaceId == inFlightRemovalId }
                if (preserved != null) mergedBase + preserved else mergedBase
            } else {
                mergedBase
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
            val lostHeldLease = current.holdsLocalControlLease && !keepLease
            val clearDraft = activeChanged || lostHeldLease
            current.copy(
                surfaces = merged.toImmutableList(),
                activeSurfaceId = nextActiveId,
                holdsLocalControlLease = keepLease,
                textInputOpen = if (clearDraft) false else current.textInputOpen,
                textInputDraft = if (clearDraft) "" else current.textInputDraft,
            )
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
        failureBeforeRestore = null
        val surfaceChanged = current.activeSurfaceId != targetId
        clearFrame()
        _state.update {
            it.copy(
                activeSurfaceId = targetId,
                isOpen = true,
                pickerOpen = false,
                textInputOpen = false,
                textInputDraft = if (surfaceChanged) "" else it.textInputDraft,
                sensitiveRedacted = false,
                deviceLocked = false,
                holdsLocalControlLease = false,
                errorMessage = null,
                noticeMessage = null,
                openFailure = null,
            )
        }
        refreshSurfaces()
        startStream(targetId)
    }

    fun switchSurface(surfaceId: String) {
        val current = _state.value
        if (current.surfaces.none { it.surfaceId == surfaceId }) return
        if (current.activeSurfaceId == surfaceId && current.isOpen) return
        failureBeforeRestore = null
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
                deviceLocked = false,
                holdsLocalControlLease = false,
                textInputOpen = false,
                textInputDraft = "",
                errorMessage = null,
                noticeMessage = null,
                openFailure = null,
            )
        }
        startStream(surfaceId)
        scheduleIdleRefresh()
    }

    fun closeOverlay() {
        userClosed = true
        openSequence += 1L
        val restorePicker = reopenPickerOnClose
        reopenPickerOnClose = false
        suspendedSurfaceId = null
        failureBeforeRestore = null
        pendingControlClaim = false
        pendingControlAction = null
        pendingTextInput = null
        val heldState = _state.value
        if (heldState.holdsLocalControlLease) {
            heldState.activeSurface?.let { activeStream?.releaseControl(it.controlEpoch) }
        }
        closeStreamOnly()
        _frameBytes.value = null
        _state.update {
            it.copy(
                isOpen = false,
                pickerOpen = restorePicker,
                connectionStatus = LiveSurfaceConnectionStatus.IDLE,
                textInputOpen = false,
                latestFrameHeader = null,
                sensitiveRedacted = false,
                deviceLocked = false,
                holdsLocalControlLease = false,
                errorMessage = null,
                openingKind = null,
                openFailure = null,
            )
        }
        refreshSurfaces()
        scheduleIdleRefresh()
    }

    fun switchToPicker() {
        val current = _state.value
        if (current.sessionId == null || !current.capabilities.isReported) return
        if (!current.isOpen) {
            openPicker()
            return
        }
        reopenPickerOnClose = false
        _state.update {
            it.copy(
                pickerOpen = true,
                openFailure = null,
                targetChoices = persistentListOf(),
            )
        }
        refreshSurfaces()
    }

    fun stopSurface(surfaceId: String) {
        val current = _state.value
        if (current.isReadOnly) {
            if (current.activeSurfaceId == surfaceId) {
                _state.update { it.copy(errorMessage = "보기만 권한에서는 미러링을 종료할 수 없어요.") }
            }
            return
        }
        if (stoppingSurfaceId == surfaceId || shuttingDownSurfaceId == surfaceId) return
        stoppingSurfaceId = surfaceId
        val expectedSessionGen = sessionGeneration
        viewModelScope.launch {
            repository.deleteSurface(surfaceId)
                .onSuccess {
                    if (sessionGeneration != expectedSessionGen) return@onSuccess
                    if (stoppingSurfaceId == surfaceId) stoppingSurfaceId = null
                    completeSurfaceRemoval(surfaceId, refreshAfter = true)
                }
                .onFailure { error ->
                    if (sessionGeneration != expectedSessionGen) return@onFailure
                    if (stoppingSurfaceId == surfaceId) stoppingSurfaceId = null
                    if (error is LiveSurfaceHttpException && error.statusCode == 404) {
                        completeSurfaceRemoval(surfaceId, refreshAfter = true)
                        return@onFailure
                    }
                    val errText = error.message?.takeIf { msg -> msg.isNotBlank() }
                        ?: "미러링을 종료하지 못했어요."
                    _state.update {
                        it.copy(
                            connectionStatus = if (it.activeSurfaceId == surfaceId && activeStream == null && it.isOpen) {
                                LiveSurfaceConnectionStatus.DISCONNECTED
                            } else {
                                it.connectionStatus
                            },
                            errorMessage = errText,
                            noticeMessage = if (it.noticeMessage == "미러링을 종료했어요.") null else it.noticeMessage,
                        )
                    }
                    refreshSurfaces(preserveError = true)
                }
        }
    }

    private fun completeSurfaceRemoval(
        surfaceId: String,
        refreshAfter: Boolean,
        noticeOverride: String? = null,
    ) {
        val current = _state.value
        val wasListed = current.surfaces.any { it.surfaceId == surfaceId }
        val removedActive = current.activeSurfaceId == surfaceId
        listEpoch += 1L
        if (removedActive) {
            closeStreamOnly()
            idleRefreshJob?.cancel()
            idleRefreshJob = null
            _frameBytes.value = null
            openSequence += 1L
            suspendedSurfaceId = null
            failureBeforeRestore = null
        }
        val updated = current.surfaces.filterNot { it.surfaceId == surfaceId }.toImmutableList()
        val nextSurface = if (removedActive) updated.firstOrNull() else current.activeSurface
        val keepOpen = current.isOpen && nextSurface != null
        if (removedActive) {
            userClosed = !keepOpen
        }
        _state.update { state ->
            val targetMatches = state.activeSurfaceId == surfaceId || state.activeSurfaceId == null
            state.copy(
                surfaces = updated,
                activeSurfaceId = if (removedActive) nextSurface?.surfaceId else state.activeSurfaceId,
                isOpen = if (removedActive) keepOpen else state.isOpen,
                connectionStatus = when {
                    !removedActive -> state.connectionStatus
                    keepOpen -> state.connectionStatus
                    else -> LiveSurfaceConnectionStatus.IDLE
                },
                latestFrameHeader = if (removedActive) null else state.latestFrameHeader,
                holdsLocalControlLease = if (removedActive) false else state.holdsLocalControlLease,
                textInputOpen = if (removedActive) false else state.textInputOpen,
                textInputDraft = if (removedActive) "" else state.textInputDraft,
                sensitiveRedacted = if (removedActive) false else state.sensitiveRedacted,
                deviceLocked = if (removedActive) false else state.deviceLocked,
                openFailure = if (removedActive) null else state.openFailure,
                errorMessage = if (removedActive || targetMatches) null else state.errorMessage,
                noticeMessage = noticeOverride ?: if (removedActive || (wasListed && targetMatches)) {
                    "미러링을 종료했어요."
                } else {
                    state.noticeMessage
                },
            )
        }
        if (removedActive && keepOpen) {
            startStream(checkNotNull(nextSurface).surfaceId)
        }
        if (refreshAfter) {
            refreshSurfaces(preserveError = true)
        }
    }

    private fun scheduleIdleRefresh() {
        val expectedSessionGen = sessionGeneration
        idleRefreshJob?.cancel()
        idleRefreshJob = viewModelScope.launch {
            delay(IDLE_DELETE_REFRESH_DELAY_MS)
            if (sessionGeneration == expectedSessionGen) {
                refreshSurfaces(preserveError = true)
            }
        }
    }

    fun onAppBackgrounded() {
        isAppBackgrounded = true
        reconnectJob?.cancel()
        reconnectJob = null
        activeStream?.pause("backgrounded")
        clearFrame()
    }

    fun onAppForegrounded() {
        isAppBackgrounded = false
        refreshSurfaces()
        val current = _state.value
        if (current.isOpen && current.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED) {
            resumeOnLive = current.sensitiveRedacted || current.deviceLocked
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
        if (pendingControlClaim || _state.value.controlBlocked || !active.canControl ||
            active.state != LiveSurfaceState.LIVE ||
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
        if (_state.value.controlBlocked || !_state.value.holdsLocalControlLease) return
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
        if (_state.value.controlBlocked || !active.canControl || !active.actions.tap ||
            active.state != LiveSurfaceState.LIVE ||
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
        if (_state.value.controlBlocked || !active.canControl || !active.actions.swipe ||
            active.state != LiveSurfaceState.LIVE ||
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

    fun openRecents() {
        val active = _state.value.activeSurface ?: return
        val isMobileSurface = active.kind == LiveSurfaceKind.ANDROID || active.kind == LiveSurfaceKind.IOS
        if (!isMobileSurface || _state.value.controlBlocked || !active.canControl || !active.actions.swipe ||
            active.state != LiveSurfaceState.LIVE ||
            _state.value.connectionStatus != LiveSurfaceConnectionStatus.CONNECTED
        ) {
            return
        }
        if (!_state.value.holdsLocalControlLease || active.controlOwner != LiveSurfaceControlOwner.USER) {
            pendingControlAction = PendingControlAction.Swipe(0.5, 0.97, 0.5, 0.55, 400)
            claimControl()
            return
        }
        sendSwipe(0.5, 0.97, 0.5, 0.55, 400)
    }

    fun sendKey(key: LiveSurfaceKey) {
        val active = _state.value.activeSurface ?: return
        if (_state.value.controlBlocked || !active.canControl ||
            active.state != LiveSurfaceState.LIVE ||
            _state.value.connectionStatus != LiveSurfaceConnectionStatus.CONNECTED
        ) {
            return
        }
        if (key == LiveSurfaceKey.HOME && !active.actions.home) return
        if (key == LiveSurfaceKey.BACK && (!active.actions.back || active.kind == LiveSurfaceKind.IOS)) return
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
        if (_state.value.controlBlocked || !active.canControl || !active.actions.unicodeText ||
            active.state != LiveSurfaceState.LIVE ||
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

    fun shutdownDevice(surfaceId: String) {
        val current = _state.value
        if (current.isReadOnly) {
            if (current.activeSurfaceId == surfaceId) {
                _state.update {
                    it.copy(errorMessage = "이 휴대폰은 공유 기기 전원을 끌 수 없어요. 허용된 컴퓨터에서 종료해 주세요.")
                }
            }
            return
        }
        val surface = current.surfaces.firstOrNull { it.surfaceId == surfaceId } ?: return
        if (surface.state == LiveSurfaceState.STARTING) return
        val targetId = surface.shutdownTargetId ?: return
        if (shuttingDownSurfaceId == surfaceId || stoppingSurfaceId == surfaceId) return
        shuttingDownSurfaceId = surfaceId
        val expectedSessionGen = sessionGeneration
        viewModelScope.launch {
            repository.shutdownDevice(surface.kind, targetId)
                .onSuccess {
                    if (sessionGeneration != expectedSessionGen) return@onSuccess
                    val deleteResult = repository.deleteSurface(surfaceId)
                    if (sessionGeneration != expectedSessionGen) return@onSuccess
                    if (shuttingDownSurfaceId == surfaceId) shuttingDownSurfaceId = null
                    val notice = if (deleteResult.isSuccess ||
                        (deleteResult.exceptionOrNull() as? LiveSurfaceHttpException)?.statusCode == 404
                    ) {
                        "기기 전원을 껐어요."
                    } else {
                        "기기 전원을 껐어요. 미러 정리를 다시 확인해 주세요."
                    }
                    completeSurfaceRemoval(surfaceId, refreshAfter = true, noticeOverride = notice)
                }
                .onFailure { error ->
                    if (sessionGeneration != expectedSessionGen) return@onFailure
                    if (shuttingDownSurfaceId == surfaceId) shuttingDownSurfaceId = null
                    val message = when (error) {
                        is LiveSurfaceHttpException -> liveSurfaceShutdownErrorText(error.statusCode, error.code)
                        is UnauthorizedSessionException -> liveSurfaceShutdownErrorText(401, null)
                        else -> "기기 전원을 끄지 못했어요. 잠시 뒤 다시 시도해 주세요."
                    }
                    _state.update { it.copy(errorMessage = message) }
                }
        }
    }

    fun detachSession(expectedSessionId: String? = null) {
        if (expectedSessionId != null && _state.value.sessionId != expectedSessionId) return
        sessionGeneration += 1L
        openSequence += 1L
        reopenPickerOnClose = false
        suspendedSurfaceId = null
        failureBeforeRestore = null
        stoppingSurfaceId = null
        shuttingDownSurfaceId = null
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
        resumeOnLive = false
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
                    val wasStarting = _state.value.surfaces
                        .firstOrNull { it.surfaceId == surfaceId }
                        ?.state == LiveSurfaceState.STARTING
                    val terminalMessage = when {
                        terminalStatus == 404 && wasStarting ->
                            liveSurfaceStateErrorText("boot_failed", err.message)
                        terminalStatus == 401 ->
                            liveSurfaceOpenErrorText(LiveSurfaceKind.UNKNOWN, 401, null, null)
                        else -> err.message
                    } ?: "실행 화면을 열 수 없어요."
                    handleTerminalStreamFailure(
                        surfaceId = surfaceId,
                        message = terminalMessage,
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
                            if (isAppBackgrounded) activeStream?.pause("backgrounded")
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
                            failureBeforeRestore = null
                            pendingControlClaim = false
                            pendingControlAction = null
                            updateSurface(surfaceId) { current ->
                                current.copy(
                                    state = state,
                                    generation = generation,
                                    reasonCode = current.reasonCode.takeIf { state == LiveSurfaceState.PAUSED },
                                    message = current.message.takeIf { state == LiveSurfaceState.PAUSED },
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
                                    deviceLocked = false,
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
                        generation: Long,
                    ) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            val redacted = reasonCode == LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN
                            val locked = reasonCode == LiveSurfaceConstants.ERROR_DEVICE_LOCKED
                            val isTerminalState = state == LiveSurfaceState.ERROR || state == LiveSurfaceState.ENDED
                            val clearTransientInput = redacted || locked || isTerminalState ||
                                state == LiveSurfaceState.RECONNECTING
                            if (state == LiveSurfaceState.RECONNECTING) {
                                _state.value.latestFrameHeader?.let { header ->
                                    acknowledgeFrame(header.generation, header.frameSeq)
                                }
                            }
                            if (redacted || locked || state == LiveSurfaceState.PAUSED ||
                                isTerminalState || state == LiveSurfaceState.RECONNECTING
                            ) {
                                clearFrame()
                            }
                            if (clearTransientInput) {
                                pendingControlClaim = false
                                pendingControlAction = null
                                pendingTextInput = null
                            }
                            updateSurface(surfaceId) { current ->
                                current.copy(
                                    state = state,
                                    lastFrameAt = lastFrameAt ?: current.lastFrameAt,
                                    generation = maxOf(current.generation, generation),
                                    reasonCode = reasonCode,
                                    message = message,
                                )
                            }
                            _state.update {
                                it.copy(
                                    lastFrameAt = lastFrameAt ?: it.lastFrameAt,
                                    sensitiveRedacted = redacted,
                                    deviceLocked = locked,
                                    holdsLocalControlLease = if (isTerminalState) false else it.holdsLocalControlLease,
                                    textInputOpen = if (clearTransientInput) false else it.textInputOpen,
                                    textInputDraft = if (clearTransientInput) "" else it.textInputDraft,
                                    errorMessage = if (state == LiveSurfaceState.ERROR) {
                                        liveSurfaceStateErrorText(reasonCode, message)
                                    } else {
                                        it.errorMessage
                                    },
                                )
                            }
                            if (state == LiveSurfaceState.LIVE) resumeAfterForcedPause()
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
                            if (!acquiredLocal) {
                                pendingTextInput = null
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
                            } else if (nextAction is PendingControlAction.Swipe) {
                                sendSwipe(
                                    nextAction.startX,
                                    nextAction.startY,
                                    nextAction.endX,
                                    nextAction.endY,
                                    nextAction.durationMs,
                                )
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
                            val pending = pendingTextInput
                            if (pending == null || inputId != pending.first) {
                                if (!accepted) {
                                    _state.update {
                                        it.copy(errorMessage = it.errorMessage ?: "조작을 전달하지 못했어요. 다시 해 주세요.")
                                    }
                                }
                                return@launch
                            }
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
                            val current = _state.value
                            if (current.isPaused || current.sensitiveRedacted || current.deviceLocked || isAppBackgrounded ||
                                current.isReconnecting || current.isDisconnected ||
                                frame.header.generation < (current.activeSurface?.generation ?: 0L)
                            ) {
                                acknowledgeFrame(frame.header.generation, frame.header.frameSeq)
                                return@launch
                            }
                            val currentHeader = current.latestFrameHeader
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
                                )
                            }
                        }
                    }

                    override fun onError(code: String, message: String, retryable: Boolean) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            val normalizedCode = code.trim().lowercase()
                            if (normalizedCode in TERMINAL_ERROR_CODES) {
                                if (stoppingSurfaceId == surfaceId) {
                                    closeStreamOnly()
                                } else {
                                    handleTerminalStreamFailure(
                                        surfaceId = surfaceId,
                                        message = message.ifBlank { "실행 화면 연결이 종료됐어요." },
                                    )
                                }
                                return@launch
                            }
                            val redacted = normalizedCode == LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN
                            val locked = normalizedCode == LiveSurfaceConstants.ERROR_DEVICE_LOCKED
                            val lostLease = normalizedCode == LiveSurfaceConstants.ERROR_STALE_CONTROL_EPOCH ||
                                normalizedCode == LiveSurfaceConstants.ERROR_CONTROL_NOT_HELD
                            if (stoppingSurfaceId == surfaceId && !redacted && !locked && !lostLease) {
                                return@launch
                            }
                            if (redacted || locked) {
                                clearFrame()
                                pendingControlClaim = false
                                pendingControlAction = null
                                pendingTextInput = null
                                resumeOnLive = true
                            }
                            if (lostLease) {
                                pendingControlClaim = false
                                pendingControlAction = null
                                pendingTextInput = null
                            }
                            val clearTransientInput = redacted || locked || lostLease
                            _state.update {
                                it.copy(
                                    sensitiveRedacted = if (locked) false else it.sensitiveRedacted || redacted,
                                    deviceLocked = if (redacted) false else it.deviceLocked || locked,
                                    holdsLocalControlLease = if (lostLease) false else it.holdsLocalControlLease,
                                    textInputOpen = if (clearTransientInput) false else it.textInputOpen,
                                    textInputDraft = if (clearTransientInput) "" else it.textInputDraft,
                                    errorMessage = when (normalizedCode) {
                                        LiveSurfaceConstants.ERROR_STALE_CONTROL_EPOCH,
                                        LiveSurfaceConstants.ERROR_CONTROL_NOT_HELD,
                                        -> "제어권이 바뀌었어요. 다시 넘겨받은 뒤 조작해 주세요."
                                        LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN,
                                        LiveSurfaceConstants.ERROR_DEVICE_LOCKED,
                                        -> it.errorMessage
                                        else -> liveSurfaceStateErrorText(normalizedCode, message)
                                            ?: "실행 화면 오류가 발생했어요."
                                    },
                                )
                            }
                        }
                    }

                    override fun onEnded(reasonCode: String?, message: String?) {
                        viewModelScope.launch {
                            if (!isCurrentStream(expectedSessionGen, expectedStreamGen)) return@launch
                            val normalizedReason = reasonCode?.trim()?.lowercase()
                            if (stoppingSurfaceId == surfaceId) {
                                if (normalizedReason in TERMINAL_SURFACE_CLOSE_CODES) {
                                    completeSurfaceRemoval(surfaceId, refreshAfter = false)
                                } else {
                                    closeStreamOnly()
                                    _frameBytes.value = null
                                    _state.update {
                                        it.copy(
                                            holdsLocalControlLease = false,
                                            textInputOpen = false,
                                            textInputDraft = "",
                                            latestFrameHeader = null,
                                        )
                                    }
                                }
                                return@launch
                            }
                            val previousReason = _state.value.surfaces
                                .firstOrNull { it.surfaceId == surfaceId }
                                ?.reasonCode
                                ?.trim()
                                ?.lowercase()
                            val effectiveReason = normalizedReason?.takeIf { it.isNotEmpty() } ?: previousReason
                            handleTerminalStreamFailure(
                                surfaceId = surfaceId,
                                message = liveSurfaceStateErrorText(effectiveReason, message)
                                    ?: "실행 화면이 종료됐어요.",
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
                            if (stoppingSurfaceId == surfaceId) {
                                return@launch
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
        val delayMs = computeReconnectDelayMs(attempt)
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

    private fun resumeAfterForcedPause() {
        if (!resumeOnLive || isAppBackgrounded || userClosed || !_state.value.isOpen) return
        if (activeStream?.resume() == true) resumeOnLive = false
    }

    private fun clearFrame() {
        _frameBytes.value = null
        _state.update { it.copy(latestFrameHeader = null) }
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
        val shownFailure = failureBeforeRestore ?: message
        failureBeforeRestore = null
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
                sensitiveRedacted = false,
                deviceLocked = false,
                holdsLocalControlLease = false,
                errorMessage = message,
                pickerOpen = current.pickerOpen || current.isOpen,
                openFailure = shownFailure,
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

    internal fun computeReconnectDelayMs(attempt: Int): Long {
        val base = (BASE_RECONNECT_DELAY_MS shl attempt.coerceAtMost(4)).coerceAtMost(MAX_RECONNECT_DELAY_MS)
        val safeUnit = jitterRandom().coerceIn(0.0, 1.0)
        val multiplier = 1.0 + (safeUnit * 2.0 - 1.0) * RECONNECT_JITTER_FRACTION
        return (base * multiplier).toLong().coerceIn(1L, MAX_RECONNECT_DELAY_MS)
    }

    companion object {
        const val BASE_RECONNECT_DELAY_MS: Long = 1_000L
        const val MAX_RECONNECT_DELAY_MS: Long = 15_000L
        const val RECONNECT_JITTER_FRACTION: Double = 0.2
        const val MAX_RECONNECT_ATTEMPTS: Int = 5
        const val IDLE_DELETE_REFRESH_DELAY_MS: Long = 2_500L
        private const val READ_ONLY_OPEN_MESSAGE: String = "이 휴대폰은 보기만 할 수 있어요. 화면은 허용한 컴퓨터에서 열어 주세요."
        private const val NO_ANDROID_TARGET_MESSAGE: String =
            "켜진 Android 에뮬레이터가 없어요. 가상 기기를 만들거나 켠 뒤 다시 눌러 주세요."
        private val TERMINAL_TICKET_STATUSES: Set<Int> = setOf(401, 403, 404, 409, 410)
        private val TERMINAL_SURFACE_CLOSE_CODES: Set<String> = setOf(
            "surface_deleted",
            "live_surface_closed",
            "surface_ended",
            "not_found",
        )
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
