package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.view.View
import java.io.ByteArrayOutputStream
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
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
import com.agentflow.mobile.core.model.LiveSurfaceTarget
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
            back = kind == LiveSurfaceKind.ANDROID || kind == LiveSurfaceKind.CHROME,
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
        var claimCalls = 0
        var ackedFrames = mutableListOf<Pair<Long, Long>>()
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

        override suspend fun createSurface(
            sessionId: String,
            kind: LiveSurfaceKind,
            targetId: String?,
        ): Result<LiveSurfaceSummary> = Result.failure(LiveSurfaceHttpException(503, "unavailable"))

        override suspend fun deleteSurface(surfaceId: String): Result<Unit> = Result.success(Unit)

        override suspend fun listAndroidTargets(): Result<List<LiveSurfaceTarget>> = Result.success(emptyList())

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
                    override fun claimControl(expectedEpoch: Long): Boolean {
                        claimCalls += 1
                        return true
                    }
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
                    override fun sendFrameAck(generation: Long, frameSeq: Long): Boolean {
                        ackedFrames += generation to frameSeq
                        return true
                    }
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
        vm.attachSession("sess-1", capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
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
        assertEquals("넘겨받기를 먼저 눌러 주세요.", vm.state.value.noticeMessage)

        vm.claimControl()
        vm.claimControl()
        assertEquals(1, repo.claimCalls)
        repo.lastListener?.onControlChanged("s-and", 4L, LiveSurfaceControlOwner.USER, "나", true)
        runCurrent()
        assertTrue(vm.state.value.holdsLocalControlLease)
        assertEquals("이제 내가 다뤄요", vm.state.value.noticeMessage)

        repo.surfacesToReturn = listOf(surface(owner = LiveSurfaceControlOwner.AGENT, epoch = 2L))
        vm.refreshSurfaces()
        runCurrent()
        assertEquals(4L, vm.state.value.activeSurface?.controlEpoch)
        assertEquals(LiveSurfaceControlOwner.USER, vm.state.value.activeSurface?.controlOwner)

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

        vm.editTextDraft("남은 초안")
        repo.surfacesToReturn = listOf(surface(id = "s-and"), surface(id = "s-ios", kind = LiveSurfaceKind.IOS))
        vm.refreshSurfaces()
        runCurrent()
        vm.switchSurface("s-ios")
        runCurrent()
        assertEquals("", vm.state.value.textInputDraft)

        vm.onAppBackgrounded()
        assertEquals(listOf("backgrounded"), repo.pausedReasons)

        repo.lastListener?.onControlChanged("s-ios", 5L, LiveSurfaceControlOwner.USER, "다른 기기", true)
        runCurrent()
        assertFalse(vm.state.value.holdsLocalControlLease)
        vm.detachSession("s-other")
        assertEquals("sess-1", vm.state.value.sessionId)
        vm.detachSession("sess-1")
    }

    @Test
    fun autoClaimsOnHomeAndTextInputAndSchedulesIdleRefreshAfterClose() = runTest {
        val noPointer = surface(
            owner = LiveSurfaceControlOwner.AGENT,
            epoch = 3L,
            actions = LiveSurfaceActionCapabilities(
                tap = false,
                swipe = false,
                unicodeText = true,
                home = true,
                back = true,
                enter = true,
            ),
        )
        val repo = FakeLiveSurfaceRepo(listOf(noPointer))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
        runCurrent()
        vm.openOverlay()
        runCurrent()
        repo.lastListener?.onReady(
            "s-and",
            LiveSurfaceState.LIVE,
            1L,
            3L,
            LiveSurfaceControlOwner.AGENT,
            true,
            null,
        )
        runCurrent()

        vm.sendKey(LiveSurfaceKey.HOME)
        assertEquals(1, repo.claimCalls)
        assertTrue(repo.sentInputs.isEmpty())
        repo.lastListener?.onControlChanged("s-and", 4L, LiveSurfaceControlOwner.USER, "나", true)
        runCurrent()
        assertEquals("이제 내가 다뤄요", vm.state.value.noticeMessage)
        assertEquals(LiveSurfaceInputAction.Key(LiveSurfaceKey.HOME), repo.sentInputs.single().second)

        vm.sendTap(0.5, 0.5)
        vm.sendSwipe(0.1, 0.2, 0.8, 0.2)
        assertEquals(1, repo.sentInputs.size)

        val listBeforeClose = repo.listCalls
        vm.closeOverlay()
        runCurrent()
        assertEquals(listBeforeClose + 1, repo.listCalls)
        advanceTimeBy(LiveSurfaceViewModel.IDLE_DELETE_REFRESH_DELAY_MS)
        runCurrent()
        assertEquals(listBeforeClose + 2, repo.listCalls)
        vm.detachSession("sess-1")
    }

    @Test
    fun terminalTicket404AndSensitiveRedactionClearFramesAndStopReconnect() = runTest {
        val repo = FakeLiveSurfaceRepo(listOf(surface()))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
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
        assertFalse(vm.state.value.isOpen)
        assertEquals(LiveSurfaceConnectionStatus.IDLE, vm.state.value.connectionStatus)
        assertTrue(vm.state.value.errorMessage != null)
        assertTrue(vm.state.value.surfaces.isEmpty())
        assertNull(vm.frameBytes.value)
        vm.detachSession("sess-1")
    }

    @Test
    fun disconnectSchedulesBackoffReconnectAndCancelsCleanlyOnClose() = runTest {
        val repo = FakeLiveSurfaceRepo(listOf(surface()))
        val vm = LiveSurfaceViewModel(repo, jitterRandom = { 0.5 })
        vm.attachSession("sess-1", capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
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
        vm.attachSession("sess-1", capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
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
            capabilities = ALL_LIVE_CAPABILITIES,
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
    fun connectedErrorBannerIsVisibleAndOtherUserShowsTakeoverWithEnabledHomeAndBack() {
        val state = LiveSurfaceUiState(
            sessionId = "sess-1",
            capabilities = ALL_LIVE_CAPABILITIES,
            isReadOnly = false,
            surfaces = persistentListOf(surface(owner = LiveSurfaceControlOwner.USER)),
            activeSurfaceId = "s-and",
            isOpen = true,
            connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
            holdsLocalControlLease = false,
            errorMessage = "제어권이 바뀌었어요.",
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
        compose.onNodeWithTag("live-surface-home").assertIsEnabled()
        compose.onNodeWithTag("live-surface-more").performClick()
        compose.onNodeWithTag("live-surface-back").assertIsEnabled()
        compose.onNodeWithTag("live-surface-error-notice").assertExists()
        compose.onNodeWithText("다른 기기에서 다루는 중").assertExists()
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h760dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun captureLiveSurfaceAt320dpLightAndDark() {
        val outDir = File(System.getProperty("af.evidence.dir") ?: "build/reports/screenshots/live-surface")
        val sampleJpeg = buildSampleFrameJpeg()
        val sampleHeader = LiveSurfaceFrameHeader(
            version = 1,
            codec = LiveSurfaceFrameCodec.JPEG,
            rotationDeg = 0,
            generation = 1L,
            frameSeq = 7L,
            timestampMs = 1_798_296_720_000L,
            width = 360,
            height = 640,
        )
        val androidSurface = surface(id = "s-and", kind = LiveSurfaceKind.ANDROID, name = "Pixel 10")
        val iosSurface = surface(id = "s-ios", kind = LiveSurfaceKind.IOS, name = "iPhone 17")
        val androidState = LiveSurfaceUiState(
            sessionId = "sess-1",
            capabilities = ALL_LIVE_CAPABILITIES,
            isReadOnly = false,
            surfaces = persistentListOf(androidSurface, iosSurface),
            activeSurfaceId = "s-and",
            isOpen = true,
            connectionStatus = LiveSurfaceConnectionStatus.CONNECTED,
            holdsLocalControlLease = true,
            latestFrameHeader = sampleHeader,
            lastFrameAt = "2026-12-26T14:52:00Z",
        )
        val iosReconnectState = androidState.copy(
            activeSurfaceId = "s-ios",
            connectionStatus = LiveSurfaceConnectionStatus.RECONNECTING,
            holdsLocalControlLease = false,
            latestFrameHeader = null,
            sensitiveRedacted = false,
        )
        var darkTheme by mutableStateOf(false)
        var currentState by mutableStateOf(androidState)
        var currentFrame by mutableStateOf<ByteArray?>(sampleJpeg)
        var renderedSeq by mutableStateOf<Long?>(null)
        var hostView: View? = null

        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                hostView = LocalView.current
                Column(modifier = Modifier.fillMaxSize()) {
                    LiveSurfaceChip(state = currentState, onOpen = {})
                    LiveSurfaceMirrorContent(
                        state = currentState,
                        frameBytes = currentFrame,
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
                        onFrameRendered = { _, seq -> renderedSeq = seq },
                    )
                }
            }
        }
        compose.waitUntil(5_000L) {
            compose.onAllNodesWithTag("live-surface-frame-image").fetchSemanticsNodes().isNotEmpty() &&
                renderedSeq == 7L
        }
        savePng(renderView { hostView }, File(outDir, "live-surface-android-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        savePng(renderView { hostView }, File(outDir, "live-surface-android-dark-320.png"))
        compose.runOnIdle {
            darkTheme = false
            currentState = iosReconnectState
            currentFrame = null
        }
        savePng(renderView { hostView }, File(outDir, "live-surface-ios-reconnect-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        savePng(renderView { hostView }, File(outDir, "live-surface-ios-reconnect-dark-320.png"))
    }

    private fun buildSampleFrameJpeg(): ByteArray {
        val bmp = Bitmap.createBitmap(360, 640, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        canvas.drawColor(Color.rgb(244, 244, 245))
        paint.color = Color.rgb(24, 24, 27)
        canvas.drawRect(0f, 0f, 360f, 72f, paint)
        paint.color = Color.WHITE
        paint.textSize = 24f
        canvas.drawText("Pixel 10 Preview", 24f, 46f, paint)
        paint.color = Color.WHITE
        canvas.drawRoundRect(24f, 96f, 336f, 224f, 16f, 16f, paint)
        paint.color = Color.rgb(63, 63, 70)
        paint.textSize = 20f
        canvas.drawText("AgentFlow Demo Screen", 44f, 146f, paint)
        paint.color = Color.rgb(161, 161, 170)
        canvas.drawRoundRect(44f, 168f, 240f, 186f, 8f, 8f, paint)
        paint.color = Color.rgb(24, 24, 27)
        canvas.drawRoundRect(24f, 540f, 336f, 604f, 24f, 24f, paint)
        paint.color = Color.WHITE
        canvas.drawText("Continue", 132f, 580f, paint)
        val out = ByteArrayOutputStream()
        bmp.compress(Bitmap.CompressFormat.JPEG, 92, out)
        return out.toByteArray()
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
