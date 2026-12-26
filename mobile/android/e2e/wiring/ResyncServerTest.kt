package com.agentflow.mobile.e2e

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToNode
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.viewmodel.HomeViewModel
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import com.agentflow.mobile.viewmodel.SettingsViewModel
import java.io.File
import java.io.FileOutputStream
import java.security.Security
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowLooper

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
    @Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun settingsReconnectResyncRefreshesUpdatedEstopStateFromRealServer() {
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val liveDesk = desks.first()
        val app = RuntimeEnvironment.getApplication()
        val store = EncryptedHostProfileStore(app, KeystoreTokenCipher(), json)
        val profile = HostProfile(
            id = "live-resync-3414",
            displayName = "Live Desk",
            baseUrl = liveDesk.baseUrl,
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        SoftwareAndroidKeyStore.key.set(null)
        Security.addProvider(SoftwareAndroidKeyStore)
        runBlocking {
            store.saveProfiles(listOf(profile))
            store.saveToken(profile.id, ownerToken)
        }
        val scenario = ActivityScenario.launch(MainActivity::class.java)
        val resyncCount = AtomicInteger(0)
        val collectorScope = CoroutineScope(Dispatchers.Main.immediate)
        var collectorJob: kotlinx.coroutines.Job? = null
        try {
            lateinit var homeVm: HomeViewModel
            lateinit var settingsVm: SettingsViewModel
            scenario.onActivity {
                homeVm = ViewModelProvider(it)[HomeViewModel::class.java]
                settingsVm = ViewModelProvider(it)[SettingsViewModel::class.java]
                collectorJob = collectorScope.launch {
                    settingsVm.reconnectResyncs.collect { resyncCount.incrementAndGet() }
                }
            }
            compose.waitUntil(15_000) {
                compose.waitForIdle()
                homeVm.state.value.snapshot != null
            }
            assertFalse(homeVm.state.value.snapshot!!.estop.active)

            sqlite(
                """
                BEGIN IMMEDIATE;
                INSERT INTO desk_flags (key, value, updated_at)
                VALUES ('estop', 'true', CAST(strftime('%s', 'now') AS INTEGER) * 1000)
                ON CONFLICT(key) DO UPDATE SET value = 'true', updated_at = excluded.updated_at;
                INSERT INTO desk_flags (key, value, updated_at)
                VALUES ('estop_epoch', CAST(COALESCE((SELECT CAST(value AS INTEGER) FROM desk_flags WHERE key = 'estop_epoch'), 0) + 1 AS TEXT), CAST(strftime('%s', 'now') AS INTEGER) * 1000)
                ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at;
                INSERT INTO events (type, payload, ts) VALUES ('wiring.pruned', '{}', '2026-01-01T00:00:00Z');
                INSERT INTO events (type, payload, ts) VALUES ('wiring.kept', '{}', '2026-01-01T00:00:00Z');
                DELETE FROM events WHERE seq < (SELECT MAX(seq) FROM events);
                COMMIT;
                """.trimIndent(),
            )
            restartDesk()

            compose.waitUntil(15_000) {
                ShadowLooper.idleMainLooper(3, TimeUnit.SECONDS)
                compose.waitForIdle()
                resyncCount.get() >= 1 && homeVm.state.value.snapshot?.estop?.active == true
            }
            assertTrue("Expected SettingsViewModel.reconnectResyncs emission", resyncCount.get() >= 1)
            assertTrue(homeVm.state.value.snapshot!!.estop.active)

            val outDir = File(System.getProperty("af.evidence.dir") ?: "build/reports/screenshots/resync-3690")
            scenario.onActivity { activity ->
                val decor = activity.window.decorView
                savePng(renderView(decor), File(outDir, "resync-estop-light-320.png"))
            }
        } finally {
            collectorJob?.cancel()
            scenario.close()
            runBlocking {
                store.saveProfiles(emptyList())
                store.saveToken(profile.id, null)
            }
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h740dp-night-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun captureResyncEstopDark320dp() {
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val liveDesk = desks.first()
        val app = RuntimeEnvironment.getApplication()
        val store = EncryptedHostProfileStore(app, KeystoreTokenCipher(), json)
        val profile = HostProfile(
            id = "live-resync-3414-dark",
            displayName = "Live Desk",
            baseUrl = liveDesk.baseUrl,
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        SoftwareAndroidKeyStore.key.set(null)
        Security.addProvider(SoftwareAndroidKeyStore)
        runBlocking {
            store.saveProfiles(listOf(profile))
            store.saveToken(profile.id, ownerToken)
        }
        sqlite(
            """
            INSERT INTO desk_flags (key, value, updated_at)
            VALUES ('estop', 'true', CAST(strftime('%s', 'now') AS INTEGER) * 1000)
            ON CONFLICT(key) DO UPDATE SET value = 'true', updated_at = excluded.updated_at;
            """.trimIndent(),
        )
        val scenario = ActivityScenario.launch(MainActivity::class.java)
        try {
            lateinit var homeVm: HomeViewModel
            scenario.onActivity { homeVm = ViewModelProvider(it)[HomeViewModel::class.java] }
            compose.waitUntil(15_000) {
                compose.waitForIdle()
                homeVm.state.value.snapshot?.estop?.active == true
            }
            val outDir = File(System.getProperty("af.evidence.dir") ?: "build/reports/screenshots/resync-3690")
            scenario.onActivity { activity ->
                val decor = activity.window.decorView
                savePng(renderView(decor), File(outDir, "resync-estop-dark-320.png"))
            }
        } finally {
            scenario.close()
            runBlocking {
                store.saveProfiles(emptyList())
                store.saveToken(profile.id, null)
            }
        }
    }

    private fun renderView(view: View): Bitmap {
        compose.waitForIdle()
        val width = view.width.coerceAtLeast(1)
        val height = view.height.coerceAtLeast(1)
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        view.draw(Canvas(bitmap))
        return bitmap
    }

    private fun savePng(bitmap: Bitmap, target: File) {
        target.parentFile?.mkdirs()
        FileOutputStream(target).use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }
}
