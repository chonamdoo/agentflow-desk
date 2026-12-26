package com.agentflow.mobile.e2e

import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProviderFailoverPolicyData
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.domain.repository.AccountFailoverRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.notification.OngoingStatusNotifier
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.viewmodel.SettingsViewModel
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ResyncFollowups3414ServerTest : WiringServerCase() {
    @Test
    fun settingsReconnectResyncRefreshesUpdatedEstopStateFromRealServer() {
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val before = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        assertFalse(before.estop.active)

        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 8)
        val context = RuntimeEnvironment.getApplication()
        val vm = SettingsViewModel(
            devicePrefs = DevicePrefs(context),
            hostRepository = InMemoryHostRepository(listOf(device.host), ownerToken),
            notifier = OngoingStatusNotifier(context),
            accountFailoverRepository = object : AccountFailoverRepository {
                override suspend fun load(): Result<AccountFailoverSnapshot> = Result.success(AccountFailoverSnapshot())
                override suspend fun patchPolicy(
                    provider: ProviderId,
                    autoSwitchOnLimit: Boolean?,
                    backupAccountIds: List<String>?,
                ): Result<ImmutableMap<ProviderId, ProviderFailoverPolicyData>> = error("unused")
            },
            deskRealtime = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = events
                override fun observePersonalEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
                override fun observeSessionEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
            },
        )
        val refreshedActive = AtomicBoolean(false)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            scope.launch {
                vm.reconnectResyncs.collect {
                    val after = device.snapshots.fetchSnapshot().getOrThrow()
                    refreshedActive.set(after.estop.active)
                }
            }
            compose.runOnIdle { vm.syncRealtime(true) }
            compose.waitUntil(5_000) { events.subscriptionCount.value == 1 }

            call("POST", "/api/bots/estop", """{"active":true,"reason":"resync-3414"}""")
            compose.runOnIdle {
                assertTrue(events.tryEmit(DeskRealtimeEvent.Reconnected("resync_required", System.currentTimeMillis())))
            }
            await { refreshedActive.get() }
            assertTrue(refreshedActive.get())
        } finally {
            scope.cancel()
        }
    }
}
