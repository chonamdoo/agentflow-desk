package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.printToString
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.data.repository.SessionWorkItemsRepositoryImpl
import com.agentflow.mobile.data.repository.SwarmPlanRepositoryImpl
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.FollowSwarmPlans
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.swarmPlanSlot
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.SWARM_PLAN_READ_ONLY
import com.agentflow.mobile.viewmodel.SwarmPlanViewModel
import java.io.File
import java.security.Security
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

private val PM_PROVIDER = """
    import json, os, sys, urllib.request
    root = os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0])))
    argv = sys.argv[1:]
    servers = {}
    for i, arg in enumerate(argv):
        if arg == "--mcp-config" and i + 1 < len(argv):
            try:
                servers.update(json.load(open(argv[i + 1])).get("mcpServers", {}))
            except Exception:
                continue
    plan = os.path.join(root, "plan.json")
    if "afdesk_pm" in servers and os.path.exists(plan):
        server = servers["afdesk_pm"]
        params = {"name": "plan_slices", "arguments": json.load(open(plan))}
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params}).encode()
        os.remove(plan)
        headers = dict(server.get("headers", {}))
        headers["Content-Type"] = "application/json"
        request = urllib.request.Request(server["url"], data=body, method="POST", headers=headers)
        with open(os.path.join(root, "plan-result.json"), "wb") as out:
            out.write(urllib.request.urlopen(request, timeout=20).read())
    sid = "claude-pm-%d" % os.getpid()
    print(json.dumps({"type": "system", "subtype": "init", "session_id": sid}))
    print(json.dumps({"type": "assistant", "message": {"id": "m" + sid, "content": [{"type": "text", "text": "ok"}]}}))
    print(json.dumps({"type": "result", "subtype": "success", "session_id": sid, "result": "ok"}))
""".trimIndent() + "\n"

private val AF = """
    #!/bin/sh
    root=${'$'}{0%/bin/*}
    case "${'$'}1" in
      host) echo 0190a1b2-c3d4-7e5f-8a9b-00000000f00d ;;
      state-root) exit 1 ;;
      start)
        printf '%s\n' "${'$'}*" >> "${'$'}root/af-start.log"
        /usr/bin/git -C "${'$'}root/work/alpha" worktree add -q -b "af/plan-${'$'}${'$'}" "${'$'}root/wt-${'$'}${'$'}" >&2 || exit 1
        printf '{"run":"af-run-plan-%s","desired":"run","card_state":"RUNNING","worktree":"%s/wt-%s"}\n' "${'$'}${'$'}" "${'$'}root" "${'$'}${'$'}" >> "${'$'}root/runs.jsonl"
        printf '{"run":"af-run-plan-%s","branch":"af/plan-%s","worktree":"%s/wt-%s"}\n' "${'$'}${'$'}" "${'$'}${'$'}" "${'$'}root" "${'$'}${'$'}" ;;
      status)
        case "${'$'}*" in
          *--all*) /usr/bin/sed "s|\"runs\":\[\]|\"runs\":[${'$'}(/bin/cat "${'$'}root/runs.jsonl" 2>/dev/null | /usr/bin/paste -sd, -)]|" "${'$'}root/board.json" ;;
          *) printf '{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}\n' ;;
        esac ;;
      *) exit 0 ;;
    esac
""".trimIndent() + "\n"

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SwarmPlanServerTest : WiringServerCase() {
    private class Seed(val projectId: String, val otherProjectId: String, val pmSession: String)

    private fun run(directory: File, vararg command: String): String {
        val process = ProcessBuilder(*command).directory(directory).redirectErrorStream(true).start()
        val output = process.inputStream.bufferedReader().readText()
        check(process.waitFor() == 0) { "${command.toList()}: $output" }
        return output.trim()
    }

    private fun installFakes() {
        val python = run(root, "python3", "-c", "import sys; print(sys.executable)")
        File(root, "bin/claude").apply {
            writeText("#!$python\n$PM_PROVIDER")
            setExecutable(true)
        }
        val af = File(root, "bin/af").apply {
            writeText(AF)
            setExecutable(true)
        }
        File(root, "data/tools.lock.json").writeText("""{"schema":1,"af":{"path":"${af.absolutePath}"}}""")
    }

    private fun repo(name: String): File {
        val directory = File(root, "work/$name").apply { File(this, "src").mkdirs() }
        File(directory, "src/a.rs").writeText("pub fn a() {}\n")
        File(directory, "src/b.rs").writeText("pub fn b() {}\n")
        run(directory, "git", "init", "-q", "-b", "main")
        run(directory, "git", "add", "-A")
        run(directory, "git", "-c", "user.name=e2e", "-c", "user.email=e2e@example.invalid", "commit", "-q", "-m", "seed")
        return directory.canonicalFile
    }

    private fun register(name: String, directory: File): String =
        call("POST", "/api/projects", """{"name":"$name","path":"${directory.path}"}""").getValue("project").jsonObject.text("id")

    private fun idle(session: String, turns: Int) = await {
        val detail = call("GET", "/api/sessions/$session")
        detail.getValue("turns").jsonArray.size >= turns && detail.getValue("session").jsonObject.text("status") != "running"
    }

    private fun batches(projectId: String) =
        call("GET", "/api/projects/$projectId/swarm/batches?state=all").getValue("batches").jsonArray.map { it.jsonObject }

    private fun slice(name: String, workflow: String?) =
        """{"ref":"$name","task":"Update module $name","ownedPaths":["src/$name.rs"],"acceptanceCommand":"cargo test",
           "provider":"claude","model":"claude-sonnet-4-5"${workflow?.let { ""","composition":"$it"""" }.orEmpty()}}"""

    private fun propose(): Seed {
        installFakes()
        val alpha = repo("alpha")
        val projectId = register("Alpha", alpha)
        val otherProjectId = register("Beta", repo("beta"))
        File(root, "board.json").writeText(
            """{"schema":"af-board/1","projects":[{"id":"$projectId","path":"${alpha.path}","board":{"runs":[],"cards":[],"requests":[]}}],"global":{}}""",
        )
        call("POST", "/api/orchestration/projects/$projectId/pm", """{"provider":"claude"}""")
        val session = call(
            "POST",
            "/api/orchestration/home/project-request",
            """{"content":"bootstrap","targetProjectId":"$projectId","homeMessageId":"hm-1","requestId":"rq-1"}""",
        ).text("sessionId")
        idle(session, 1)
        val head = run(alpha, "git", "rev-parse", "HEAD")
        File(root, "plan.json").writeText("""{"baseOid":"$head","slices":[${slice("a", "bugfix")},${slice("b", null)}]}""")
        call("POST", "/api/sessions/$session/messages", """{"text":"propose"}""")
        await { batches(projectId).size == 1 }
        idle(session, 2)
        return Seed(projectId, otherProjectId, session)
    }

    private fun scopedToken(scope: MobileScope, projectId: String): String {
        val issued = call(
            "POST",
            "/api/network/mobile-pair",
            """{"scope":"${scope.wire}","allowLoopback":true,"projectIds":["$projectId"]}""",
        )
        return call(
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"${issued.text("code")}","deviceName":"wiring","platform":"android","scope":"${scope.wire}","env":"${issued.text("environmentId")}"}""",
            token = null,
        ).text("sessionToken")
    }

    private inner class Phone(token: String, scope: MobileScope = MobileScope.MOBILE_STANDARD) {
        val host = HostProfile(
            id = "live-3281",
            displayName = "Live Desk",
            baseUrl = desks.first().baseUrl.trimEnd('/'),
            scope = scope.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        private val hosts = InMemoryHostRepository(listOf(host), token)
        private val expiry = SessionExpiry()
        private val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        private val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        private val retrofit = NetworkModule.provideRetrofit(http, json)
        val plans = SwarmPlanRepositoryImpl(hosts, registry, NetworkModule.provideSwarmPlanApi(retrofit), expiry, json)

        fun conversation() = ProjectSessionViewModel(
            repository = ProjectSessionRepositoryImpl(hosts, NetworkModule.provideApiService(retrofit)),
            realtimeRepository = DeskRealtimeRepositoryImpl(hosts, DeskRealtimeClient(http), registry, expiry),
            workItemsRepository = SessionWorkItemsRepositoryImpl(hosts, NetworkModule.provideSessionWorkItemsApi(retrofit)),
            hostRepository = hosts,
            sessionExpiry = expiry,
            activePollIntervalMs = 600_000L,
            idlePollIntervalMs = 600_000L,
        )
    }

    private fun refusal(result: Result<*>) = (result.exceptionOrNull() as ParityFailureException).code

    private fun assertOtherPhonesAreRefused(seed: Seed) = runBlocking {
        val readonly = Phone(scopedToken(MobileScope.MOBILE_READONLY, seed.projectId))
        val plan = readonly.plans.plans(readonly.host, seed.projectId).getOrThrow().single()
        assertEquals("forbidden", refusal(readonly.plans.approve(readonly.host, seed.projectId, plan, compositionsShown = true)))
        val outsider = Phone(scopedToken(MobileScope.MOBILE_STANDARD, seed.otherProjectId))
        assertEquals("project_not_found", refusal(outsider.plans.plans(outsider.host, seed.projectId)))
        val old = Phone(pairedToken(MobileScope.MOBILE_STANDARD))
        assertEquals("composition_not_shown", refusal(old.plans.approve(old.host, seed.projectId, plan, compositionsShown = false)))
    }

    private fun assertAReadonlyScreenSaysWhyAndCannotDecide(seed: Seed) {
        val phone = Phone(scopedToken(MobileScope.MOBILE_READONLY, seed.projectId), MobileScope.MOBILE_READONLY)
        val conversation = phone.conversation()
        val decisions = SwarmPlanViewModel(phone.plans)
        var open by mutableStateOf(true)
        compose.setContent {
            val state by conversation.state.collectAsState()
            if (open) {
                AgentFlowTheme {
                    FollowSwarmPlans(phone.host, state.session, conversation.swarmPlanChanges, decisions)
                    ProjectSessionScreen(
                        state = state,
                        scope = MobileScope.MOBILE_READONLY.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        planSlot = swarmPlanSlot(decisions, state.session),
                    )
                }
            }
        }
        compose.runOnIdle { conversation.openSession(seed.pmSession) }
        await { shown("swarm-plan-blocked") }
        compose.onNodeWithTag("swarm-plan-blocked").assertTextEquals(SWARM_PLAN_READ_ONLY)
        compose.onNodeWithTag("swarm-plan-approve").assertIsNotEnabled()
        compose.onNodeWithTag("swarm-plan-reject").assertIsNotEnabled()
        compose.runOnIdle {
            conversation.closeSession(seed.pmSession)
            open = false
        }
        await { !shown("swarm-plan-approve") }
    }

    private fun shown(tag: String) = compose.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()

    private fun open(label: String) {
        await { compose.onAllNodesWithText(label).fetchSemanticsNodes().isNotEmpty() }
        compose.onAllNodesWithText(label).onFirst().performClick()
    }

    @Test
    fun aPlanWithAWorkflowIsShownInThePmConversationAndApprovedFromThere() {
        val seed = propose()
        assertOtherPhonesAreRefused(seed)
        assertAReadonlyScreenSaysWhyAndCannotDecide(seed)
        assertEquals("proposed", batches(seed.projectId).single().text("state"))
        val title = call("GET", "/api/sessions/${seed.pmSession}").getValue("session").jsonObject.text("title")
        val workflow = batches(seed.projectId).single().getValue("slices").jsonArray.map { it.jsonObject }
            .single { it.text("ref") == "a" }.getValue("composition").jsonObject

        SoftwareAndroidKeyStore.key.set(null)
        Security.addProvider(SoftwareAndroidKeyStore)
        val store = EncryptedHostProfileStore(RuntimeEnvironment.getApplication(), KeystoreTokenCipher(), json)
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val host = Phone(token).host
        runBlocking {
            store.saveProfiles(listOf(host))
            store.saveToken(host.id, token)
        }
        try {
            ActivityScenario.launch(MainActivity::class.java).use {
                await { compose.onAllNodes(isSelectable() and hasText("프로젝트")).fetchSemanticsNodes().isNotEmpty() }
                compose.onNode(isSelectable() and hasText("프로젝트")).performClick()
                open("Alpha")
                open("담당 봇")
                open(title)
                await { shown("swarm-plan-approve") && shown("swarm-workflow-a") }
                compose.onNodeWithTag("swarm-workflow-a").performScrollTo()
                await {
                    compose.onAllNodesWithText(workflow.text("sha256").take(12), substring = true)
                        .fetchSemanticsNodes().isNotEmpty()
                }
                await { compose.onAllNodes(hasTestTag("swarm-plan-approve") and isEnabled()).fetchSemanticsNodes().isNotEmpty() }
                compose.onNodeWithTag("swarm-plan-approve").performScrollTo().performClick()
                await { shown("swarm-plan-notice") }
                assertEquals(
                    compose.onNodeWithTag("swarm-plan-notice", useUnmergedTree = true).printToString(),
                    "active",
                    batches(seed.projectId).single().text("state"),
                )
                await { !shown("swarm-plan-approve") && shown("swarm-slice-a") }
            }
        } finally {
            runBlocking {
                store.saveProfiles(emptyList())
                store.saveToken(host.id, null)
            }
        }

        val started = batches(seed.projectId).single().getValue("slices").jsonArray.map { it.jsonObject }
        assertEquals(2, started.count { it["afRunId"] != null && it["afRunId"] != JsonNull })
        val starts = File(root, "af-start.log").readLines()
        assertEquals(2, starts.size)
        assertEquals(1, starts.count { "bugfix" in it })
    }
}
