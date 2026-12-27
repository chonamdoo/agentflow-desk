package com.agentflow.mobile

import android.graphics.Bitmap
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceConstants
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.LiveSurfaceFrame
import com.agentflow.mobile.core.model.LiveSurfaceFrameCodec
import com.agentflow.mobile.core.model.LiveSurfaceFrameHeader
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTarget
import com.agentflow.mobile.core.model.LiveSurfaceTicket
import com.agentflow.mobile.domain.repository.LiveSurfaceEventListener
import com.agentflow.mobile.domain.repository.LiveSurfaceHttpException
import com.agentflow.mobile.domain.repository.LiveSurfaceRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceStreamSession
import com.agentflow.mobile.ui.components.LiveSurfaceMirrorContent
import com.agentflow.mobile.viewmodel.LiveSurfaceConnectionStatus
import com.agentflow.mobile.viewmodel.LiveSurfaceUiState
import com.agentflow.mobile.viewmodel.LiveSurfaceViewModel
import java.io.ByteArrayOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
class LiveSurfaceRegressionTest {
    @get:Rule
    val compose = createComposeRule()

    private fun runVmTest(block: suspend TestScope.() -> Unit) {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        try {
            runTest(dispatcher) { block() }
        } finally {
            Dispatchers.resetMain()
        }
    }

    private fun sampleSurface(
        surfaceId: String = "s-1",
        epoch: Long = 5L,
        owner: LiveSurfaceControlOwner = LiveSurfaceControlOwner.USER,
        canControl: Boolean = true,
    ) = LiveSurfaceSummary(
        surfaceId = surfaceId,
        sessionId = "sess-1",
        kind = LiveSurfaceKind.ANDROID,
        state = LiveSurfaceState.LIVE,
        displayName = "테스트 기기 $surfaceId",
        actions = LiveSurfaceActionCapabilities(tap = true, swipe = true, unicodeText = true, home = true, back = true, enter = true),
        controlEpoch = epoch,
        controlOwner = owner,
        canControl = canControl,
        generation = 1L,
    )

    private class FakeStreamSession : LiveSurfaceStreamSession {
        var pausedReasons = mutableListOf<String>()
        var resumedCount = 0
        var nextInputSeq = 0
        var sentInputs = mutableListOf<Pair<String, LiveSurfaceInputAction>>()

        override fun claimControl(expectedEpoch: Long): Boolean = true
        override fun releaseControl(controlEpoch: Long): Boolean = true
        override fun sendInput(controlEpoch: Long, action: LiveSurfaceInputAction): String {
            val id = "in-${++nextInputSeq}"
            sentInputs += id to action
            return id
        }
        override fun pause(reason: String): Boolean {
            pausedReasons += reason
            return true
        }
        override fun resume(): Boolean {
            resumedCount += 1
            return true
        }
        override fun close(reason: String) = Unit
    }

    private class FakeLiveSurfaceRepository(
        var listed: List<LiveSurfaceSummary>,
    ) : LiveSurfaceRepository {
        var openStreamCalls = 0
        var lastListener: LiveSurfaceEventListener? = null
        var lastSession: FakeStreamSession? = null

        override suspend fun listSurfaces(sessionId: String): Result<List<LiveSurfaceSummary>> = Result.success(listed)

        override suspend fun createSurface(
            sessionId: String,
            kind: LiveSurfaceKind,
            targetId: String?,
        ): Result<LiveSurfaceSummary> = Result.failure(LiveSurfaceHttpException(503, "unavailable"))

        override suspend fun deleteSurface(surfaceId: String): Result<Unit> = Result.success(Unit)

        override suspend fun listAndroidTargets(): Result<List<LiveSurfaceTarget>> = Result.success(emptyList())

        override suspend fun issueTicket(surfaceId: String): Result<LiveSurfaceTicket> = Result.success(
            LiveSurfaceTicket(
                surfaceId = surfaceId,
                ticket = "tk-$surfaceId",
                wsPath = LiveSurfaceConstants.WS_PATH,
                expiresAt = "2030-01-01T00:00:00Z",
                ttlSecs = 60L,
                ticketScope = LiveSurfaceConstants.TICKET_SCOPE,
                canControl = true,
            ),
        )

        override fun openStream(
            ticket: LiveSurfaceTicket,
            listener: LiveSurfaceEventListener,
        ): Result<LiveSurfaceStreamSession> {
            openStreamCalls += 1
            lastListener = listener
            return Result.success(FakeStreamSession().also { lastSession = it })
        }
    }

    private fun validPngBytes(): ByteArray {
        val bitmap = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888)
        val out = ByteArrayOutputStream()
        bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
        return out.toByteArray()
    }

    @Test
    fun decodeFailureStillAcknowledgesFrameOnceAndBindsBitmapToHeader() {
        val acks = java.util.Collections.synchronizedList(mutableListOf<Pair<Long, Long>>())
        var frame by mutableStateOf(
            LiveSurfaceFrameHeader(1, LiveSurfaceFrameCodec.PNG, 0, 1L, 1L, 1_000L, 2, 2) to byteArrayOf(1, 2, 3),
        )
        val surface = sampleSurface()

        compose.setContent {
            AgentFlowTheme {
                LiveSurfaceMirrorContent(
                    state = LiveSurfaceUiState(
                        capabilities = ALL_LIVE_CAPABILITIES,
                        isReadOnly = false,
                        surfaces = persistentListOf(surface),
                        activeSurfaceId = surface.surfaceId,
                        isOpen = true,
                        connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
                        latestFrameHeader = frame.first,
                        frameSequence = frame.first.frameSeq,
                    ),
                    frameBytes = frame.second,
                    onClose = {},
                    onSwitchSurface = {},
                    onReconnect = {},
                    onClaimControl = {},
                    onReleaseControl = {},
                    onTap = { _, _ -> },
                    onKey = {},
                    onToggleTextInput = {},
                    onEditTextDraft = {},
                    onSubmitText = {},
                    onCaptureScreenshot = {},
                    onFrameRendered = { gen, seq -> acks += gen to seq },
                    decodeDispatcher = Dispatchers.Unconfined,
                )
            }
        }
        compose.waitForIdle()
        compose.waitUntil(5_000) { acks.isNotEmpty() }
        assertEquals(listOf(1L to 1L), acks.toList())

        val validBytes = validPngBytes()
        assertTrue(validBytes.isNotEmpty())
        Snapshot.withMutableSnapshot {
            frame = LiveSurfaceFrameHeader(1, LiveSurfaceFrameCodec.PNG, 0, 1L, 2L, 2_000L, 2, 2) to validBytes
        }
        compose.waitForIdle()
        compose.mainClock.advanceTimeByFrame()
        compose.waitForIdle()
        compose.waitUntil(5_000) { acks.size >= 2 }
        compose.onNodeWithTag("live-surface-frame-image").assertIsDisplayed()
        assertEquals(listOf(1L to 1L, 1L to 2L), acks.toList())
    }

    @Test
    fun refreshSurfacesWhileConnectedPreservesControlEpochAndControlNotHeldReleasesLease() = runVmTest {
        val repo = FakeLiveSurfaceRepository(listOf(sampleSurface(epoch = 5L)))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
        runCurrent()

        vm.openOverlay("s-1")
        runCurrent()
        val listener = requireNotNull(repo.lastListener)
        listener.onReady(
            surfaceId = "s-1",
            state = LiveSurfaceState.LIVE,
            generation = 1L,
            controlEpoch = 5L,
            controlOwner = LiveSurfaceControlOwner.USER,
            canControl = true,
            geometry = null,
        )
        runCurrent()

        vm.claimControl()
        listener.onControlChanged(
            surfaceId = "s-1",
            controlEpoch = 6L,
            controlOwner = LiveSurfaceControlOwner.USER,
            controlOwnerLabel = null,
            canControl = true,
        )
        runCurrent()
        assertTrue(vm.state.value.holdsLocalControlLease)
        assertEquals(6L, vm.state.value.activeSurface?.controlEpoch)

        repo.listed = listOf(sampleSurface(epoch = 3L, owner = LiveSurfaceControlOwner.NONE))
        vm.refreshSurfaces()
        runCurrent()
        assertEquals(6L, vm.state.value.activeSurface?.controlEpoch)
        assertTrue(vm.state.value.holdsLocalControlLease)

        repo.listed = listOf(sampleSurface(epoch = 9L, owner = LiveSurfaceControlOwner.AGENT))
        vm.refreshSurfaces()
        runCurrent()
        assertEquals(6L, vm.state.value.activeSurface?.controlEpoch)
        assertTrue(vm.state.value.holdsLocalControlLease)

        listener.onError(LiveSurfaceConstants.ERROR_CONTROL_NOT_HELD, "control not held", retryable = false)
        runCurrent()
        assertFalse(vm.state.value.holdsLocalControlLease)
        assertFalse(vm.state.value.canSendControlInput)
    }

    @Test
    fun onAppBackgroundedCancelsScheduledReconnectAndSkipsNewReconnect() = runVmTest {
        val repo = FakeLiveSurfaceRepository(listOf(sampleSurface()))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
        runCurrent()

        vm.openOverlay("s-1")
        runCurrent()
        assertEquals(1, repo.openStreamCalls)
        val listener = requireNotNull(repo.lastListener)
        listener.onConnected()
        runCurrent()

        listener.onDisconnected("drop")
        runCurrent()
        assertEquals(LiveSurfaceConnectionStatus.RECONNECTING, vm.state.value.connectionStatus)

        vm.onAppBackgrounded()
        advanceTimeBy(LiveSurfaceViewModel.MAX_RECONNECT_DELAY_MS * 2)
        runCurrent()
        assertEquals(1, repo.openStreamCalls)
    }

    @Test
    fun staleInputAckPreservesNewDraftSurfaceSwitchClearsDraftAndEndedCloseStaysIdle() = runVmTest {
        val repo = FakeLiveSurfaceRepository(listOf(sampleSurface("s-1"), sampleSurface("s-2")))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
        runCurrent()

        vm.openOverlay("s-1")
        runCurrent()
        val listener = requireNotNull(repo.lastListener)
        listener.onReady(
            surfaceId = "s-1",
            state = LiveSurfaceState.LIVE,
            generation = 1L,
            controlEpoch = 5L,
            controlOwner = LiveSurfaceControlOwner.USER,
            canControl = true,
            geometry = null,
        )
        runCurrent()
        vm.claimControl()
        listener.onControlChanged("s-1", 6L, LiveSurfaceControlOwner.USER, null, true)
        runCurrent()

        vm.editTextDraft("초안 1")
        vm.submitTextInput()
        val firstInputId = requireNotNull(repo.lastSession).sentInputs.single().first
        vm.editTextDraft("초안 2")
        listener.onInputAck(firstInputId, 6L, accepted = true)
        runCurrent()
        assertEquals("초안 2", vm.state.value.textInputDraft)

        vm.switchSurface("s-2")
        runCurrent()
        assertEquals("", vm.state.value.textInputDraft)

        val secondListener = requireNotNull(repo.lastListener)
        secondListener.onConnected()
        runCurrent()
        secondListener.onEnded("closed", "실행 화면이 종료됐어요.")
        secondListener.onDisconnected("closed")
        runCurrent()
        assertFalse(vm.state.value.isOpen)
        assertEquals(LiveSurfaceConnectionStatus.IDLE, vm.state.value.connectionStatus)
    }

    @Test
    fun terminalErrorStopsReconnectAndPreReadyDisconnectHonorsMaxAttemptsAndRefreshSwitchClearsDraft() = runVmTest {
        val repo = FakeLiveSurfaceRepository(listOf(sampleSurface("s-1"), sampleSurface("s-2")))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
        runCurrent()

        vm.openOverlay("s-1")
        runCurrent()
        val firstListener = requireNotNull(repo.lastListener)
        firstListener.onError("mobile_single_surface_limit", "다른 기기에서 열려 있어요.", retryable = false)
        firstListener.onDisconnected("limit")
        advanceTimeBy(LiveSurfaceViewModel.MAX_RECONNECT_DELAY_MS * 2)
        runCurrent()
        assertFalse(vm.state.value.isOpen)
        assertEquals(1, repo.openStreamCalls)

        repo.listed = listOf(sampleSurface("s-1"), sampleSurface("s-2"))
        vm.refreshSurfaces()
        runCurrent()
        vm.openOverlay("s-1")
        runCurrent()
        val startCalls = repo.openStreamCalls
        repeat(LiveSurfaceViewModel.MAX_RECONNECT_ATTEMPTS + 2) {
            val l = requireNotNull(repo.lastListener)
            l.onConnected()
            runCurrent()
            l.onDisconnected("before_ready")
            advanceTimeBy(LiveSurfaceViewModel.MAX_RECONNECT_DELAY_MS * 2)
            runCurrent()
        }
        assertEquals(startCalls + LiveSurfaceViewModel.MAX_RECONNECT_ATTEMPTS, repo.openStreamCalls)
        assertEquals(LiveSurfaceConnectionStatus.DISCONNECTED, vm.state.value.connectionStatus)

        vm.openOverlay("s-1")
        runCurrent()
        val activeListener = requireNotNull(repo.lastListener)
        activeListener.onReady("s-1", LiveSurfaceState.LIVE, 1L, 5L, LiveSurfaceControlOwner.USER, true, null)
        runCurrent()
        vm.claimControl()
        activeListener.onControlChanged("s-1", 6L, LiveSurfaceControlOwner.USER, null, true)
        runCurrent()
        vm.setTextInputOpen(true)
        vm.editTextDraft("남은 초안")
        runCurrent()
        assertTrue(vm.state.value.textInputOpen)

        repo.listed = listOf(sampleSurface("s-2", epoch = 9L))
        vm.refreshSurfaces()
        runCurrent()
        assertEquals("s-2", vm.state.value.activeSurfaceId)
        assertEquals("", vm.state.value.textInputDraft)
        assertFalse(vm.state.value.textInputOpen)
    }

    @Test
    fun forbiddenErrorStopsReconnectOutOfOrderFrameIsDroppedAndControlLossClearsDraft() = runVmTest {
        val repo = FakeLiveSurfaceRepository(listOf(sampleSurface("s-1")))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
        runCurrent()

        vm.openOverlay("s-1")
        runCurrent()
        val listener = requireNotNull(repo.lastListener)
        listener.onReady("s-1", LiveSurfaceState.LIVE, 1L, 1L, LiveSurfaceControlOwner.USER, true, null)
        runCurrent()

        listener.onFrame(LiveSurfaceFrame(LiveSurfaceFrameHeader(1, LiveSurfaceFrameCodec.PNG, 0, 1L, 10L, 1_000L, 360, 640), byteArrayOf(10)))
        runCurrent()
        assertEquals(10L, vm.state.value.latestFrameHeader?.frameSeq)
        assertEquals(10.toByte(), vm.frameBytes.value?.firstOrNull())

        listener.onFrame(LiveSurfaceFrame(LiveSurfaceFrameHeader(1, LiveSurfaceFrameCodec.PNG, 0, 1L, 9L, 900L, 360, 640), byteArrayOf(9)))
        runCurrent()
        assertEquals(10L, vm.state.value.latestFrameHeader?.frameSeq)
        assertEquals(10.toByte(), vm.frameBytes.value?.firstOrNull())

        vm.claimControl()
        listener.onControlChanged("s-1", 2L, LiveSurfaceControlOwner.USER, null, true)
        runCurrent()
        vm.setTextInputOpen(true)
        vm.editTextDraft("반납 전 초안")
        vm.submitTextInput()
        val staleInputId = requireNotNull(repo.lastSession).sentInputs.single().first
        vm.releaseControl()
        runCurrent()
        assertFalse(vm.state.value.holdsLocalControlLease)
        assertFalse(vm.state.value.textInputOpen)
        assertEquals("", vm.state.value.textInputDraft)
        val noticeAfterRelease = vm.state.value.noticeMessage
        listener.onInputAck(staleInputId, 2L, accepted = true)
        runCurrent()
        assertEquals(noticeAfterRelease, vm.state.value.noticeMessage)

        vm.claimControl()
        listener.onControlChanged("s-1", 3L, LiveSurfaceControlOwner.USER, null, true)
        runCurrent()
        vm.setTextInputOpen(true)
        vm.editTextDraft("권한 상실 전 초안")
        runCurrent()

        listener.onControlChanged("s-1", 4L, LiveSurfaceControlOwner.AGENT, "other", true)
        runCurrent()
        assertFalse(vm.state.value.holdsLocalControlLease)
        assertFalse(vm.state.value.textInputOpen)
        assertEquals("", vm.state.value.textInputDraft)

        listener.onError("forbidden", "접근 권한이 철회됐어요.", retryable = false)
        listener.onDisconnected("forbidden")
        advanceTimeBy(LiveSurfaceViewModel.MAX_RECONNECT_DELAY_MS * 2)
        runCurrent()
        assertFalse(vm.state.value.isOpen)
        assertEquals(LiveSurfaceConnectionStatus.IDLE, vm.state.value.connectionStatus)
        assertEquals(1, repo.openStreamCalls)
    }
}
