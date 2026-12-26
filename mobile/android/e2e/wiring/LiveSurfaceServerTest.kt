package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.onAllNodesWithTag
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.LiveSurfaceWsClient
import com.agentflow.mobile.data.repository.LiveSurfaceRepositoryImpl
import com.agentflow.mobile.ui.components.LiveSurfaceChip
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
    @Test
    fun listsEmptyLiveSurfacesFromRealServerAndHidesChipWhenNoneOpen() {
        val sessionId = createSession("실시간 화면")
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val baseUrl = desks.first().baseUrl
        val host = HostProfile(
            id = "live-surface-host",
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
        val vm = LiveSurfaceViewModel(repo)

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
}
