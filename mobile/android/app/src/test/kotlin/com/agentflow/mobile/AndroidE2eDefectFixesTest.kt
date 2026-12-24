package com.agentflow.mobile

import androidx.compose.ui.test.junit4.v2.createComposeRule
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.HomeReducer
import com.agentflow.mobile.domain.mvi.HomeUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xxhdpi")
class AndroidE2eDefectFixesTest {
    @get:Rule
    val composeRule = createComposeRule()

    private fun sampleHost(scope: String = MobileScope.MOBILE_STANDARD.wire) = HostProfile(
        id = "h1",
        displayName = "로컬 Desk",
        baseUrl = "http://10.0.2.2:19122",
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        scope = scope,
        isActive = true,
    )

    private fun sampleSnapshot() = DeskSnapshot(
        serverVersion = "0.7.14",
        generatedAt = "2026-12-13T00:00:00Z",
        estop = EstopState(active = false),
        bots = emptyList(),
        approvals = emptyList(),
        rooms = emptyList(),
        boardCards = emptyList(),
        notifications = emptyList(),
        evidence = emptyList(),
        orchestratorSessionId = "sess-home",
    )

    @Test
    fun homeReducerRetainsConnectionLostAcrossRefreshUntilSnapshotRecovers() {
        val host = sampleHost()
        val snapshot = sampleSnapshot()
        val loaded = HomeUiState(activeHost = host, snapshot = snapshot)
        assertFalse(loaded.isHostOffline)

        val failed = HomeReducer.reduce(loaded, HomeUiIntent.LoadFailed("Failed to connect to /10.0.2.2:19122")).state
        assertTrue(failed.connectionLost)
        assertTrue(failed.isHostOffline)

        val refreshing = HomeReducer.reduce(failed, HomeUiIntent.Refresh).state
        assertTrue(refreshing.connectionLost)
        assertTrue(refreshing.isHostOffline)

        val recovered = HomeReducer.reduce(refreshing, HomeUiIntent.SnapshotLoaded(snapshot)).state
        assertFalse(recovered.connectionLost)
        assertFalse(recovered.isHostOffline)
    }
}
