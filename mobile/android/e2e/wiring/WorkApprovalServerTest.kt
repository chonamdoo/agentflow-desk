package com.agentflow.mobile.e2e

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.AfActionAnswer
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceImage
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OptionalFieldPatch
import com.agentflow.mobile.core.model.ProviderFailoverPolicyData
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.SwarmBatchState
import com.agentflow.mobile.core.model.SwarmPlanException
import com.agentflow.mobile.core.model.SwarmSlicePatch
import com.agentflow.mobile.core.model.SwarmSliceStatus
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.AfActRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.repository.AfActionRepositoryImpl
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.SwarmBatchRepositoryImpl
import com.agentflow.mobile.domain.mvi.ActionButtonState
import com.agentflow.mobile.domain.repository.AccountFailoverRepository
import com.agentflow.mobile.domain.repository.EvidenceImageRepository
import com.agentflow.mobile.domain.repository.EvidenceRepository
import com.agentflow.mobile.domain.repository.PushQuietHours
import com.agentflow.mobile.domain.repository.PushRegistrationRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.notification.ApprovalNotifier
import com.agentflow.mobile.notification.OngoingStatusNotifier
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.push.PushRegistrar
import com.agentflow.mobile.push.PushTokenSource
import com.agentflow.mobile.ui.screens.SwarmPlanSection
import com.agentflow.mobile.ui.screens.workActions
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import com.agentflow.mobile.viewmodel.SettingsViewModel
import com.agentflow.mobile.viewmodel.SwarmPlanActions
import com.agentflow.mobile.viewmodel.SwarmPlanViewModel
import java.io.File
import java.security.MessageDigest
import java.time.ZoneId
import java.util.Collections
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class WorkApprovalServerTest : WiringServerCase() {
    private val run = "run-2637"
    private val approveArgv = """["continue","--run","$run","--approve","tok-1"]"""
    private val choiceArgv =
        """["decision","answer","--worktree","int-$run","--run","$run","--option","1","--if-unanswered","--","dec-1"]"""
    private val textArgv = """["decision","answer","--worktree","int-$run","--run","$run","--id","dec-2","--text-stdin"]"""

    private val workflowSelector = ".agent-flow/compositions/demo.yaml"
    private val originalWorkflowYaml = """
        id: demo
        version: 1
        kind: graph
        description: custom demo workflow
        entry: spec
        nodes:
          spec:       {kind: spec, phase: spec_pending}
          plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
          work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}
          verify:     {kind: verify, phase: verifying, scope: run}
          review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
          spec_check: {kind: spec_check, phase: verifying}
          done:       {kind: done, disposition: pr}
        routes:
          spec:       {baselined: plan}
          plan:       {validated: work}
          work:       {exited: verify}
          verify:     {green: review, fail: work, error: '@blocked'}
          review:     {approve: spec_check, request-changes: work}
          spec_check: {met: done, unmet: plan}
    """.trimIndent() + "\n"
    private val modifiedWorkflowYaml = originalWorkflowYaml.replace(
        "custom demo workflow",
        "modified demo workflow",
    )

    private fun sha256Hex(text: String): String = MessageDigest.getInstance("SHA-256")
        .digest(text.toByteArray(Charsets.UTF_8))
        .joinToString("") { "%02x".format(it) }

    private fun board(repo: String, actions: List<String>) = """
            {"schema":"af-board/1","state_root":"${File(root, "state").absolutePath}","global":{"hold":null,"roles":[]},"self":{"version":"0.1.0"},
             "projects":[{"id":"proj-2637","path":"$repo","kit":{"version":"2.0.0-alpha.2"},"board":{"schema":"af-board/1",
               "runs":[{"run":"$run","origin":"card:c1","desired":"live","card_state":"NEEDS_YOU","actions":[${actions.joinToString(",")}]}],
               "requests":[],"cards":[{"key":"c1","origin":"card:c1","title":"승인할 작업","provider":"never-seen-provider","host":"h1","request_id":"q1","run":"$run","card_state":"NEEDS_YOU"}],
               "prs":[],"roles":[],"scope":null,"control":{"hold":null},"project":{"id":"proj-2637"},"capacity":{"max_live_runs":2,"counted":1}}}]}
    """.trimIndent()

    private fun startBoard(everyAnswerConsumesItsAction: Boolean = false) {
        val repo = File(root, "work").canonicalPath
        val actions = listOf(
            """{"op":"approve","label":"Approve","approval_id":"tok-1","argv":$approveArgv}""",
            """{"op":"decide","label":"Choose","decision":"dec-1","question":"어느 쪽으로 할까요?","choices":[{"label":"안전한 길 / \"A\"","argv":$choiceArgv}]}""",
            """{"op":"decide","label":"Write","decision":"dec-2","question":"이름은?","input":"text","argv":$textArgv}""",
        )
        File(root, "board.json").writeText(board(repo, actions))
        if (everyAnswerConsumesItsAction) {
            actions.indices.forEach { File(root, "board-$it.json").writeText(board(repo, actions.drop(it + 1))) }
        }
        val af = File(root, "bin/af").apply {
            writeText(
                """
                #!/bin/sh
                case "${'$'}1" in
                  host) echo 11111111-1111-4111-8111-111111111111 ;;
                  state-root) echo '{"resolved":"${File(root, "state").absolutePath}"}' ;;
                  status) /bin/cat "${root.absolutePath}/board.json" ;;
                  continue|decision)
                    if [ -f "${root.absolutePath}/die" ]; then kill -9 ${'$'}${'$'}; fi
                    line="${'$'}{AF_HUMAN_SURFACE:-unset}"
                    for arg in "${'$'}@"; do line="${'$'}line|${'$'}arg"; done
                    case "${'$'}*" in *--text-stdin) line="${'$'}line|stdin=${'$'}(/bin/cat)" ;; esac
                    printf '%s\n' "${'$'}line" >> "${root.absolutePath}/acts.log"
                    for next in "${root.absolutePath}"/board-*.json; do
                      if [ -f "${'$'}next" ]; then /bin/mv "${'$'}next" "${root.absolutePath}/board.json"; fi
                      break
                    done
                    echo '{"ok":true}' ;;
                  *) echo '{"ok":true}' ;;
                esac
                """.trimIndent() + "\n",
            )
            setExecutable(true)
        }
        File(root, "data/tools.lock.json").writeText("""{"schema":1,"af":{"path":"${af.absolutePath}"}}""")
    }

    private fun waitForTarget(phone: Device): EvidenceTarget {
        var target: EvidenceTarget? = null
        await {
            target = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }.evidence.firstOrNull { it.runId == run }
            target?.actions?.size == 3
        }
        return requireNotNull(target)
    }

    private fun acts() = File(root, "acts.log").takeIf { it.exists() }?.readLines().orEmpty()

    private val expectedActs = listOf(
        "1|continue|--run|$run|--approve|tok-1",
        "1|decision|answer|--worktree|int-$run|--run|$run|--option|1|--if-unanswered|--|dec-1",
        "1|decision|answer|--worktree|int-$run|--run|$run|--id|dec-2|--text-stdin|stdin=새 이름",
    )

    private fun answerFor(action: AfActionRef) = when {
        action.takesText -> AfActionAnswer(text = "새 이름")
        action.choices.isNotEmpty() -> AfActionAnswer(choice = action.choices.single())
        else -> AfActionAnswer()
    }

    @Test
    fun theKeysThePhoneBuildsAreTheOnesTheServerExpects() {
        startBoard()
        val phone = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val target = waitForTarget(phone)
        val inbox = call("GET", "/api/snapshot")["inbox"] as JsonArray
        val serverKeys = inbox.map { it.jsonObject }
            .mapNotNull { ((it["resolution"] as? JsonObject)?.get("af") as? JsonObject)?.get("body") as? JsonObject }
            .associate { it.text("index").toInt() to it.text("action_key") }
        assertEquals(serverKeys, target.actions.associate { it.index to it.actionKey })

        target.actions.forEach { action ->
            val answer = answerFor(action)
            call(
                "POST",
                "/api/af/act",
                json.encodeToString(
                    AfActRequestDto.serializer(),
                    AfActRequestDto(
                        project = target.projectId,
                        run = target.runId,
                        op = action.op,
                        index = action.index,
                        actionKey = requireNotNull(action.actionKey),
                        choice = answer.choice?.label,
                        choiceKey = answer.choice?.choiceKey,
                        text = answer.text,
                    ),
                ),
            )
        }
        assertEquals(expectedActs, acts())
    }

    @Test
    fun aPhoneApprovesDecidesAndAnswersFromTheScreenAndAReadonlyPhoneCannot() {
        startBoard(everyAnswerConsumesItsAction = true)
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val target = waitForTarget(phone)
        val refused = runBlocking {
            repository(pairedToken(MobileScope.MOBILE_READONLY), phone).act(target, target.actions.first(), AfActionAnswer()).getOrThrow()
        }
        assertTrue(!refused.accepted)
        assertEquals(emptyList<String>(), acts())

        val stale = target.actions.first().copy(actionKey = "stale")
        val late = runBlocking { repository(token, phone).act(target, stale, AfActionAnswer()).getOrThrow() }
        assertEquals("작업 상태가 바뀌어 실행하지 않았어요. 새 상태를 확인해 주세요.", late.detail)
        assertTrue(late.awaitingSnapshot)
        assertEquals(emptyList<String>(), acts())

        val viewModel = EvidenceViewModel(
            object : EvidenceRepository {
                override suspend fun loadEvidence(target: EvidenceTarget) = Result.failure<EvidenceDetail>(IllegalStateException())
            },
            repository(token, phone),
            object : EvidenceImageRepository {
                override suspend fun load(visual: VisualEvidence) = Result.failure<EvidenceImage>(IllegalStateException())
            },
        )
        var shown by mutableStateOf(target)
        compose.setContent {
            val state by viewModel.state.collectAsState()
            AgentFlowTheme {
                LazyColumn {
                    workActions(shown.actions, state.attempts[run], null, { viewModel.reread(run) }) { action, answer ->
                        viewModel.act(shown, action, answer)
                    }
                }
            }
        }

        fun answer(action: AfActionRef, press: () -> Unit) {
            press()
            await {
                val button = viewModel.state.value.attempts[run]?.button
                assertTrue(button.toString(), button !is ActionButtonState.Refused)
                button is ActionButtonState.Accepted
            }
            await {
                val evidence = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }.evidence
                shown = evidence.firstOrNull { it.runId == run } ?: shown.copy(actions = emptyList())
                viewModel.onSnapshot(evidence)
                val waiting = viewModel.state.value.attempts[run]?.isWaiting == true
                assertTrue("the sent action can be pressed again", waiting || shown.actions.none { it.actionKey == action.actionKey })
                !waiting
            }
        }

        answer(target.actions[0]) { compose.onNodeWithText("승인").performClick() }
        assertEquals(target.actions.drop(1).map { it.actionKey }, shown.actions.map { it.actionKey })
        assertEquals(listOf(0, 1), shown.actions.map { it.index })
        answer(target.actions[1]) { compose.onNodeWithText("안전한 길 / \"A\"").performClick() }
        answer(target.actions[2]) {
            compose.onNodeWithTag("work-action-text-0").performTextInput("새 이름")
            compose.onNodeWithText("답변 보내기").performClick()
        }
        assertEquals(expectedActs, acts())
    }

    @Test
    fun anAfRunThatEndsWithoutAnExitCodeIsNotReportedAsDone() {
        startBoard()
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val target = waitForTarget(phone)
        File(root, "die").createNewFile()

        val outcome = runBlocking { repository(token, phone).act(target, target.actions.first(), AfActionAnswer()).getOrThrow() }

        assertTrue(!outcome.accepted)
        assertTrue(outcome.awaitingSnapshot)
        assertEquals("결과를 확인하지 못했어요. 접수됐을 수 있으니 새 상태를 확인해 주세요.", outcome.detail)
    }

    @Test
    fun swarmPlanListReviseConflictApproveRejectAndRetryWorkOnRealServerAndRefuseReadonly() {
        val workDir = File(root, "work")
        File(workDir, "a.txt").writeText("alpha\n")
        File(workDir, "b.txt").writeText("beta\n")
        File(workDir, "c.txt").writeText("gamma\n")
        File(workDir, "d.txt").writeText("delta\n")
        val workflowFile = File(workDir, workflowSelector).apply {
            parentFile?.mkdirs()
            writeText(originalWorkflowYaml)
        }
        fun runGit(vararg args: String): String {
            val process = ProcessBuilder(listOf("git") + args)
                .directory(workDir)
                .redirectErrorStream(true)
                .start()
            val out = process.inputStream.bufferedReader().readText().trim()
            check(process.waitFor() == 0) { out }
            return out
        }
        runGit("init")
        runGit("add", "a.txt", "b.txt", "c.txt", "d.txt", workflowSelector)
        runGit("-c", "user.name=test", "-c", "user.email=test@example.com", "commit", "-m", "init")
        val baseOid = runGit("rev-parse", "HEAD")
        val repoPath = workDir.canonicalPath
        File(workDir, ".git/agent-flow/kit/kit.json").apply {
            parentFile?.mkdirs()
            writeText("""{"kit":{"version":"0.2.0","capabilities":["run","afdesk/5"]}}""")
        }

        val stateDir = File(root, "state").apply { mkdirs() }
        val boardFile = File(root, "af-board.json")
        val projectBoardFile = File(root, "af-project-board.json")
        val counterFile = File(root, "af-start-count.txt")
        val afBin = File(root, "bin/af").apply {
            writeText(
                """
                #!/bin/sh
                case "${'$'}*" in
                  *"host id"*)
                    printf '11111111-1111-4111-8111-111111111111\n'
                    exit 0 ;;
                  *"state-root"*)
                    printf '{"resolved":"${stateDir.absolutePath}"}\n'
                    exit 0 ;;
                  *"decl check"*)
                    printf '{"ok":true,"expanded":{"nodes":[{"name":"work","kind":"agent_step"},{"name":"done","kind":"done","params":{"disposition":"pr"}}],"edges":[]},"errors":[]}\n'
                    exit 0 ;;
                  *"start"*)
                    COUNT=0
                    if [ -f "${counterFile.absolutePath}" ]; then
                      COUNT=$(/bin/cat "${counterFile.absolutePath}")
                    fi
                    COUNT=$((COUNT + 1))
                    printf '%s' "${'$'}COUNT" > "${counterFile.absolutePath}"
                    RUN_ID=$(printf '0190a1b2-c3d4-7e5f-8a9b-%012d' "${'$'}COUNT")
                    printf '{"ok":true,"run":"%s"}\n' "${'$'}RUN_ID"
                    exit 0 ;;
                  *"--project"*)
                    if [ -f "${projectBoardFile.absolutePath}" ]; then
                      /bin/cat "${projectBoardFile.absolutePath}"
                    else
                      printf '{"schema":"af-board/1","project":{"id":"","path":""},"cards":[],"runs":[],"requests":[],"prs":[]}\n'
                    fi
                    exit 0 ;;
                  *"board"*|*"status"*)
                    if [ -f "${boardFile.absolutePath}" ]; then
                      /bin/cat "${boardFile.absolutePath}"
                    else
                      printf '{"schema":"af-board/1","host":"11111111-1111-4111-8111-111111111111","projects":[]}\n'
                    fi
                    exit 0 ;;
                  *)
                    printf '{"ok":true}\n'
                    exit 0 ;;
                esac
                """.trimIndent() + "\n",
            )
            setExecutable(true)
        }
        val toolsLockJson = """{"schema":1,"af":{"path":"${afBin.absolutePath}","version":"0.1.0"}}"""
        File(root, "data/tools.lock.json").writeText(toolsLockJson)
        File(stateDir, "tools.lock.json").writeText(toolsLockJson)

        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"swarm-proj-3281","source":{"type":"local","path":"$repoPath"}}""",
        ).getValue("project").jsonObject.text("id")

        data class BoardRunEntry(
            val sliceId: String,
            val runId: String,
            val cardState: String,
            val desired: String,
        )

        fun writeBoards(entries: List<BoardRunEntry>) {
            val cardsJson = entries.joinToString(",") { entry ->
                """{"key":"card:${entry.sliceId}","origin":"card:${entry.sliceId}","card_state":"${entry.cardState}","run":"${entry.runId}"}"""
            }
            val runsJson = entries.joinToString(",") { entry ->
                """{"run":"${entry.runId}","origin":"card:${entry.sliceId}","card_state":"${entry.cardState}","desired":"${entry.desired}","waiting":{"kind":"none"},"provider":"claude","worktree":"$repoPath"}"""
            }
            boardFile.writeText(
                """{"schema":"af-board/1","host":"11111111-1111-4111-8111-111111111111","projects":[{"id":"$projectId","path":"$repoPath","board":{"cards":[$cardsJson],"runs":[$runsJson],"requests":[],"prs":[]}}]}""",
            )
            projectBoardFile.writeText(
                """{"schema":"af-board/1","project":{"id":"$projectId","path":"$repoPath"},"cards":[$cardsJson],"runs":[$runsJson],"requests":[],"prs":[]}""",
            )
        }
        writeBoards(emptyList())

        val now = "2026-12-26T00:00:00Z"
        val workflowSha = sha256Hex(originalWorkflowYaml)

        fun seedPlan(
            planId: String,
            bodyJson: String,
            slices: List<Triple<String, String, String?>>,
        ): String {
            val planSha = sha256Hex(bodyJson)
            val sqlBody = bodyJson.replace("'", "''")
            val sliceRows = slices.joinToString(",\n") { (ref, path, effort) ->
                val effortSql = if (effort == null) "NULL" else "'$effort'"
                "('$planId:$ref:1', '$projectId', 'plan', 'scoped', 'user', '[\"$path\"]', '$planId', '$planSha', 0, 0, '$planId:attempt-0:$ref', 'claude', 'sonnet', $effortSql, 'none', '$now', '$now')"
            }
            sqlite(
                """
                INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, plan_id, plan_sha, created_at, updated_at)
                VALUES ('note-$planId', '$projectId', 'plan', '$sqlBody', '$planId', '$planSha', '$now', '$now');
                INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, model_observation_status, created_at, updated_at)
                VALUES
                $sliceRows;
                """.trimIndent(),
            )
            return planSha
        }

        val planId = "plan-3281"
        val planSha = seedPlan(
            planId = planId,
            bodyJson = """{"baseOid":"$baseOid","slices":[{"ref":"s1","task":"First task","ownedPaths":["a.txt"],"acceptanceCommand":"true","provider":"claude","model":"sonnet","effort":"high","composition":{"selector":"$workflowSelector","label":"Demo Flow","disposition":"pr","sha256":"$workflowSha"}},{"ref":"s2","task":"Second task","ownedPaths":["b.txt"],"acceptanceCommand":"true","provider":"claude","model":"sonnet","effort":null,"composition":null}]}""",
            slices = listOf(Triple("s1", "a.txt", "high"), Triple("s2", "b.txt", null)),
        )

        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val ownerPhone = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val ownerExpiry = SessionExpiry()
        val ownerRepo = swarmRepository(ownerToken, ownerPhone, ownerExpiry)

        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val readonlyServerPhone = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)
        val readonlyServerRepo = swarmRepository(readonlyToken, readonlyServerPhone)

        val listed = runBlocking { ownerRepo.listBatches(projectId, state = "all", limit = 20).getOrThrow() }
        val initial = listed.single { it.batchId == planId }
        assertEquals(SwarmBatchState.PROPOSED, initial.state)
        assertEquals("Demo Flow", initial.slices.first { it.ref == "s1" }.composition?.label)
        assertEquals("demo.yaml", initial.slices.first { it.ref == "s1" }.composition?.fileName)
        assertEquals(workflowSha.take(12), initial.slices.first { it.ref == "s1" }.composition?.sha256Short)

        val serverRoApprove = runBlocking {
            readonlyServerRepo.approveBatch(projectId, planId, planSha, compositionsShown = true)
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(403, serverRoApprove.httpStatus)
        assertTrue(serverRoApprove.errorCode in setOf("forbidden", "mobile_readonly", "owner_required"))

        val serverRoReject = runBlocking {
            readonlyServerRepo.rejectBatch(projectId, planId, planSha)
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(403, serverRoReject.httpStatus)

        val serverRoRetry = runBlocking {
            readonlyServerRepo.retryBatch(projectId, planId, planSha, listOf("s1"))
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(403, serverRoRetry.httpStatus)

        val notShownErr = runBlocking {
            ownerRepo.approveBatch(projectId, planId, planSha, compositionsShown = false)
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(409, notShownErr.httpStatus)
        assertEquals("composition_not_shown", notShownErr.errorCode)
        assertTrue(notShownErr.needsRefresh)

        val mismatchErr = runBlocking {
            ownerRepo.approveBatch(projectId, planId, "0000", compositionsShown = true)
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(409, mismatchErr.httpStatus)
        assertEquals("plan_sha_mismatch", mismatchErr.errorCode)
        assertTrue(mismatchErr.needsRefresh)

        val settingsVm = realtimeSettingsViewModel(ownerToken, ownerPhone, ownerExpiry)
        val receivedSwarmSignals = Collections.synchronizedList(mutableListOf<String>())
        val vm = SwarmPlanViewModel(ownerRepo, ownerExpiry).apply { bind(ownerPhone.host, projectId) }
        try {
            settingsVm.syncRealtime(true)
            compose.setContent {
                val state by vm.state.collectAsState()
                LaunchedEffect(settingsVm, projectId) {
                    settingsVm.swarmBatchRefreshSignals.collect { targetProjectId ->
                        receivedSwarmSignals.add(targetProjectId)
                        if (targetProjectId.isEmpty() || targetProjectId == projectId) {
                            vm.refresh()
                        }
                    }
                }
                AgentFlowTheme(darkTheme = false) {
                    ProvideNaraSheetHost {
                        Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                            SwarmPlanSection(
                                state = state,
                                canEdit = true,
                                authExpired = false,
                                isOffline = false,
                                estopActive = false,
                                hostMode = HostMode.NORMAL,
                                actions = SwarmPlanActions(
                                    onRefresh = vm::refresh,
                                    onApprove = vm::approve,
                                    onReject = vm::reject,
                                    onRevise = vm::revise,
                                    onRetry = vm::retry,
                                ),
                            )
                        }
                    }
                }
            }
            await {
                vm.state.value.batches.any { it.batchId == planId && it.planSha == planSha } &&
                    receivedSwarmSignals.contains("")
            }

            val revised = runBlocking {
                ownerRepo.reviseBatch(
                    projectId = projectId,
                    batchId = planId,
                    planSha = planSha,
                    baseOid = null,
                    slices = listOf(
                        SwarmSlicePatch(
                            ref = "s1",
                            task = "First task revised",
                            ownedPaths = listOf("a.txt"),
                            acceptanceCommand = "true",
                            provider = "claude",
                            model = "sonnet",
                            effortChange = OptionalFieldPatch.Unchanged,
                            compositionChange = OptionalFieldPatch.Unchanged,
                        ),
                        SwarmSlicePatch(
                            ref = "s2",
                            task = "Second task",
                            ownedPaths = listOf("b.txt"),
                            acceptanceCommand = "true",
                            provider = "claude",
                            model = "sonnet",
                            effortChange = OptionalFieldPatch.Unchanged,
                            compositionChange = OptionalFieldPatch.Unchanged,
                        ),
                    ),
                ).getOrThrow()
            }
            assertTrue(revised.planSha != planSha)
            val s1AfterRevise = revised.slices.single { it.ref == "s1" }
            assertEquals("high", s1AfterRevise.effort)
            assertEquals("Demo Flow", s1AfterRevise.composition?.label)
            assertEquals(workflowSha.take(12), s1AfterRevise.composition?.sha256Short)

            await {
                receivedSwarmSignals.contains(projectId) &&
                    vm.state.value.batches.any { it.batchId == planId && it.planSha == revised.planSha }
            }
            compose.waitForIdle()
            compose.onNodeWithText("작업 흐름: Demo Flow").assertExists()

            compose.onNodeWithTag("swarm-plan-reject-$planId").performScrollTo().performClick()
            compose.waitForIdle()
            compose.onNodeWithTag("nara-part-alert").assertExists()
            compose.onNode(
                hasAnyAncestor(hasTestTag("nara-part-alert")) and hasText("거절"),
            ).performSemanticsAction(SemanticsActions.OnClick)
            await {
                planId !in vm.state.value.inFlightBatchIds &&
                    vm.state.value.batches.firstOrNull { it.batchId == planId }?.state == SwarmBatchState.REJECTED
            }
            assertNull(vm.state.value.batchErrors[planId])
            val rejectedPersisted = runBlocking { ownerRepo.inspectBatch(projectId, planId).getOrThrow() }
            assertEquals(SwarmBatchState.REJECTED, rejectedPersisted.state)

            val retryRejectedErr = runBlocking {
                ownerRepo.retryBatch(projectId, planId, revised.planSha, listOf("s1"))
            }.exceptionOrNull() as SwarmPlanException
            assertEquals(409, retryRejectedErr.httpStatus)
            assertEquals("batch_rejected", retryRejectedErr.errorCode)

            val flowPlanId = "plan-3281-flow"
            val flowSha = seedPlan(
                planId = flowPlanId,
                bodyJson = """{"baseOid":"$baseOid","slices":[{"ref":"s1","task":"Workflow slice 1","ownedPaths":["c.txt"],"acceptanceCommand":"true","provider":"claude","model":"sonnet","effort":"high","composition":{"selector":"$workflowSelector","label":"Demo Flow","disposition":"pr","sha256":"$workflowSha"}},{"ref":"s2","task":"Workflow slice 2","ownedPaths":["d.txt"],"acceptanceCommand":"true","provider":"claude","model":"sonnet","effort":null,"composition":null}]}""",
                slices = listOf(Triple("s1", "c.txt", "high"), Triple("s2", "d.txt", null)),
            )
            workflowFile.writeText(modifiedWorkflowYaml)
            val compositionChangedErr = runBlocking {
                ownerRepo.approveBatch(projectId, flowPlanId, flowSha, compositionsShown = true)
            }.exceptionOrNull() as SwarmPlanException
            assertEquals(409, compositionChangedErr.httpStatus)
            assertEquals("composition_changed", compositionChangedErr.errorCode)
            assertTrue(compositionChangedErr.needsRefresh)

            workflowFile.writeText(originalWorkflowYaml)
            vm.refresh()
            await { vm.state.value.batches.any { it.batchId == flowPlanId && it.state == SwarmBatchState.PROPOSED } }
            compose.waitForIdle()
            compose.onNodeWithTag("swarm-plan-approve-$flowPlanId").performScrollTo().performClick()
            await {
                flowPlanId !in vm.state.value.inFlightBatchIds &&
                    vm.state.value.batches.firstOrNull { it.batchId == flowPlanId }?.state.let {
                        it != null && it != SwarmBatchState.PROPOSED
                    }
            }
            assertNull(vm.state.value.batchErrors[flowPlanId])
            val approvedFlowPersisted = runBlocking { ownerRepo.inspectBatch(projectId, flowPlanId).getOrThrow() }
            assertTrue(approvedFlowPersisted.approvedAt != null)
            assertTrue(approvedFlowPersisted.state != SwarmBatchState.PROPOSED && approvedFlowPersisted.state != SwarmBatchState.REJECTED)
            assertEquals(2, approvedFlowPersisted.slices.size)
            val flowRun1 = sqlite("SELECT COALESCE(af_run_id, '') FROM pm_swarm_slices WHERE slice_id = '$flowPlanId:s1:1';")
            val flowRun2 = sqlite("SELECT COALESCE(af_run_id, '') FROM pm_swarm_slices WHERE slice_id = '$flowPlanId:s2:1';")
            assertTrue(flowRun1.isNotBlank())
            assertTrue(flowRun2.isNotBlank())
            writeBoards(
                listOf(
                    BoardRunEntry("$flowPlanId:s1:1", flowRun1, "merged", "done"),
                    BoardRunEntry("$flowPlanId:s2:1", flowRun2, "merged", "done"),
                ),
            )

            val approvePlanId = "plan-3281-approve"
            val approveSha = seedPlan(
                planId = approvePlanId,
                bodyJson = """{"baseOid":"$baseOid","slices":[{"ref":"s1","task":"Approve slice 1","ownedPaths":["a.txt"],"acceptanceCommand":"true","provider":"claude","model":"sonnet","effort":"high","composition":null},{"ref":"s2","task":"Approve slice 2","ownedPaths":["b.txt"],"acceptanceCommand":"true","provider":"claude","model":"sonnet","effort":null,"composition":null}]}""",
                slices = listOf(Triple("s1", "a.txt", "high"), Triple("s2", "b.txt", null)),
            )
            val approved = runBlocking {
                ownerRepo.approveBatch(projectId, approvePlanId, approveSha, compositionsShown = true).getOrThrow()
            }
            assertEquals(2, approved.slices.size)
            assertNull(approved.dispatchError)
            val run1 = sqlite("SELECT COALESCE(af_run_id, '') FROM pm_swarm_slices WHERE slice_id = '$approvePlanId:s1:1';")
            val run2 = sqlite("SELECT COALESCE(af_run_id, '') FROM pm_swarm_slices WHERE slice_id = '$approvePlanId:s2:1';")
            assertTrue(run1.isNotBlank())
            assertTrue(run2.isNotBlank())

            writeBoards(
                listOf(
                    BoardRunEntry("$flowPlanId:s1:1", flowRun1, "merged", "done"),
                    BoardRunEntry("$flowPlanId:s2:1", flowRun2, "merged", "done"),
                    BoardRunEntry("$approvePlanId:s1:1", run1, "failed", "live"),
                    BoardRunEntry("$approvePlanId:s2:1", run2, "merged", "done"),
                ),
            )

            val afterFailure = runBlocking { ownerRepo.listBatches(projectId, state = "all", limit = 20).getOrThrow() }
            val partialBatch = afterFailure.single { it.batchId == approvePlanId }
            val failedSlice = partialBatch.slices.single { it.ref == "s1" }
            val doneSlice = partialBatch.slices.single { it.ref == "s2" }
            assertEquals(SwarmSliceStatus.FAILED, failedSlice.status)
            assertTrue(failedSlice.retryable)
            assertEquals(SwarmSliceStatus.MERGED, doneSlice.status)
            assertFalse(doneSlice.retryable)

            val retried = runBlocking {
                ownerRepo.retryBatch(projectId, approvePlanId, approveSha, listOf("s1")).getOrThrow()
            }
            assertNull(retried.dispatchError)
            assertEquals(1, retried.retried.size)
            assertEquals(1, retried.preserved.size)

            val badPhone = Device("invalid-token-3281", MobileScope.MOBILE_STANDARD.wire)
            val badExpiry = SessionExpiry()
            val badRepo = swarmRepository("invalid-token-3281", badPhone, badExpiry)
            val unauthErr = runBlocking { badRepo.listBatches(projectId, state = "all", limit = 20) }.exceptionOrNull()
            assertTrue("expected UnauthorizedSessionException, got $unauthErr", unauthErr is UnauthorizedSessionException)
            assertTrue(badExpiry.isExpired(badPhone.host))
        } finally {
            settingsVm.syncRealtime(false)
        }
    }

    private fun realtimeSettingsViewModel(
        token: String,
        phone: Device,
        sessionExpiry: SessionExpiry,
    ): SettingsViewModel {
        val context = RuntimeEnvironment.getApplication()
        val hostRepo = InMemoryHostRepository(listOf(phone.host), token)
        val registry = ActiveHostRegistry().apply {
            update(phone.host.baseUrl, token, phone.host.id, phone.host.pairedAtEpochMs)
        }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val realtime = DeskRealtimeRepositoryImpl(
            hostRepository = hostRepo,
            realtimeClient = DeskRealtimeClient(http),
            registry = registry,
            sessionExpiry = sessionExpiry,
        )
        val devicePrefs = DevicePrefs(context)
        return SettingsViewModel(
            devicePrefs = devicePrefs,
            hostRepository = hostRepo,
            notifier = OngoingStatusNotifier(context),
            approvalNotifier = ApprovalNotifier(context),
            accountFailoverRepository = object : AccountFailoverRepository {
                override suspend fun load(): Result<AccountFailoverSnapshot> = Result.success(AccountFailoverSnapshot())
                override suspend fun patchPolicy(
                    provider: ProviderId,
                    autoSwitchOnLimit: Boolean?,
                    backupAccountIds: List<String>?,
                ): Result<ImmutableMap<ProviderId, ProviderFailoverPolicyData>> = error("unused")
            },
            deskRealtime = realtime,
            pushRegistrar = PushRegistrar(
                repository = object : PushRegistrationRepository {
                    override suspend fun registerFcmToken(token: String, quietHours: PushQuietHours?): Result<Boolean> = Result.success(false)
                    override suspend fun remove(): Result<Unit> = Result.success(Unit)
                },
                tokenSource = object : PushTokenSource {
                    override suspend fun currentToken(): String? = null
                },
                devicePrefs = devicePrefs,
                hostRepository = hostRepo,
                isEnabled = { false },
                currentZoneId = ZoneId::systemDefault,
            ),
        )
    }

    private fun repository(token: String, phone: Device): AfActionRepositoryImpl {
        val registry = ActiveHostRegistry().apply { update(phone.host.baseUrl, token, phone.host.id, phone.host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        return AfActionRepositoryImpl(
            InMemoryHostRepository(listOf(phone.host), token),
            NetworkModule.provideApiService(NetworkModule.provideRetrofit(http, json)),
        )
    }

    private fun swarmRepository(
        token: String,
        phone: Device,
        sessionExpiry: SessionExpiry = SessionExpiry(),
    ): SwarmBatchRepositoryImpl {
        val registry = ActiveHostRegistry().apply { update(phone.host.baseUrl, token, phone.host.id, phone.host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        return SwarmBatchRepositoryImpl(
            InMemoryHostRepository(listOf(phone.host), token),
            NetworkModule.provideSwarmBatchApi(NetworkModule.provideRetrofit(http, json)),
            registry,
            sessionExpiry,
        )
    }
}
