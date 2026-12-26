package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.onAllNodesWithTag
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.LiveSurfaceWsClient
import com.agentflow.mobile.data.repository.LiveSurfaceRepositoryImpl
import com.agentflow.mobile.ui.components.LiveSurfaceChip
import com.agentflow.mobile.viewmodel.LiveSurfaceConnectionStatus
import com.agentflow.mobile.viewmodel.LiveSurfaceViewModel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class LiveSurfaceServerTest : WiringServerCase() {
    private fun createLiveSurfaceViewModel(token: String, hostId: String): LiveSurfaceViewModel {
        val baseUrl = desks.first().baseUrl
        val host = HostProfile(
            id = hostId,
            displayName = "Live Desk",
            baseUrl = baseUrl,
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        val hosts = InMemoryHostRepository(listOf(host), token)
        val registry = ActiveHostRegistry().apply { update(baseUrl, token, host.id, host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(http, json)
        val repo = LiveSurfaceRepositoryImpl(
            hostRepository = hosts,
            api = NetworkModule.provideLiveSurfaceApi(retrofit),
            wsClient = LiveSurfaceWsClient(http),
        )
        return LiveSurfaceViewModel(repo)
    }

    private fun createLiveSurface(sessionId: String): String = call(
        "POST",
        "/api/sessions/$sessionId/live-surfaces",
        """{"kind":"chrome","viewerMode":"mobile_single","maxFps":10}""",
    ).text("surfaceId")

    @Test
    fun listsEmptyLiveSurfacesFromRealServerAndHidesChipWhenNoneOpen() {
        val sessionId = createSession("실시간 화면")
        val vm = createLiveSurfaceViewModel(pairedToken(MobileScope.MOBILE_STANDARD), "live-surface-host")

        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                LiveSurfaceChip(state = state, onOpen = {})
            }
        }
        compose.runOnIdle {
            vm.attachSession(sessionId, available = true, isReadOnly = false)
        }
        await { !vm.state.value.loading }

        assertEquals(null, vm.state.value.errorMessage)
        assertTrue(vm.state.value.surfaces.isEmpty())
        assertFalse(vm.state.value.isOpen)
        compose.onAllNodesWithTag("live-surface-chip").assertCountEquals(0)
        compose.runOnIdle { vm.detachSession() }
    }

    @Test
    fun createOpenCloseAndIdleWaitRemovesSurfaceOnRefresh() {
        val sessionId = createSession("실시간 화면 수명주기")
        val surfaceId = createLiveSurface(sessionId)
        val vm = createLiveSurfaceViewModel(pairedToken(MobileScope.MOBILE_STANDARD), "live-surface-lifecycle")

        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                LiveSurfaceChip(state = state, onOpen = {})
            }
        }
        try {
            compose.runOnIdle {
                vm.attachSession(sessionId, available = true, isReadOnly = false)
            }
            await { !vm.state.value.loading && vm.state.value.surfaces.any { it.surfaceId == surfaceId } }
            compose.onAllNodesWithTag("live-surface-chip").assertCountEquals(1)

            compose.runOnIdle {
                vm.openOverlay(surfaceId)
            }
            await { vm.state.value.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED }

            compose.runOnIdle {
                vm.closeOverlay()
            }
            assertFalse(vm.state.value.isOpen)

            Thread.sleep(3_000L)

            compose.runOnIdle {
                vm.refreshSurfaces()
            }
            await { !vm.state.value.loading && vm.state.value.surfaces.none { it.surfaceId == surfaceId } }
            assertEquals(null, vm.state.value.errorMessage)
            compose.onAllNodesWithTag("live-surface-chip").assertCountEquals(0)
        } finally {
            compose.runOnIdle { vm.detachSession() }
        }
    }

    @Test
    fun twoViewersKeepLocalControlLeaseScopedToClaimingViewer() {
        val sessionId = createSession("실시간 화면 제어권")
        val surfaceId = createLiveSurface(sessionId)
        val viewerA = createLiveSurfaceViewModel(pairedToken(MobileScope.MOBILE_STANDARD), "live-viewer-a")
        val viewerB = createLiveSurfaceViewModel(pairedToken(MobileScope.MOBILE_STANDARD), "live-viewer-b")

        compose.setContent {
            AgentFlowTheme {}
        }
        try {
            compose.runOnIdle {
                viewerA.attachSession(sessionId, available = true, isReadOnly = false)
                viewerB.attachSession(sessionId, available = true, isReadOnly = false)
            }
            await {
                viewerA.state.value.surfaces.any { it.surfaceId == surfaceId } &&
                    viewerB.state.value.surfaces.any { it.surfaceId == surfaceId }
            }

            compose.runOnIdle {
                viewerA.openOverlay(surfaceId)
                viewerB.openOverlay(surfaceId)
            }
            await {
                viewerA.state.value.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED &&
                    viewerB.state.value.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED
            }

            compose.runOnIdle {
                viewerA.claimControl()
            }
            await {
                viewerA.state.value.holdsLocalControlLease &&
                    viewerB.state.value.activeSurface?.controlOwner == LiveSurfaceControlOwner.USER
            }
            assertTrue(viewerA.state.value.canSendControlInput)
            assertFalse(viewerB.state.value.holdsLocalControlLease)
            assertFalse(viewerB.state.value.canSendControlInput)

            compose.runOnIdle {
                viewerB.claimControl()
            }
            await {
                viewerB.state.value.holdsLocalControlLease &&
                    !viewerA.state.value.holdsLocalControlLease
            }
            assertTrue(viewerB.state.value.canSendControlInput)
            assertFalse(viewerA.state.value.canSendControlInput)
        } finally {
            compose.runOnIdle {
                viewerA.detachSession()
                viewerB.detachSession()
            }
        }
    }

    @Test
    fun hidesLiveSurfaceChipWhenCapabilityAbsentFromRealServerSnapshot() {
        val sessionId = createSession("실시간 화면 기능 없음")
        val surfaceId = createLiveSurface(sessionId)
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val snapshot = kotlinx.coroutines.runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val vm = createLiveSurfaceViewModel(token, "live-cap-absent")

        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                LiveSurfaceChip(state = state, onOpen = {})
            }
        }
        try {
            assertTrue(surfaceId.isNotBlank())
            compose.runOnIdle {
                vm.attachSession(sessionId, available = false, isReadOnly = false)
            }
            compose.waitForIdle()
            assertFalse(vm.state.value.available)
            assertTrue(vm.state.value.surfaces.isEmpty())
            compose.onAllNodesWithTag("live-surface-chip").assertCountEquals(0)
            if (!snapshot.liveSurfaceAvailable) {
                compose.runOnIdle {
                    vm.attachSession(sessionId, available = snapshot.liveSurfaceAvailable, isReadOnly = false)
                }
                compose.waitForIdle()
                compose.onAllNodesWithTag("live-surface-chip").assertCountEquals(0)
            }
        } finally {
            compose.runOnIdle { vm.detachSession() }
        }
    }
}
