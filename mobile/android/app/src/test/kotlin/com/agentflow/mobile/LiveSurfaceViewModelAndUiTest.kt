package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceConstants
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.LiveSurfaceFrame
import com.agentflow.mobile.core.model.LiveSurfaceFrameCodec
import com.agentflow.mobile.core.model.LiveSurfaceFrameHeader
import com.agentflow.mobile.core.model.LiveSurfaceGeometry
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceKey
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTicket
import com.agentflow.mobile.core.model.formatLiveSurfaceTime
import com.agentflow.mobile.domain.repository.LiveSurfaceEventListener
import com.agentflow.mobile.domain.repository.LiveSurfaceHttpException
import com.agentflow.mobile.domain.repository.LiveSurfaceRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceStreamSession
import com.agentflow.mobile.ui.components.LiveSurfaceChip
import com.agentflow.mobile.ui.components.LiveSurfaceMirrorContent
import com.agentflow.mobile.ui.components.LiveSurfaceMirrorOverlay
import com.agentflow.mobile.viewmodel.LiveSurfaceConnectionStatus
import com.agentflow.mobile.viewmodel.LiveSurfaceUiState
import com.agentflow.mobile.viewmodel.LiveSurfaceViewModel
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class LiveSurfaceViewModelAndUiTest {
    @get:Rule
    val compose = createComposeRule()

    private val dispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun surface(
        id: String = "s-and",
        kind: LiveSurfaceKind = LiveSurfaceKind.ANDROID,
        name: String = "Pixel 10",
        owner: LiveSurfaceControlOwner = LiveSurfaceControlOwner.USER,
        epoch: Long = 3L,
        canControl: Boolean = true,
        actions: LiveSurfaceActionCapabilities = LiveSurfaceActionCapabilities(
            tap = true,
            swipe = true,
            unicodeText = true,
            home = true,
            back = kind.supportsBackButton,
            enter = true,
        ),
        reasonCode: String? = null,
    ) = LiveSurfaceSummary(
        surfaceId = id,
        sessionId = "sess-1",
        kind = kind,
        state = LiveSurfaceState.LIVE,
        displayName = name,
        actions = actions,
        controlEpoch = epoch,
        controlOwner = owner,
        canControl = canControl,
        geometry = LiveSurfaceGeometry(1080, 2400, 0),
        lastFrameAt = "2026-12-26T14:52:00Z",
        reasonCode = reasonCode,
    )

    private class FakeLiveSurfaceRepo(
        var surfacesToReturn: List<LiveSurfaceSummary>,
    ) : LiveSurfaceRepository {
        var ticketCalls = 0
        var listCalls = 0
        var sentInputs = mutableListOf<Pair<String, LiveSurfaceInputAction>>()
        var failNextSend = false
        var ticketError: Throwable? = null
        var pausedReasons = mutableListOf<String>()
        var lastListener: LiveSurfaceEventListener? = null
        var closedCount = 0

        override suspend fun listSurfaces(sessionId: String): Result<List<LiveSurfaceSummary>> {
            listCalls += 1
            return Result.success(surfacesToReturn)
        }

        override suspend fun issueTicket(surfaceId: String): Result<LiveSurfaceTicket> {
            ticketCalls += 1
            ticketError?.let { return Result.failure(it) }
            return Result.success(
                LiveSurfaceTicket(surfaceId, "lst-$ticketCalls", "/ws/live-surface", "", 30L, "live_surface", true),
            )
        }

        override fun openStream(ticket: LiveSurfaceTicket, listener: LiveSurfaceEventListener): Result<LiveSurfaceStreamSession> {
            lastListener = listener
            return Result.success(
                object : LiveSurfaceStreamSession {
                    override fun claimControl(expectedEpoch: Long) = true
                    override fun releaseControl(controlEpoch: Long) = true
                    override fun sendInput(controlEpoch: Long, action: LiveSurfaceInputAction): String? {
                        if (failNextSend) return null
                        val id = "inp-${sentInputs.size + 1}"
                        sentInputs += id to action
                        return id
                    }
                    override fun pause(reason: String): Boolean {
                        pausedReasons += reason
                        return true
                    }
                    override fun resume(): Boolean = true
                    override fun close(reason: String) {
                        closedCount += 1
                    }
                },
            )
        }
    }

    @Test
    fun localLeaseDistinguishesOtherDeviceAndTextClearsOnlyAfterInputAck() = runTest {
        val repo = FakeLiveSurfaceRepo(listOf(surface(owner = LiveSurfaceControlOwner.USER)))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", available = true, isReadOnly = false)
        runCurrent()
        vm.openOverlay()
        runCurrent()
        repo.lastListener?.onReady(
            "s-and",
            LiveSurfaceState.LIVE,
            1L,
            3L,
            LiveSurfaceControlOwner.USER,
            true,
            null,
        )
        runCurrent()
        assertFalse(vm.state.value.holdsLocalControlLease)

        vm.sendTap(0.5, 0.5)
        assertTrue(repo.sentInputs.isEmpty())

        vm.claimControl()
        repo.lastListener?.onControlChanged("s-and", 4L, LiveSurfaceControlOwner.USER, "나", true)
        runCurrent()
        assertTrue(vm.state.value.holdsLocalControlLease)

        vm.setTextInputOpen(true)
        vm.editTextDraft("안녕")
        vm.submitTextInput()
        assertEquals("안녕", vm.state.value.textInputDraft)
        val inputId = repo.sentInputs.single().first

        repo.lastListener?.onInputAck(inputId, 4L, accepted = false)
        runCurrent()
        assertEquals("안녕", vm.state.value.textInputDraft)
        assertTrue(vm.state.value.errorMessage != null)

        vm.submitTextInput()
        val retryId = repo.sentInputs.last().first
        repo.lastListener?.onInputAck(retryId, 4L, accepted = true)
        runCurrent()
        assertEquals("", vm.state.value.textInputDraft)

        vm.onAppBackgrounded()
        assertEquals(listOf("backgrounded"), repo.pausedReasons)

        repo.lastListener?.onControlChanged("s-and", 5L, LiveSurfaceControlOwner.USER, "다른 기기", true)
        runCurrent()
        assertFalse(vm.state.value.holdsLocalControlLease)
        vm.detachSession()
    }

    @Test
    fun terminalTicket404AndSensitiveRedactionClearFramesAndStopReconnect() = runTest {
        val repo = FakeLiveSurfaceRepo(listOf(surface()))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", available = true, isReadOnly = false)
        runCurrent()
        vm.openOverlay()
        runCurrent()

        repo.lastListener?.onFrame(
            LiveSurfaceFrame(
                LiveSurfaceFrameHeader(1, LiveSurfaceFrameCodec.JPEG, 0, 1L, 1L, 1_798_296_720_000L, 100, 200),
                byteArrayOf(1, 2, 3),
            ),
        )
        runCurrent()
        assertTrue(vm.frameBytes.value != null)
        assertTrue(formatLiveSurfaceTime(vm.state.value.lastFrameAt)?.matches(Regex("\\d{2}:\\d{2}:\\d{2}")) == true)

        repo.lastListener?.onError(LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN, "redacted", false)
        runCurrent()
        assertNull(vm.frameBytes.value)

        repo.surfacesToReturn = emptyList()
        repo.ticketError = LiveSurfaceHttpException(404, "not found")
        vm.reconnect()
        runCurrent()
        val ticketsAfter404 = repo.ticketCalls
        advanceTimeBy(30_000L)
        runCurrent()
        assertEquals(ticketsAfter404, repo.ticketCalls)
        assertEquals(LiveSurfaceConnectionStatus.DISCONNECTED, vm.state.value.connectionStatus)
        assertTrue(vm.state.value.surfaces.isEmpty())
        vm.detachSession()
    }

    @Test
    fun disconnectSchedulesBackoffReconnectAndCancelsCleanlyOnClose() = runTest {
        val repo = FakeLiveSurfaceRepo(listOf(surface()))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", available = true, isReadOnly = false)
        runCurrent()
        vm.openOverlay()
        runCurrent()
        assertEquals(1, repo.ticketCalls)

        repo.lastListener?.onDisconnected("network drop")
        runCurrent()
        assertEquals(LiveSurfaceConnectionStatus.RECONNECTING, vm.state.value.connectionStatus)

        advanceTimeBy(1_000L)
        runCurrent()
        assertEquals(2, repo.ticketCalls)

        vm.closeOverlay()
        val ticketsAfterClose = repo.ticketCalls
        val closedAfterClose = repo.closedCount
        advanceTimeBy(30_000L)
        runCurrent()
        assertEquals(ticketsAfterClose, repo.ticketCalls)
        assertTrue(closedAfterClose >= 1)
    }

    @Test
    fun backgroundThreadDisconnectRacingWithCloseOverlayLeavesNoOrphanReconnect() = runTest {
        val repo = FakeLiveSurfaceRepo(listOf(surface()))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", available = true, isReadOnly = false)
        runCurrent()
        vm.openOverlay()
        runCurrent()
        val listener = requireNotNull(repo.lastListener)
        val ticketsBefore = repo.ticketCalls

        val bg = Thread { listener.onDisconnected("bg drop") }
        bg.start()
        bg.join()
        vm.closeOverlay()
        advanceTimeBy(30_000L)
        runCurrent()

        assertEquals(ticketsBefore, repo.ticketCalls)
        assertEquals(LiveSurfaceConnectionStatus.IDLE, vm.state.value.connectionStatus)
    }

    @Test
    fun overlayRespectsServerActionsOtherDeviceLabelAndDeviceLocked() {
        val noBackOrHome = surface(
            id = "s-locked",
            kind = LiveSurfaceKind.ANDROID,
            name = "Pixel 10",
            owner = LiveSurfaceControlOwner.USER,
            actions = LiveSurfaceActionCapabilities(tap = true, swipe = true, unicodeText = false, home = false, back = false),
            reasonCode = LiveSurfaceConstants.ERROR_DEVICE_LOCKED,
        )
        val state = LiveSurfaceUiState(
            sessionId = "sess-1",
            available = true,
            isReadOnly = false,
            surfaces = persistentListOf(noBackOrHome),
            activeSurfaceId = "s-locked",
            isOpen = true,
            connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
            holdsLocalControlLease = false,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                LiveSurfaceMirrorOverlay(
                    state = state,
                    frameBytes = null,
                    onClose = {},
                    onSwitchSurface = {},
                    onReconnect = {},
                    onClaimControl = {},
                    onReleaseControl = {},
                    onTap = { _, _ -> },
                    onKey = {},
                    onToggleTextInput = {},
                    onEditTextDraft = {},
                    onSubmitText = { _ -> },
                    onCaptureScreenshot = {},
                )
            }
        }
        compose.onAllNodesWithTag("live-surface-home").assertCountEquals(0)
        compose.onAllNodesWithTag("live-surface-back").assertCountEquals(0)
        compose.onNodeWithTag("live-surface-locked-notice").assertExists()
    }

    @Test
    fun agentOwnedAndroidSurfaceDisablesHomeAndBackAndOtherUserShowsTakeover() {
        val state = LiveSurfaceUiState(
            sessionId = "sess-1",
            available = true,
            isReadOnly = false,
            surfaces = persistentListOf(surface(owner = LiveSurfaceControlOwner.USER)),
            activeSurfaceId = "s-and",
            isOpen = true,
            connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
            holdsLocalControlLease = false,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                LiveSurfaceMirrorOverlay(
                    state = state,
                    frameBytes = null,
                    onClose = {},
                    onSwitchSurface = {},
                    onReconnect = {},
                    onClaimControl = {},
                    onReleaseControl = {},
                    onTap = { _, _ -> },
                    onKey = {},
                    onToggleTextInput = {},
                    onEditTextDraft = {},
                    onSubmitText = { _ -> },
                    onCaptureScreenshot = {},
                )
            }
        }
        compose.onNodeWithTag("live-surface-home").assertIsNotEnabled()
        compose.onNodeWithTag("live-surface-back").assertIsNotEnabled()
        compose.onNodeWithText("다른 기기에서 다루는 중").assertExists()
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h760dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun captureLiveSurfaceAt320dpLightAndDark() {
        val outDir = File(System.getProperty("af.evidence.dir") ?: "build/reports/screenshots/live-surface")
        val androidSurface = surface(id = "s-and", kind = LiveSurfaceKind.ANDROID, name = "Pixel 10")
        val iosSurface = surface(id = "s-ios", kind = LiveSurfaceKind.IOS, name = "iPhone 17")
        val androidState = LiveSurfaceUiState(
            sessionId = "sess-1",
            available = true,
            isReadOnly = false,
            surfaces = persistentListOf(androidSurface, iosSurface),
            activeSurfaceId = "s-and",
            isOpen = true,
            connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
            holdsLocalControlLease = true,
            lastFrameAt = "2026-12-26T14:52:00Z",
        )
        val iosReconnectState = androidState.copy(
            activeSurfaceId = "s-ios",
            connectionStatus = LiveSurfaceConnectionStatus.RECONNECTING,
            holdsLocalControlLease = false,
            sensitiveRedacted = false,
        )
        var darkTheme by mutableStateOf(false)
        var currentState by mutableStateOf(androidState)
        var hostView: View? = null

        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                hostView = LocalView.current
                Column(modifier = Modifier.fillMaxSize()) {
                    LiveSurfaceChip(state = currentState, onOpen = {})
                    LiveSurfaceMirrorContent(
                        state = currentState,
                        frameBytes = null,
                        onClose = {},
                        onSwitchSurface = {},
                        onReconnect = {},
                        onClaimControl = {},
                        onReleaseControl = {},
                        onTap = { _, _ -> },
                        onKey = {},
                        onToggleTextInput = {},
                        onEditTextDraft = {},
                        onSubmitText = { _ -> },
                        onCaptureScreenshot = {},
                    )
                }
            }
        }
        savePng(renderView { hostView }, File(outDir, "live-surface-android-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        savePng(renderView { hostView }, File(outDir, "live-surface-android-dark-320.png"))
        compose.runOnIdle {
            darkTheme = false
            currentState = iosReconnectState
        }
        savePng(renderView { hostView }, File(outDir, "live-surface-ios-reconnect-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        savePng(renderView { hostView }, File(outDir, "live-surface-ios-reconnect-dark-320.png"))
    }

    private fun renderView(provider: () -> View?): Bitmap {
        compose.waitForIdle()
        val view = requireNotNull(provider())
        val width = view.width.coerceAtLeast(1)
        val height = view.height.coerceAtLeast(1)
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        view.draw(canvas)
        return bitmap
    }

    private fun savePng(bitmap: Bitmap, target: File) {
        target.parentFile?.mkdirs()
        FileOutputStream(target).use { out ->
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
        }
    }
}
