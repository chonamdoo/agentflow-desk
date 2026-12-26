package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProviderFailoverPolicyData
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.domain.repository.AccountFailoverRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.notification.OngoingStatusNotifier
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import com.agentflow.mobile.viewmodel.SettingsViewModel
import java.io.File
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.persistentListOf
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
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ResyncServerTest : WiringServerCase() {
    private fun showsOnScreen(vm: RoomThreadViewModel, text: String) {
        await { vm.state.value.room?.messages.orEmpty().any { it.content == text } }
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(text))
        compose.onNodeWithText(text).assertIsDisplayed()
    }

    private fun awaitQuietEvents() {
        var head = ""
        var since = System.nanoTime()
        await {
            val now = sqlite("SELECT COALESCE(MAX(seq), 0) FROM events;")
            if (now != head) {
                head = now
                since = System.nanoTime()
            }
            System.nanoTime() - since > TimeUnit.SECONDS.toNanos(3)
        }
    }

    @Test
    fun theOpenRoomKeepsUpAcrossAServerRestartAndAResync() {
        File(root, "bin/claude").writeText(
            listOf(
                "#!/bin/sh",
                "case \"\$*\" in *--no-session-persistence*) exit 0 ;; esac",
                "IFS= read -r first || first=",
                "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-1\"}'",
            ).joinToString("\n", postfix = "\n"),
        )
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"claude","account":"default","model":"claude-test-model"}]}}""",
        )
        listOf("bot-a" to "점검 봇", "bot-b" to "정리 봇").forEach { (id, name) ->
            call(
                "POST",
                "/api/bots",
                """{"botId":"$id","slug":"$id","displayName":"$name","role":"reviewer","agentHarness":"claude","model":"claude-test-model"}""",
            )
        }
        call("POST", "/api/bots/rooms", """{"roomId":"room-1","name":"점검 방","mode":"standup","memberBotIds":["bot-a","bot-b"]}""")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val vm = RoomThreadViewModel(owner.rooms)
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                RoomThreadScreen(
                    state = state,
                    installedBots = persistentListOf(),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = System.currentTimeMillis(),
                    onEditInput = {},
                    onInsertMention = {},
                    onSendMessage = {},
                    onRetryDelivery = {},
                    onDiscardDelivery = {},
                    onUpdateRoom = { _, _, _ -> },
                    onStopRoom = {},
                    onStopBot = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        compose.runOnIdle { vm.openRoom("room-1") }
        await { vm.state.value.room != null }

        restartDesk()
        call("POST", "/api/bots/rooms/room-1/messages", """{"content":"다시 켠 뒤의 새 말"}""")
        showsOnScreen(vm, "다시 켠 뒤의 새 말")

        awaitQuietEvents()
        sqlite(
            """
            BEGIN IMMEDIATE;
            INSERT INTO p4_room_messages (msg_id, room_id, chain_id, origin_class, author_ref, taint, body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order)
            SELECT 'wiring-missed', 'room-1', NULL, 'owner', 'owner', 0, 'msg:wiring-missed', '지워진 알림의 말', '', NULL, CAST(strftime('%s', 'now') AS INTEGER) * 1000, MAX(seq_order) + 1 FROM p4_room_messages WHERE room_id = 'room-1';
            INSERT INTO events (type, payload, ts) VALUES ('wiring.pruned', '{}', '2026-01-01T00:00:00Z');
            INSERT INTO events (type, payload, ts) VALUES ('wiring.kept', '{}', '2026-01-01T00:00:00Z');
            DELETE FROM events WHERE seq < (SELECT MAX(seq) FROM events);
            COMMIT;
            """.trimIndent(),
        )
        showsOnScreen(vm, "지워진 알림의 말")
    }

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

            call("POST", "/api/bots/estop", """{"active":true,"reason":"resync-estop"}""")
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
