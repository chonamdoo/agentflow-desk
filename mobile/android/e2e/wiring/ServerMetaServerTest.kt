package com.agentflow.mobile.e2e

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import androidx.compose.material3.Surface
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.liveStreamNoteKo
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import java.io.File
import java.security.Security
import java.time.Instant
import java.time.temporal.ChronoUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h1600dp-xhdpi")
class ServerMetaServerTest : WiringServerCase() {

    private companion object {
        const val ONGOING_ID = 1001
    }

    private val resetsAt: Instant = Instant.now().plus(462, ChronoUnit.MINUTES).truncatedTo(ChronoUnit.SECONDS)

    override fun startServer() {
        startDesk { root -> mapOf("PATH" to "${File(root, "bin").absolutePath}:/usr/bin:/bin") }
        listOf("codex", "agy").forEach { name ->
            File(root, "bin/$name").apply {
                writeText("#!/bin/sh\nexit 1\n")
                setExecutable(true)
            }
        }
        File(root, "bin/claude").apply {
            writeText(
                listOf(
                    "#!/bin/sh",
                    "root=\${0%/bin/*}",
                    "case \"\$*\" in *--no-session-persistence*) exit 0 ;; esac",
                    "IFS= read -r first || first=",
                    "case \"\$* \$first\" in",
                    "  *HOLD_TURN*) i=0; while [ ! -f \"\$root/release\" ] && [ \$i -lt 600 ]; do /bin/sleep 0.1; i=\$((i+1)); done ;;",
                    "  *HIT_LIMIT*) echo 'HTTP 429 quota exceeded · resets $resetsAt' >&2; exit 1 ;;",
                    "  *WRITE_FILE*)",
                    "    /bin/mkdir -p db/migrations && echo 'alter table t add c int;' > db/migrations/001.sql",
                    "    printf '{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"Write\",\"input\":{\"file_path\":\"%s/db/migrations/001.sql\",\"content\":\"alter table t add c int;\"}}]},\"session_id\":\"cl-meta\"}\\n' \"\$PWD\"",
                    "    printf '%s\\n' '{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"toolu_1\",\"content\":\"ok\"}]},\"session_id\":\"cl-meta\"}' ;;",
                    "esac",
                    "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"done\",\"session_id\":\"cl-meta\"}'",
                ).joinToString("\n", postfix = "\n"),
            )
            setExecutable(true)
        }
    }

    private fun git(dir: File, vararg args: String) {
        val process = ProcessBuilder(listOf("git", "-c", "user.name=wiring", "-c", "user.email=wiring@localhost") + args)
            .directory(dir).redirectErrorStream(true).start()
        val output = process.inputStream.bufferedReader().readText()
        check(process.waitFor() == 0) { output }
    }

    private fun active(sessionId: String) =
        sqlite("SELECT COUNT(*) FROM turns WHERE session_id = '$sessionId' AND status IN ('running','starting','queued');")

    private fun send(sessionId: String, text: String) {
        call("POST", "/api/sessions/$sessionId/messages", """{"input":{"text":"$text"}}""")
    }

    @Test
    fun leavingTheAppDropsTheCountAndReturningRestoresItFromTheRealServer() {
        val botId = call("POST", "/api/bots", """{"slug":"meta-bot","displayName":"멈춘 봇","kind":"specialist","role":"ops"}""")
            .getValue("bot").jsonObject.text("botId")
        fun stopRun(run: String) = sqlite(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, " +
                "state, token_budget, created_at, updated_at) VALUES ('$run', '$botId', 'custom', 'chain-$run', 'owner', 0, 2, 1, " +
                "'NEEDS_YOU', 1000, 1, 1);",
        )
        stopRun("run-first")

        val app = RuntimeEnvironment.getApplication()
        Shadows.shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val manager = app.getSystemService(NotificationManager::class.java)
        fun ongoing() = Shadows.shadowOf(manager).getNotification(ONGOING_ID)
            ?.extras?.getCharSequence(Notification.EXTRA_TITLE)?.toString()

        SoftwareAndroidKeyStore.key.set(null)
        Security.addProvider(SoftwareAndroidKeyStore)
        val store = EncryptedHostProfileStore(app, KeystoreTokenCipher(), json)
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val host = Device(token, MobileScope.MOBILE_STANDARD.wire).host
        runBlocking {
            store.saveProfiles(listOf(host))
            store.saveToken(host.id, token)
        }
        val scenario = ActivityScenario.launch(MainActivity::class.java)
        try {
            await { ongoing() == BoardProjection.ongoingText(0, 1) }

            scenario.moveToState(Lifecycle.State.CREATED)
            compose.waitForIdle()
            assertNull(ongoing())

            stopRun("run-second")
            scenario.moveToState(Lifecycle.State.RESUMED)
            await { ongoing() == BoardProjection.ongoingText(0, 2) }
        } finally {
            scenario.close()
            runBlocking {
                store.saveProfiles(emptyList())
                store.saveToken(host.id, null)
            }
        }
    }

    @Test
    fun theRealServersAutonomyStreamsTimingRiskConflictAndLimitReachThePhone() {
        val work = File(root, "meta-project").apply { mkdirs() }
        git(work, "init", "-q", "-b", "main")
        File(work, "README.md").writeText("meta\n")
        git(work, "add", "README.md")
        git(work, "commit", "-q", "-m", "init")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"meta","source":{"type":"local","path":"${work.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        call(
            "PATCH",
            "/api/settings",
            """{"autonomy":{"ownerCap":"supervised"},"sessions":{"autoRetry":true},"providers":{"autoSwitchOnLimit":false}}""",
        )
        fun session(title: String) = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"full","cwd":"${work.absolutePath}","projectId":"$projectId","title":"$title"}""",
        ).text("sessionId")

        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val events = mutableListOf<DeskRealtimeEvent>()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        scope.launch { phone.realtime.observeEvents().collect { synchronized(events) { events += it } } }
        try {
            val first = session("권한 확인")
            val second = session("겹치는 대화")
            fun load(id: String) = runBlocking { phone.sessions.loadSession(id).getOrThrow() }

            val created = load(first).session
            assertEquals("full", created.autonomy)
            assertEquals("supervised", created.effectiveAutonomy)
            assertEquals("권한 · 승인 후 수정 · 상한 적용", created.autonomyLineKo)

            fun pushedAutonomy() = synchronized(events) {
                events.filterIsInstance<DeskRealtimeEvent.SessionUpdated>()
                    .any { it.sessionId == first && it.autonomy == "full" && it.effectiveAutonomy == "supervised" }
            }
            var attempt = 0
            while (!pushedAutonomy() && attempt < 40) {
                call("PATCH", "/api/sessions/$first", """{"title":"권한 확인 ${attempt++}"}""")
                Thread.sleep(250)
            }
            assertTrue("session.updated without effectiveAutonomy", pushedAutonomy())

            val providers = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }.providers
            assertEquals(true, providers.entry("claude")?.liveTodoStream)
            assertEquals(true, providers.entry("claude")?.liveSubagentStream)
            assertEquals(true, providers.entry("agy")?.liveTodoStream)
            assertEquals(true, providers.entry("agy")?.liveSubagentStream)
            assertEquals(null, liveStreamNoteKo(providers.entry("agy")))
            assertEquals(
                "이 AI는 하위 작업을 실시간으로 알려 주지 않아요.",
                liveStreamNoteKo(providers.entry("agy")?.copy(liveSubagentStream = false)),
            )

            send(first, "HOLD_TURN")
            await { load(first).turnTiming != null }
            val timing = requireNotNull(load(first).turnTiming)
            assertNotNull(timing.budgetMs)
            val itemId = load(first).messages.first().messageId
            val window = runBlocking { phone.sessions.loadSessionAround(first, itemId).getOrThrow() }
            assertEquals(timing.turnId, window.turnTiming?.turnId)
            File(root, "release").writeText("")
            await { active(first) == "0" }

            send(first, "WRITE_FILE")
            await { File(work, "db/migrations/001.sql").exists() && active(first) == "0" }
            val evidence = runBlocking {
                phone.evidence.loadEvidence(
                    EvidenceTarget("run-meta", projectId, "권한 확인", CardState.PR_OPEN, first, null, emptyList()),
                ).getOrThrow()
            }
            val briefing = requireNotNull(evidence.riskBriefing) { "no riskBriefing: ${evidence.diffUnavailableReason}" }
            assertTrue(briefing.toString(), "db/migrations/001.sql" in briefing.hardestToUndoPaths)

            val conflicts = runBlocking { phone.sessions.loadWorktreeConflicts(projectId, first).getOrThrow() }
            assertEquals(listOf(second), conflicts.map { it.otherSessionId })

            send(first, "HIT_LIMIT")
            await { load(first).limitState?.scheduled == true }
            val limit = requireNotNull(load(first).limitState)
            assertEquals(resetsAt.toEpochMilli(), limit.resetsAtEpochMs)

            val viewModel = ProjectSessionViewModel(
                repository = phone.sessions,
                hostRepository = InMemoryHostRepository(listOf(phone.host)),
            )
            viewModel.openSession(first)
            try {
                await { viewModel.state.value.limitState != null && viewModel.state.value.worktreeConflicts.isNotEmpty() }
                val shown = viewModel.state.value
                compose.setContent {
                    AgentFlowTheme(darkTheme = false) {
                        CompositionLocalProvider(LocalProviderDirectory provides providers) {
                            Surface {
                                ProjectSessionScreen(
                                    state = shown,
                                    scope = MobileScope.MOBILE_STANDARD.wire,
                                    estopActive = false,
                                    hostMode = HostMode.NORMAL,
                                    onEditInput = {},
                                    onSendMessage = {},
                                    onLoadModels = { Result.success(emptyList()) },
                                    onSelectModel = {},
                                    onRetry = {},
                                    onBack = {},
                                )
                            }
                        }
                    }
                }
                compose.onNodeWithText("권한 · 승인 후 수정 · 상한 적용").assertExists()
                compose.onNodeWithTag("session-limit-note").assertExists()
                compose.onNodeWithTag("session-conflict-note").assertExists()
            } finally {
                viewModel.closeSession()
            }
        } finally {
            File(root, "release").writeText("")
            scope.cancel()
        }
    }
}
