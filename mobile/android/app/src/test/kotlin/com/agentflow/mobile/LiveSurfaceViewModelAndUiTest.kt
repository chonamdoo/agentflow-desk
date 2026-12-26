package com.agentflow.mobile

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.LiveSurfaceGeometry
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceKey
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTicket
import com.agentflow.mobile.domain.repository.LiveSurfaceEventListener
import com.agentflow.mobile.domain.repository.LiveSurfaceRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceStreamSession
import com.agentflow.mobile.ui.components.LiveSurfaceChip
import com.agentflow.mobile.ui.components.LiveSurfaceMirrorOverlay
import com.agentflow.mobile.viewmodel.LiveSurfaceConnectionStatus
import com.agentflow.mobile.viewmodel.LiveSurfaceUiState
import com.agentflow.mobile.viewmodel.LiveSurfaceViewModel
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
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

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
    ) = LiveSurfaceSummary(
        surfaceId = id,
        sessionId = "sess-1",
        kind = kind,
        state = LiveSurfaceState.LIVE,
        displayName = name,
        controlEpoch = epoch,
        controlOwner = owner,
        canControl = canControl,
        geometry = LiveSurfaceGeometry(1080, 2400, 0),
        lastFrameAt = "14:52",
    )

    private class FakeLiveSurfaceRepo(
        val initialSurfaces: List<LiveSurfaceSummary>,
    ) : LiveSurfaceRepository {
        var ticketCalls = 0
        var sentInputs = mutableListOf<LiveSurfaceInputAction>()
        var failNextSend = false
        var lastListener: LiveSurfaceEventListener? = null
        var closedCount = 0

        override suspend fun listSurfaces(sessionId: String) = Result.success(initialSurfaces)
        override suspend fun issueTicket(surfaceId: String): Result<LiveSurfaceTicket> {
            ticketCalls += 1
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
                    override fun sendInput(controlEpoch: Long, action: LiveSurfaceInputAction): Boolean {
                        if (failNextSend) return false
                        sentInputs += action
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
    fun controlGuardsBlockInputsWhenReadonlyOrAgentOwnedAndTextClearsOnlyAfterSendSuccess() = runTest {
        val repo = FakeLiveSurfaceRepo(listOf(surface(owner = LiveSurfaceControlOwner.AGENT)))
        val vm = LiveSurfaceViewModel(repo)
        vm.attachSession("sess-1", available = true, isReadOnly = false)
        runCurrent()
        vm.openOverlay()
        runCurrent()
        repo.lastListener?.onConnected()

        vm.sendTap(0.5, 0.5)
        vm.sendKey(LiveSurfaceKey.HOME)
        vm.editTextDraft("안녕")
        vm.submitTextInput()
        assertTrue(repo.sentInputs.isEmpty())
        assertEquals("안녕", vm.state.value.textInputDraft)

        repo.lastListener?.onControlChanged("s-and", 4L, LiveSurfaceControlOwner.USER, "나", true)
        repo.failNextSend = true
        vm.submitTextInput()
        assertEquals("안녕", vm.state.value.textInputDraft)

        repo.failNextSend = false
        vm.submitTextInput()
        assertEquals("", vm.state.value.textInputDraft)
        assertEquals(1, repo.sentInputs.size)

        vm.updateReadOnly(true)
        vm.sendKey(LiveSurfaceKey.BACK)
        assertEquals(1, repo.sentInputs.size)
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
    fun chipLabelsFollowMirrorSpecAndOverlayShowsReconnectSensitiveAndBackVisibility() {
        val iosSurface = surface(id = "s-ios", kind = LiveSurfaceKind.IOS, name = "iPhone 17")
        val chromeSurface = surface(id = "s-web", kind = LiveSurfaceKind.CHROME, name = "Chrome")
        val state = LiveSurfaceUiState(
            sessionId = "sess-1",
            available = true,
            isReadOnly = false,
            surfaces = persistentListOf(iosSurface, chromeSurface),
            activeSurfaceId = "s-ios",
            isOpen = true,
            connectionStatus = LiveSurfaceConnectionStatus.RECONNECTING,
            lastFrameAt = "14:52",
            sensitiveRedacted = true,
        )
        assertEquals("다시 연결하는 중 · iPhone 17", state.chipLabel)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                LiveSurfaceChip(state = state, onOpen = {})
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
                    onSubmitText = {},
                    onCaptureScreenshot = {},
                )
            }
        }
        compose.onNodeWithTag("live-surface-reconnect-banner").assertExists()
        compose.onNodeWithText("다시 연결").assertExists()
        compose.onNodeWithTag("live-surface-sensitive-notice").assertExists()
        compose.onAllNodesWithTag("live-surface-back").assertCountEquals(0)
    }
}
